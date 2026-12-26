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
  // The fixture supplies one real, outstanding singleton; storage owns its lifetime.
  Recoverable(sp_core::H256),
}

fn current_slot() -> Option<Slot> {
  match SLOT.get() {
    Some(Slot::Recoverable(hash)) if PolkadotXcm::asset_trap(&hash) == 0 => Some(Slot::Free),
    other => other,
  }
}

thread_local! {
  static SLOT: Cell<Option<Slot>> = const { Cell::new(None) };
}

const FULL: InstructionError = InstructionError {
  index: 0,
  error: XcmError::HoldingWouldOverflow,
};

pub struct Prepared {
  stock: <Stock as ExecuteXcm<RuntimeCall>>::Prepared,
  claim: Option<Balance>,
}

impl PreparedMessage for Prepared {
  fn weight_of(&self) -> Weight {
    self.stock.weight_of()
  }
}

// Classify the complete program before the SDK makes its weighed message opaque.
fn recovery_amount(message: &Xcm<RuntimeCall>) -> Option<Balance> {
  let body = match message.inner() {
    [UnpaidExecution { .. }, body @ ..] => body,
    body => body,
  };
  let [
    ClaimAsset { assets, ticket },
    DepositAsset {
      assets: Wild(AllCounted(1)),
      ..
    },
  ] = body
  else {
    return None;
  };
  if *ticket != Location::here() && *ticket != Location::new(0, [GeneralIndex(XCM_VERSION.into())])
  {
    return None;
  }
  match assets.inner().as_slice() {
    [
      Asset {
        id: AssetId(location),
        fun: Fungible(n),
      },
    ] if *location == Location::parent() && *n > 0 => Some(*n),
    _ => None,
  }
}

fn ticket_key(origin: Location, n: Balance) -> sp_core::H256 {
  let assets = xcm::latest::Assets::from((Location::parent(), n));
  sp_io::hashing::blake2_256(&(origin, xcm::VersionedAssets::from(assets)).encode()).into()
}

impl ExecuteXcm<RuntimeCall> for ScopedExecutor {
  type Prepared = Prepared;

  fn prepare(message: Xcm<RuntimeCall>, limit: Weight) -> Result<Self::Prepared, InstructionError> {
    let claim = recovery_amount(&message);
    Ok(Prepared {
      stock: Stock::prepare(message, limit)?,
      claim,
    })
  }

  fn execute(
    origin: impl Into<Location>,
    pre: Self::Prepared,
    id: &mut XcmHash,
    credit: Weight,
  ) -> Outcome {
    match current_slot() {
      None => return Stock::execute(origin, pre.stock, id, credit),
      Some(Slot::Free) => SLOT.set(Some(Slot::Reserved)),
      Some(Slot::Recoverable(hash)) => {
        let origin = origin.into();
        if pre.claim.map(|n| ticket_key(origin.clone(), n)) != Some(hash)
          || PolkadotXcm::asset_trap(&hash) != 1
        {
          return Outcome::Error(FULL);
        }
        // Exclude re-entry even after the provisional decrement. Only this
        // closed program has no independent ingress to undo on refusal.
        use frame_support::storage::{TransactionOutcome, with_transaction};
        SLOT.set(Some(Slot::Reserved));
        let result: Result<Outcome, DispatchError> = with_transaction(|| {
          let outcome =
            claim_probe::with_exact_claim(|| Stock::execute(origin, pre.stock, id, credit));
          if matches!(outcome, Outcome::Complete { .. }) {
            assert_eq!(SLOT.get(), Some(Slot::Reserved));
            assert_eq!(PolkadotXcm::asset_trap(&hash), 0);
            TransactionOutcome::Commit(Ok(outcome))
          } else {
            TransactionOutcome::Rollback(Ok(outcome))
          }
        });
        SLOT.set(Some(Slot::Recoverable(hash)));
        return result.unwrap();
      }
      Some(_) => return Outcome::Error(FULL),
    }
    let outcome = Stock::execute(origin, pre.stock, id, credit);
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

fn with_one_slot(test: impl FnOnce()) {
  struct Reset;
  impl Drop for Reset {
    fn drop(&mut self) {
      SLOT.set(None);
    }
  }
  let _reset = Reset;
  assert_eq!(SLOT.replace(Some(Slot::Free)), None);
  new_test_ext().execute_with(test);
}

#[test]
fn blanket_terminal_slot_covers_empty_and_nested_exits_but_blocks_recovery() {
  with_one_slot(|| {
    let id = register_relay_asset();
    let assets = xcm::latest::Assets::from((Location::parent(), 100u128));
    let reserve = ReserveAssetDeposited(assets.clone());
    // No DropAssets on the empty exit. The appendix uses the same VM.
    process_parent(
      Xcm(vec![
        unpaid(),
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

    let ticket = xcm::VersionedAssets::from(assets);
    let hash = trap_one(local(ALICE));

    // Refusal before the VM is not a request to keep the inbound item for later.
    System::reset_events();
    let payload = VersionedXcm::<RuntimeCall>::from(Xcm(vec![unpaid(), reserve, Trap(0)])).encode();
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

fn local(who: AccountId) -> Location {
  Location::new(
    0,
    [AccountId32 {
      network: None,
      id: who.into(),
    }],
  )
}

fn unpaid() -> Instruction<RuntimeCall> {
  UnpaidExecution {
    weight_limit: Unlimited,
    check_origin: Some(Location::parent()),
  }
}

fn trap_one(claimer: Location) -> sp_core::H256 {
  process_parent(
    Xcm(vec![
      unpaid(),
      ReserveAssetDeposited((Location::parent(), 100u128).into()),
      SetHints {
        hints: vec![xcm::latest::Hint::AssetClaimer {
          location: claimer.clone(),
        }]
        .try_into()
        .unwrap(),
      },
      Trap(0),
    ]),
    2,
    false,
  );
  let hash = ticket_key(claimer, 100);
  assert_eq!(PolkadotXcm::asset_trap(&hash), 1);
  assert_eq!(SLOT.get(), Some(Slot::Retained));
  hash
}

fn retain_one(claimer: Location) -> (u32, sp_core::H256) {
  let id = register_relay_asset();
  let hash = trap_one(claimer);
  assert_eq!(
    SLOT.replace(Some(Slot::Recoverable(hash))),
    Some(Slot::Retained)
  );
  (id, hash)
}

#[test]
fn parent_queue_reuses_only_its_singleton_and_restores_it_on_refusal_and_outer_rollback() {
  use frame_support::storage::{TransactionOutcome, with_transaction};
  with_one_slot(|| {
    let (id, hash) = retain_one(Location::parent());
    let origin = AggregateMessageOrigin::Parent;
    let claim = |n: Balance| ClaimAsset {
      assets: (Location::parent(), n).into(),
      ticket: Location::here(),
    };
    let deposit = |beneficiary| DepositAsset {
      assets: AllCounted(1).into(),
      beneficiary,
    };
    let enqueue = |program| {
      System::reset_events();
      let payload = VersionedXcm::<RuntimeCall>::from(Xcm(program)).encode();
      MessageQueue::enqueue_message(payload.as_slice().try_into().unwrap(), origin.clone());
    };
    let service = || {
      MessageQueue::service_queues(crate::configs::MessageQueueServiceWeight::get());
      assert_eq!(MessageQueue::footprint(origin.clone()), Default::default());
    };
    let retained = || {
      assert_eq!(current_slot(), Some(Slot::Recoverable(hash)));
      assert_eq!(PolkadotXcm::asset_trap(&hash), 1);
      assert_eq!(Assets::balance(id, &BOB), 0);
      assert_eq!(Assets::total_issuance(id), 100);
      assert!(!System::events().iter().any(|r| matches!(
        &r.event,
        RuntimeEvent::PolkadotXcm(
          pallet_xcm::Event::AssetsClaimed { .. } | pallet_xcm::Event::AssetsTrapped { .. }
        )
      )));
    };
    let fresh = ReserveAssetDeposited((Location::parent(), 1u128).into());
    for program in [
      vec![unpaid(), claim(99), deposit(local(BOB))],
      vec![unpaid(), fresh.clone(), claim(100), deposit(local(BOB))],
      vec![unpaid(), claim(100), deposit(local(BOB)), fresh.clone()],
      vec![
        unpaid(),
        SetAppendix(Xcm(vec![fresh])),
        claim(100),
        deposit(local(BOB)),
      ],
      vec![
        unpaid(),
        claim(100),
        DepositAsset {
          assets: AllCounted(0).into(),
          beneficiary: local(BOB),
        },
      ],
    ] {
      enqueue(program);
      service();
      assert!(System::events().iter().any(|r| matches!(
        &r.event,
        RuntimeEvent::MessageQueue(QueueEvent::ProcessingFailed {
          error: ProcessMessageError::Unsupported,
          ..
        })
      )));
      retained();
    }
    enqueue(vec![
      unpaid(),
      claim(100),
      deposit(Location::new(0, [GeneralIndex(7)])),
    ]);
    service();
    assert!(System::events().iter().any(|r| matches!(
      &r.event,
      RuntimeEvent::MessageQueue(QueueEvent::Processed { success: false, .. })
    )));
    retained();

    enqueue(vec![unpaid(), claim(100), deposit(local(BOB))]);
    let deliver = || {
      service();
      assert!(System::events().iter().any(|r| matches!(
        &r.event,
        RuntimeEvent::MessageQueue(QueueEvent::Processed { success: true, .. })
      )));
      assert_eq!(current_slot(), Some(Slot::Free));
      assert_eq!(PolkadotXcm::asset_trap(&hash), 0);
      assert_eq!(Assets::balance(id, &BOB), 100);
      assert_eq!(Assets::total_issuance(id), 100);
    };
    let before = sp_io::storage::root(crate::VERSION.state_version());
    let rolled_back: Result<(), DispatchError> = with_transaction(|| {
      deliver();
      TransactionOutcome::Rollback(Ok(()))
    });
    rolled_back.unwrap();
    assert_eq!(sp_io::storage::root(crate::VERSION.state_version()), before);
    retained();
    deliver();
  });
}

#[test]
fn direct_claim_reuses_only_the_claimers_ticket_without_signed_admission() {
  with_one_slot(|| {
    let (id, hash) = retain_one(local(ALICE));
    let claim = |who, destination| {
      PolkadotXcm::claim_assets(
        RuntimeOrigin::signed(who),
        Box::new(xcm::VersionedAssets::from(xcm::latest::Assets::from((
          Location::parent(),
          100u128,
        )))),
        Box::new(xcm::VersionedLocation::from(destination)),
      )
    };
    let error =
      |index, error: XcmError| pallet_xcm::Error::<Runtime>::LocalExecutionIncompleteWithError {
        index,
        error: error.into(),
      };
    assert_noop!(claim(BOB, local(BOB)), error(FULL.index, FULL.error));
    assert_noop!(
      claim(ALICE, Location::new(0, [GeneralIndex(7)])),
      error(1, XcmError::FailedToTransactAsset(""))
    );
    assert_eq!(current_slot(), Some(Slot::Recoverable(hash)));
    assert_eq!(PolkadotXcm::asset_trap(&hash), 1);
    // A valid destination must not turn a 99-unit credit into a 100-unit settlement.
    use frame_support::traits::{
      fungibles::Mutate,
      tokens::{Fortitude, Preservation},
    };
    let funding = Balance::MAX - 199;
    assert_eq!(Assets::mint_into(id, &ALICE, funding), Ok(funding));
    assert_noop!(claim(ALICE, local(BOB)), error(0, XcmError::UnknownClaim));
    assert_eq!(PolkadotXcm::asset_trap(&hash), 1);
    assert_eq!(current_slot(), Some(Slot::Recoverable(hash)));
    assert_eq!(Assets::balance(id, &BOB), 0);
    assert_eq!(
      Assets::burn_from(
        id,
        &ALICE,
        1,
        Preservation::Preserve,
        Precision::Exact,
        Fortitude::Polite
      ),
      Ok(1)
    );
    assert_eq!(claim(ALICE, local(BOB)), Ok(()));
    assert_eq!(current_slot(), Some(Slot::Free));
    assert_eq!(PolkadotXcm::asset_trap(&hash), 0);
    assert_eq!(Assets::balance(id, &BOB), 100);
    assert_noop!(claim(ALICE, local(BOB)), error(0, XcmError::UnknownClaim));
  });
}
