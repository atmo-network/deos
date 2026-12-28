//! Direct processor cases with the same item transaction as MessageQueue, not page service.
use super::*;
use crate::configs::{
  assets_config::AssetRegistryAccount,
  parent_service::single_head_control,
  xcm_config::parent_split::{self, Decision, QueueWeights},
};
use polkadot_sdk::{
  frame_support::{
    storage::{TransactionOutcome, with_transaction},
    traits::{
      ConstU128, Get,
      fungibles::{Inspect, Mutate},
    },
    weights::Weight,
  },
  sp_runtime::DispatchError,
};

#[path = "../../tests/production_block_replay/parent_dmp/relay_wire.rs"]
mod relay_wire;
use relay_wire::{RELAY_SPLIT_PAYLOAD, ROOT_FEE_RETRY_PAYLOAD};

const OFFER: u128 = 10_000_000_000;
const PRINCIPAL: u128 = 3_000_000_000_000;
// The native shortfall control, not a price proposal.
type Shortfall = ConstU128<{ OFFER + 1 }>;

pub(super) struct Split {
  class: u32,
  recipient: AccountId,
  initial: u128,
  meter: WeightMeter,
  window: Weight,
  id: XcmHash,
}

impl Split {
  pub(super) fn prepare(blocked: bool, exhausted: bool) -> Result<Self, BenchmarkError> {
    crate::System::set_block_number(1);
    let class = AssetRegistry::location_to_asset(Location::parent())
      .ok_or(BenchmarkError::Stop("missing preset Parent mapping"))?;
    assert_eq!(Assets::total_issuance(class), 0);
    assert_eq!(
      parent_split::split(RELAY_SPLIT_PAYLOAD),
      Some((OFFER, PRINCIPAL))
    );
    assert_eq!(parent_split::split(ROOT_FEE_RETRY_PAYLOAD), None);
    let recipient = AccountId::new([9; 32]);
    if blocked {
      Assets::mint_into(class, &recipient, 1)?;
      Assets::block(
        RuntimeOrigin::signed(AssetRegistryAccount::get()),
        class,
        recipient.clone().into(),
      )?;
    }
    let window = parent_split::attempt();
    let mut consumed = single_head_control::<QueueWeights>();
    if exhausted {
      consumed += window;
    }
    crate::System::reset_events();
    Ok(Self {
      class,
      recipient,
      initial: u128::from(blocked),
      meter: WeightMeter::with_consumed_and_limit(consumed, MessageQueueServiceWeight::get()),
      window,
      id: blake2_256(RELAY_SPLIT_PAYLOAD),
    })
  }

  pub(super) fn process(&mut self) -> Result<Decision, DispatchError> {
    with_transaction(|| {
      let decision = parent_split::process::<Shortfall>(
        &AggregateMessageOrigin::Parent,
        RELAY_SPLIT_PAYLOAD,
        &mut self.meter,
        &mut self.id,
        self.window,
      );
      match decision.queue_result() {
        Some(Ok(true)) => TransactionOutcome::Commit(Ok(decision)),
        _ => TransactionOutcome::Rollback(Ok(decision)),
      }
    })
  }

  pub(super) fn verify(&self, result: Result<Decision, DispatchError>, expected: Decision) {
    assert_eq!(result, Ok(expected));
    let deferred = matches!(result, Ok(Decision::Deferred));
    let delivered = matches!(result, Ok(Decision::Attempted { complete: true, .. }));
    let start = single_head_control::<QueueWeights>() + self.window;
    if deferred {
      assert_eq!(self.id, blake2_256(RELAY_SPLIT_PAYLOAD));
      assert_eq!(self.meter.consumed(), start + parent_split::CHECK);
    } else {
      assert_eq!(
        self.id,
        &RELAY_SPLIT_PAYLOAD[RELAY_SPLIT_PAYLOAD.len() - 32..]
      );
      assert_eq!(self.meter.consumed(), start);
    }
    if !delivered {
      assert!(crate::System::events().is_empty());
    }
    let n = u128::from(delivered);
    assert_eq!(
      Assets::balance(self.class, &parent_split::sink()),
      n * OFFER
    );
    assert_eq!(
      Assets::balance(self.class, &self.recipient),
      self.initial + n * PRINCIPAL
    );
    assert_eq!(
      Assets::total_issuance(self.class),
      self.initial + n * (OFFER + PRINCIPAL)
    );
    for value in [OFFER, PRINCIPAL] {
      let asset = polkadot_sdk::staging_xcm::latest::Assets::from((Location::parent(), value));
      let key = blake2_256(&(Location::parent(), VersionedAssets::from(asset)).encode());
      assert_eq!(PolkadotXcm::asset_trap(&H256::from(key)), 0);
    }
  }
}
