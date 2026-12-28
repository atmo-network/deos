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

// DropAssets returns only Weight. A handler can clear the error register.
// Keep the decision local to this invocation, outside storage rollback.
#[derive(Clone, Copy, Default)]
struct Settlement {
  trapping: bool,
  failed: bool,
  issuing_parent: bool,
  unissued: u32,
}

fn update(f: impl FnOnce(&mut Settlement)) {
  with_context::<Settlement, _>(|slot| {
    if let Some(state) = slot.get_mut() {
      f(state);
    }
  });
}

pub(super) fn during_trap(drop_assets: impl FnOnce() -> Weight) -> Weight {
  update(|s| s.trapping = true);
  let weight = drop_assets();
  update(|s| s.trapping = false);
  weight
}

pub(super) fn deposit_failed() {
  update(|s| s.failed |= s.trapping);
}

pub(super) fn retain_item() {
  update(|s| s.failed = true);
}

pub(super) fn begin_parent_issue() {
  update(|s| s.issuing_parent = true);
}

/// FRAME commits Ok(false) and retires the item. Yield on a failed or skipped
/// Parent reserve, incomplete split, short issue or failed terminal deposit.
/// The queue restores the item and keeps the charge in the caller's WeightMeter.
pub struct Processor;

// A positive Parent fungible occurs at most once in an Assets set. Its issue
// only counts when every leg of ReserveAssetDeposited commits. A later leg
// can roll back a successful mint even inside a handler or appendix.
impl xcm_executor::traits::ProcessTransaction for Processor {
  const IS_TRANSACTIONAL: bool = FrameTransactionalProcessor::IS_TRANSACTIONAL;

  fn process<F: FnOnce() -> XcmResult>(f: F) -> XcmResult {
    let result = FrameTransactionalProcessor::process(f);
    update(|s| {
      if core::mem::take(&mut s.issuing_parent) {
        if result.is_ok() {
          s.unissued = s.unissued.saturating_sub(1);
        } else {
          s.failed = true;
        }
      }
    });
    result
  }
}

// The executor calls this synchronously after an instruction fails and
// before entering its handler or appendix. Freeze the initial fragment's
// shortfall now. A later mint for the same asset cannot discharge it.
// All three notifications still go to pallet-xcm exactly once.
impl xcm_executor::traits::EventEmitter for Processor {
  fn emit_process_failure_event(origin: Location, error: XcmError, id: XcmHash) {
    update(|s| s.failed |= s.unissued != 0);
    PolkadotXcm::emit_process_failure_event(origin, error, id);
  }

  fn emit_sent_event(origin: Location, dest: Location, message: Option<Xcm<()>>, id: XcmHash) {
    PolkadotXcm::emit_sent_event(origin, dest, message, id);
  }

  fn emit_send_failure_event(origin: Location, dest: Location, error: SendError, id: XcmHash) {
    PolkadotXcm::emit_send_failure_event(origin, dest, error, id);
  }
}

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
          // The barrier can refuse before the first instruction callback.
          let failed = slot.get().is_none_or(|s| s.failed || s.unissued != 0);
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

fn admission(message: &Xcm<RuntimeCall>) -> (Weight, u32) {
  // The executor admits twice the configured holding count. PayFees accepts
  // one asset once. Our native trader returns one denomination and the SDK
  // traps any fee remainder that did not fit in holding separately.
  let maximum = 2 * u64::from(MaxAssetsIntoHolding::get()) + 1;
  if message.inner().len() > MaxInstructions::get() as usize {
    return (trap_bound(maximum), 0);
  }
  let mut legs = 0;
  let mut required = 0;
  let mut original_origin = true;
  for instruction in message.inner() {
    match instruction {
      ReserveAssetDeposited(assets) => {
        // The wire decoder bounds both instructions and assets per set.
        if original_origin && assets.inner().iter().any(|a| parent_amount(a).is_some()) {
          required += 1;
        }
        legs += assets.len() as u64;
      }
      WithdrawAsset(assets) | ClaimAsset { assets, .. } => legs += assets.len() as u64,
      ClearOrigin => original_origin = false,
      DescendOrigin(Here) => legs = maximum,
      DescendOrigin(_) | UniversalOrigin(_) | AliasOrigin(_) => {
        original_origin = false;
        legs = maximum;
      }
      UnpaidExecution { .. }
      | DepositAsset { .. }
      | Trap(_)
      | SetHints { .. }
      | SetTopic(_)
      | ClearTopic
      | HrmpNewChannelOpenRequest { .. }
      | HrmpChannelAccepted { .. }
      | HrmpChannelClosing { .. } => {}
      // Fee instructions and nested fragments require the full allowance.
      // Keep checking the initial program even after that bound is reached.
      _ => legs = maximum,
    }
  }
  (trap_bound(legs.min(maximum)), required)
}

type Inner = <RuntimeXcmExecutor as ExecuteXcm<RuntimeCall>>::Prepared;

pub struct Prepared {
  inner: Inner,
  terminal: Weight,
  required: u32,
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
    let (terminal, required) = admission(&message);
    let split = parent_split(&message).is_some();
    let inner = RuntimeXcmExecutor::prepare(message, limit)?;
    Ok(Prepared {
      inner,
      terminal,
      required,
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
    let parent = origin == Location::parent();
    if parent && pre.required != 0 {
      update(|s| s.unissued = pre.required);
    }
    let result = RuntimeXcmExecutor::execute(origin, pre.inner, id, credit);
    // The funded split additionally requires the intended principal delivery.
    if parent && pre.split && !matches!(result, Outcome::Complete { .. }) {
      retain_item();
    }
    result
  }

  fn charge_fees(origin: impl Into<Location>, fees: xcm::latest::Assets) -> XcmResult {
    RuntimeXcmExecutor::charge_fees(origin, fees)
  }
}
