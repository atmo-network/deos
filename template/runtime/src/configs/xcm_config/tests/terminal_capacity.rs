//! Test only: one admission slot per executor invocation, not a custody implementation.
use super::*;
use crate::{
  MessageQueue, System,
  pallet_assets::Event as AssetEvent,
  tests::common::{ALICE, BOB, new_test_ext},
};
use polkadot_sdk::{
  cumulus_primitives_core::AggregateMessageOrigin,
  frame_support::traits::{
    EnqueueMessage, ProcessMessageError, QueueFootprintQuery, ServiceQueues, fungibles::Inspect,
  },
  pallet_message_queue::Event as QueueEvent,
};
use std::cell::Cell;
use xcm_executor::traits::{FeeManager, FeeReason, XcmAssetTransfers};

type Stock = XcmExecutor<XcmConfig>;
pub struct ScopedExecutor;

impl XcmAssetTransfers for ScopedExecutor {
  type IsReserve = <Stock as XcmAssetTransfers>::IsReserve;
  type IsTeleporter = <Stock as XcmAssetTransfers>::IsTeleporter;
  type AssetTransactor = <Stock as XcmAssetTransfers>::AssetTransactor;
}

impl FeeManager for ScopedExecutor {
  fn is_waived(origin: Option<&Location>, reason: FeeReason) -> bool {
    Stock::is_waived(origin, reason)
  }
  fn handle_fee(fee: AssetsInHolding, context: Option<&XcmContext>, reason: FeeReason) {
    Stock::handle_fee(fee, context, reason);
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Slot {
  Free,
  Reserved,
  Retained,
}

thread_local! {
  static SLOT: Cell<Option<Slot>> = const { Cell::new(None) };
}

const FULL: InstructionError = InstructionError {
  index: 0,
  error: XcmError::HoldingWouldOverflow,
};

impl ExecuteXcm<RuntimeCall> for ScopedExecutor {
  type Prepared = <Stock as ExecuteXcm<RuntimeCall>>::Prepared;

  fn prepare(message: Xcm<RuntimeCall>, limit: Weight) -> Result<Self::Prepared, InstructionError> {
    Stock::prepare(message, limit)
  }

  fn execute(
    origin: impl Into<Location>,
    pre: Self::Prepared,
    id: &mut XcmHash,
    credit: Weight,
  ) -> Outcome {
    match SLOT.get() {
      None => return Stock::execute(origin, pre, id, credit),
      Some(Slot::Free) => SLOT.set(Some(Slot::Reserved)),
      Some(_) => return Outcome::Error(FULL),
    }
    let outcome = Stock::execute(origin, pre, id, credit);
    if SLOT.get() == Some(Slot::Reserved) {
      SLOT.set(Some(Slot::Free));
    }
    outcome
  }

  fn charge_fees(origin: impl Into<Location>, fees: xcm::latest::Assets) -> XcmResult {
    Stock::charge_fees(origin, fees)
  }
}

pub(super) fn observe_drop(context: &XcmContext) {
  if SLOT.get().is_none() {
    return;
  }
  assert_eq!(SLOT.get(), Some(Slot::Reserved));
  // Synthetic re-entry through the Cumulus binding, deliberately reusing the outer ID.
  type Nested = <Runtime as cumulus_pallet_xcm::Config>::XcmExecutor;
  let mut id = context.message_id;
  assert_eq!(
    Nested::prepare_and_execute(
      Location::parent(),
      Xcm(vec![ClearTopic]),
      &mut id,
      Weight::MAX,
      Weight::MAX
    ),
    Outcome::Error(FULL)
  );
  assert_eq!(SLOT.replace(Some(Slot::Retained)), Some(Slot::Reserved));
}

#[test]
fn blanket_terminal_slot_covers_empty_and_nested_exits_but_blocks_recovery() {
  struct Reset;
  impl Drop for Reset {
    fn drop(&mut self) {
      SLOT.set(None);
    }
  }
  let _reset = Reset;
  assert_eq!(SLOT.replace(Some(Slot::Free)), None);
  new_test_ext().execute_with(|| {
    let id = register_relay_asset();
    let relay = Location::parent();
    let assets = xcm::latest::Assets::from((relay.clone(), 100u128));
    let unpaid = UnpaidExecution {
      weight_limit: Unlimited,
      check_origin: Some(relay.clone()),
    };
    let reserve = ReserveAssetDeposited(assets.clone());
    let local = |who: AccountId| {
      Location::new(
        0,
        [AccountId32 {
          network: None,
          id: who.into(),
        }],
      )
    };
    // No DropAssets on the empty exit. The appendix uses the same VM.
    process_parent(
      Xcm(vec![
        unpaid.clone(),
        reserve.clone(),
        SetAppendix(Xcm(vec![BurnAsset(assets.clone())])),
      ]),
      1,
      true,
    );
    System::assert_has_event(RuntimeEvent::Assets(AssetEvent::IssuedCredit {
      asset_id: id,
      amount: 100,
    }));
    System::assert_has_event(RuntimeEvent::Assets(AssetEvent::BurnedCredit {
      asset_id: id,
      amount: 100,
    }));
    assert_eq!(Assets::total_issuance(id), 0);
    assert_eq!(SLOT.get(), Some(Slot::Free));

    let ticket = xcm::VersionedAssets::from(assets.clone());
    let hash =
      polkadot_sdk::sp_io::hashing::blake2_256(&(local(ALICE), ticket.clone()).encode()).into();
    process_parent(
      Xcm(vec![
        unpaid.clone(),
        reserve.clone(),
        SetHints {
          hints: vec![xcm::latest::Hint::AssetClaimer {
            location: local(ALICE),
          }]
          .try_into()
          .unwrap(),
        },
        Trap(0),
      ]),
      2,
      false,
    );
    assert_eq!(SLOT.get(), Some(Slot::Retained));
    assert_eq!(PolkadotXcm::asset_trap(&hash), 1);

    // Refusal before the VM is not a request to keep the inbound item for later.
    System::reset_events();
    let payload = VersionedXcm::<RuntimeCall>::from(Xcm(vec![unpaid, reserve, Trap(0)])).encode();
    let parent = AggregateMessageOrigin::Parent;
    MessageQueue::enqueue_message(payload.as_slice().try_into().unwrap(), parent.clone());
    MessageQueue::service_queues(crate::configs::MessageQueueServiceWeight::get());
    assert_eq!(MessageQueue::footprint(parent), Default::default());
    assert!(System::events().iter().any(|r| matches!(
      &r.event,
      RuntimeEvent::MessageQueue(QueueEvent::ProcessingFailed {
        origin: AggregateMessageOrigin::Parent,
        error: ProcessMessageError::Unsupported,
        ..
      })
    )));
    assert_eq!(Assets::total_issuance(id), 100);

    let claim = || {
      PolkadotXcm::claim_assets(
        RuntimeOrigin::signed(ALICE),
        Box::new(ticket.clone()),
        Box::new(xcm::VersionedLocation::from(local(BOB))),
      )
    };
    assert_noop!(
      claim(),
      pallet_xcm::Error::<Runtime>::LocalExecutionIncompleteWithError {
        index: FULL.index,
        error: FULL.error.into(),
      }
    );
    assert_eq!(PolkadotXcm::asset_trap(&hash), 1);
    assert_eq!(Assets::balance(id, &BOB), 0);
    // Supply synthetic headroom only: the existing ticket and request are unchanged.
    assert_eq!(SLOT.replace(Some(Slot::Free)), Some(Slot::Retained));
    assert_eq!(claim(), Ok(()));
    assert_eq!(PolkadotXcm::asset_trap(&hash), 0);
    assert_eq!(Assets::balance(id, &BOB), 100);
    assert_eq!(SLOT.get(), Some(Slot::Free));
  });
}
