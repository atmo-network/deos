//! Queue admission must include the work that pallet-xcm adds after execution.
//! The barrier and trader still receive exactly the authored instruction weight.

use super::*;
use frame_support::{
  dispatch_context::{run_in_context, with_context},
  storage::{
    TransactionOutcome,
    transactional::{is_transactional, with_transaction_opaque_err},
  },
  traits::{ProcessMessage, ProcessMessageError},
  weights::WeightMeter,
};
use polkadot_sdk::cumulus_primitives_core::AggregateMessageOrigin;

// DropAssets returns only Weight. A short issue also looks like an ordinary
// incomplete program after the instruction rolls back. Keep the retry decision
// local to this invocation, independent of storage transactions and events.
#[derive(Clone, Copy, Default)]
struct Settlement {
  trapping: bool,
  failed: bool,
}

pub(super) fn during_trap(drop_assets: impl FnOnce() -> Weight) -> Weight {
  let set = |active| {
    with_context::<Settlement, _>(|slot| {
      if let Some(state) = slot.get_mut() {
        state.trapping = active;
      }
    })
  };
  set(true);
  let weight = drop_assets();
  set(false);
  weight
}

pub(super) fn deposit_failed() {
  with_context::<Settlement, _>(|slot| {
    if let Some(state) = slot.get_mut() {
      state.failed |= state.trapping;
    }
  });
}

pub(super) fn retain_item() {
  with_context::<Settlement, _>(|slot| {
    if let Some(state) = slot.get_mut() {
      state.failed = true;
    }
  });
}

/// FRAME commits Ok(false) and retires the item. Signal retry on an incomplete
/// Parent split, short issue or failed terminal deposit. The queue rolls the whole item back,
/// retains its wire bytes and keeps the charge in the caller's WeightMeter.
pub struct Processor;

impl ProcessMessage for Processor {
  type Origin = AggregateMessageOrigin;

  fn process_message(
    message: &[u8],
    origin: Self::Origin,
    meter: &mut WeightMeter,
    id: &mut XcmHash,
  ) -> Result<bool, ProcessMessageError> {
    type Inner = xcm_builder::ProcessXcmMessage<AggregateMessageOrigin, QueueExecutor, RuntimeCall>;
    let attempt = || {
      run_in_context(|| {
        let outer = with_context::<Settlement, _>(|slot| {
          let outer = slot.get().copied();
          slot.set(Settlement::default());
          outer
        })
        .ok_or(ProcessMessageError::StackLimitReached)?;
        let result = Inner::process_message(message, origin, meter, id);
        let failed = with_context::<Settlement, _>(|slot| {
          let failed = slot.get().is_none_or(|state| state.failed);
          if let Some(outer) = outer {
            slot.set(outer);
          } else {
            slot.clear();
          }
          failed
        });
        if failed == Some(false) {
          result
        } else {
          Err(ProcessMessageError::Yield)
        }
      })
    };

    // The message queue owns the item transaction and rolls back every Err.
    // Give standalone callers the same atomic boundary when none exists.
    if is_transactional() {
      return attempt();
    }
    with_transaction_opaque_err(|| match attempt() {
      ok @ Ok(_) => TransactionOutcome::Commit(ok),
      err => TransactionOutcome::Rollback(err),
    })
    .map_err(|_| ProcessMessageError::StackLimitReached)?
  }
}

/// Each terminal leg can need one deposit, a record read/write and its own
/// failure event. Successful legs share one event per nonempty register.
pub(super) fn trap_bound(legs: u64) -> Weight {
  UnitWeightCost::get().saturating_mul(legs).saturating_add(
    <Runtime as frame_system::Config>::DbWeight::get().reads_writes(legs, legs.saturating_mul(2)),
  )
}

pub(super) fn parent_amount(asset: &Asset) -> Option<Balance> {
  match asset.fun {
    Fungible(n) if n > 0 && asset.id.0 == Location::parent() => Some(n),
    _ => None,
  }
}

// A relay reserve split funds both legs before local service. Recognize only the
// complete program, with or without the trailing topic. No fee or caller policy
// follows from matching these bytes.
pub(super) fn parent_split<Call>(message: &Xcm<Call>) -> Option<(Balance, Balance, AccountId)> {
  let [
    ReserveAssetDeposited(fees),
    PayFees { asset },
    ReserveAssetDeposited(principal),
    ClearOrigin,
    DepositAsset {
      assets: Wild(AllCounted(1)),
      beneficiary,
    },
    tail @ ..,
  ] = message.inner()
  else {
    return None;
  };
  if !matches!(tail, [] | [SetTopic(_)]) || fees.inner().as_slice() != core::slice::from_ref(asset)
  {
    return None;
  }
  let [leg] = principal.inner().as_slice() else {
    return None;
  };
  let (0, [AccountId32 { network: None, id }]) = beneficiary.unpack() else {
    return None;
  };
  Some((
    parent_amount(asset)?,
    parent_amount(leg)?,
    AccountId::new(*id),
  ))
}

fn terminal_bound(message: &Xcm<RuntimeCall>) -> Weight {
  // The executor admits twice the configured holding count. PayFees accepts
  // one asset once. Our native trader returns one denomination and the SDK
  // traps any fee remainder that did not fit in holding separately.
  let maximum = 2 * u64::from(MaxAssetsIntoHolding::get()) + 1;
  let mut legs = 0;
  if message.inner().len() > MaxInstructions::get() as usize {
    return trap_bound(maximum);
  }
  for instruction in message.inner() {
    match instruction {
      WithdrawAsset(assets) | ReserveAssetDeposited(assets) | ClaimAsset { assets, .. } => {
        legs += assets.len() as u64;
        if legs >= maximum {
          return trap_bound(maximum);
        }
      }
      UnpaidExecution { .. }
      | DepositAsset { .. }
      | Trap(_)
      | SetHints { .. }
      | ClearOrigin
      | SetTopic(_)
      | ClearTopic
      | HrmpNewChannelOpenRequest { .. }
      | HrmpChannelAccepted { .. }
      | HrmpChannelClosing { .. } => {}
      // Includes nested programs, fee instructions and future instructions.
      _ => return trap_bound(maximum),
    }
  }
  trap_bound(legs)
}

type Inner = <RuntimeXcmExecutor as ExecuteXcm<RuntimeCall>>::Prepared;

pub struct Prepared {
  inner: Inner,
  terminal: Weight,
  split: bool,
}

impl PreparedMessage for Prepared {
  fn weight_of(&self) -> Weight {
    self.inner.weight_of().saturating_add(self.terminal)
  }
}

/// Only ProcessXcmMessage consumes this reservation. Its normal settlement
/// charges the actual outcome, including the SDK's terminal deposit weight.
pub struct QueueExecutor;

impl ExecuteXcm<RuntimeCall> for QueueExecutor {
  type Prepared = Prepared;

  fn prepare(message: Xcm<RuntimeCall>, limit: Weight) -> Result<Prepared, InstructionError> {
    let terminal = terminal_bound(&message);
    let split = parent_split(&message).is_some();
    let inner = RuntimeXcmExecutor::prepare(message, limit)?;
    Ok(Prepared {
      inner,
      terminal,
      split,
    })
  }

  fn execute(
    origin: impl Into<Location>,
    pre: Prepared,
    id: &mut XcmHash,
    credit: Weight,
  ) -> Outcome {
    let origin = origin.into();
    let require_both = pre.split && origin == Location::parent();
    let result = RuntimeXcmExecutor::execute(origin, pre.inner, id, credit);
    // PayFees can fail before the second ReserveAssetDeposited. A fee-only
    // trap would erase the funded principal and original beneficiary.
    if require_both && !matches!(result, Outcome::Complete { .. }) {
      retain_item();
    }
    result
  }

  fn charge_fees(origin: impl Into<Location>, fees: xcm::latest::Assets) -> XcmResult {
    RuntimeXcmExecutor::charge_fees(origin, fees)
  }
}
