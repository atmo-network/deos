//! Test only: one admission slot per executor invocation, not a custody implementation.
use super::*;
use crate::{
  MessageQueue, System,
  pallet_assets::Event as AssetEvent,
  tests::common::{ALICE, BOB, new_test_ext},
};
use held_assets::{assert_processed_once, assert_retained};
use polkadot_sdk::{
  cumulus_primitives_core::AggregateMessageOrigin,
  frame_support::traits::{
    EnqueueMessage, ProcessMessageError, QueueFootprintQuery, ServiceQueues, fungibles::Inspect,
  },
  pallet_message_queue::Event as QueueEvent,
};
use std::cell::RefCell;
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

#[derive(Clone, Debug, PartialEq, Eq)]
struct Singleton {
  origin: Location,
  amount: Balance,
}

impl Singleton {
  fn outstanding(&self) -> Balance {
    held(&self.origin, Location::parent())
  }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Slot {
  Free,
  Reserved,
  Retained,
  // The fixture supplies one real, outstanding singleton; storage owns its lifetime.
  Recoverable(Singleton),
}

fn current_slot() -> Option<Slot> {
  match SLOT.with_borrow(Clone::clone) {
    Some(Slot::Recoverable(ticket)) if ticket.outstanding() == 0 => Some(Slot::Free),
    other => other,
  }
}

thread_local! {
  static SLOT: RefCell<Option<Slot>> = const { RefCell::new(None) };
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
  // A single final topic identifies a retry, but cannot change its entitlement.
  let body = match body {
    [body @ .., SetTopic(_)] => body,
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

pub(super) fn ticket_key(origin: Location, n: Balance) -> sp_core::H256 {
  let assets = xcm::latest::Assets::from((Location::parent(), n));
  sp_io::hashing::blake2_256(&(origin, xcm::VersionedAssets::from(assets)).encode()).into()
}

impl ExecuteXcm<RuntimeCall> for ScopedExecutor {
  type Prepared = Prepared;

  fn prepare(message: Xcm<RuntimeCall>, limit: Weight) -> Result<Self::Prepared, InstructionError> {
    crate::tests::production_block_replay::parent_dmp::queue_layers::observe_prepare();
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
      None if claim_identity::active() => {
        let origin = origin.into();
        return claim_identity::recover(origin.clone(), pre.claim, || {
          Stock::execute(origin, pre.stock, id, credit)
        });
      }
      None => return Stock::execute(origin, pre.stock, id, credit),
      Some(Slot::Free) => SLOT.set(Some(Slot::Reserved)),
      Some(Slot::Recoverable(ticket)) => {
        let origin = origin.into();
        if origin != ticket.origin
          || pre.claim != Some(ticket.amount)
          || ticket.outstanding() != ticket.amount
        {
          return Outcome::Error(FULL);
        }
        // Exclude re-entry even after the provisional decrement. Only this
        // closed program has no independent ingress to undo on refusal.
        use frame_support::storage::{TransactionOutcome, with_transaction};
        SLOT.replace(Some(Slot::Reserved));
        let result: Result<Outcome, DispatchError> = with_transaction(|| {
          let outcome = Stock::execute(origin, pre.stock, id, credit);
          if matches!(outcome, Outcome::Complete { .. }) {
            assert_eq!(SLOT.with_borrow(Clone::clone), Some(Slot::Reserved));
            assert_eq!(ticket.outstanding(), 0);
            TransactionOutcome::Commit(Ok(outcome))
          } else {
            TransactionOutcome::Rollback(Ok(outcome))
          }
        });
        SLOT.replace(Some(Slot::Recoverable(ticket.clone())));
        return result.unwrap();
      }
      Some(_) => return Outcome::Error(FULL),
    }
    let outcome = Stock::execute(origin, pre.stock, id, credit);
    if SLOT.with_borrow(Clone::clone) == Some(Slot::Reserved) {
      SLOT.replace(Some(Slot::Free));
    }
    outcome
  }

  fn charge_fees(origin: impl Into<Location>, fees: xcm::latest::Assets) -> XcmResult {
    Stock::charge_fees(origin, fees)
  }
}

pub(in crate::configs::xcm_config) fn observe_drop(context: &XcmContext) {
  if SLOT.with_borrow(Clone::clone).is_none() {
    return;
  }
  assert_eq!(SLOT.with_borrow(Clone::clone), Some(Slot::Reserved));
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
      SLOT.replace(None);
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
    assert_eq!(SLOT.with_borrow(Clone::clone), Some(Slot::Free));

    let request = xcm::VersionedAssets::from(assets);
    let ticket = trap_one(local(ALICE));

    // The unwrapped SDK retires a pre-VM refusal as Unsupported. The
    // configured processor must retain the very same unissued reserve.
    use frame_support::{traits::ProcessMessage, weights::WeightMeter};
    type Unwrapped =
      xcm_builder::ProcessXcmMessage<AggregateMessageOrigin, ScopedExecutor, RuntimeCall>;
    let program = Xcm(vec![unpaid(), reserve, Trap(0)]);
    let wire = VersionedXcm::from(program.clone()).encode();
    let mut meter = WeightMeter::new();
    assert_eq!(
      Unwrapped::process_message(
        &wire,
        AggregateMessageOrigin::Parent,
        &mut meter,
        &mut [3; 32]
      ),
      Err(ProcessMessageError::Unsupported)
    );
    let charge = UnitWeightCost::get().saturating_mul(3);
    assert_eq!(meter.consumed(), charge);
    assert_retained(program, charge, || {
      assert_eq!(current_slot(), Some(Slot::Retained));
      assert_eq!(ticket.outstanding(), 100);
      assert_eq!(Assets::total_issuance(id), 100);
    });

    let claim = || {
      PolkadotXcm::claim_assets(
        RuntimeOrigin::signed(ALICE),
        Box::new(request.clone()),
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
    assert_eq!(ticket.outstanding(), ticket.amount);
    assert_eq!(Assets::balance(id, &BOB), 0);
    // Supply synthetic headroom only: the existing ticket and request are unchanged.
    assert_eq!(SLOT.replace(Some(Slot::Free)), Some(Slot::Retained));
    assert_eq!(claim(), Ok(()));
    assert_eq!(ticket.outstanding(), 0);
    assert_eq!(Assets::balance(id, &BOB), 100);
    assert_eq!(SLOT.with_borrow(Clone::clone), Some(Slot::Free));
    assert_processed_once(false, || {
      assert_eq!(current_slot(), Some(Slot::Retained));
      assert_eq!(Assets::balance(id, &BOB), 100);
      assert_eq!(Assets::total_issuance(id), 200);
      assert_parent_backing(id, 100);
    });
  });
}

pub(super) fn local(who: AccountId) -> Location {
  Location::new(
    0,
    [AccountId32 {
      network: None,
      id: who.into(),
    }],
  )
}

pub(super) fn unpaid() -> Instruction<RuntimeCall> {
  UnpaidExecution {
    weight_limit: Unlimited,
    check_origin: Some(Location::parent()),
  }
}

fn trap_one(claimer: Location) -> Singleton {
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
  let ticket = Singleton {
    origin: claimer,
    amount: 100,
  };
  assert_eq!(ticket.outstanding(), ticket.amount);
  assert_eq!(SLOT.with_borrow(Clone::clone), Some(Slot::Retained));
  ticket
}

fn retain_one(claimer: Location) -> (u32, Singleton) {
  let id = register_relay_asset();
  let ticket = trap_one(claimer);
  bind_singleton(ticket.clone());
  (id, ticket)
}

fn bind_singleton(ticket: Singleton) {
  assert_eq!(ticket.outstanding(), ticket.amount);
  assert_eq!(
    SLOT.replace(Some(Slot::Recoverable(ticket))),
    Some(Slot::Retained)
  );
}

fn enqueue_parent(payload: &[u8]) {
  System::reset_events();
  MessageQueue::enqueue_message(payload.try_into().unwrap(), AggregateMessageOrigin::Parent);
}

fn service_parent() {
  MessageQueue::service_queues(crate::configs::MessageQueueServiceWeight::get());
  assert_eq!(
    MessageQueue::footprint(AggregateMessageOrigin::Parent),
    Default::default()
  );
}

fn rollback_service(run: impl FnOnce()) -> Vec<u8> {
  use frame_support::storage::{TransactionOutcome, with_transaction};
  let before = sp_io::storage::root(crate::VERSION.state_version());
  let rolled_back: Result<(), DispatchError> = with_transaction(|| {
    run();
    TransactionOutcome::Rollback(Ok(()))
  });
  rolled_back.unwrap();
  assert_eq!(sp_io::storage::root(crate::VERSION.state_version()), before);
  before
}

#[test]
fn root_fee_retry_accepts_one_trailing_topic_with_or_without_spare_capacity() {
  use crate::tests::production_block_replay::parent_dmp::{
    ROOT_FEE_RETRY_PAYLOAD, SPLIT_FEE, assert_fee_custody, fee_only_payment,
  };
  use sp_io::hashing::blake2_256;

  let tagged = ROOT_FEE_RETRY_PAYLOAD;
  let mut input = tagged;
  let wire = VersionedXcm::<RuntimeCall>::decode_all_with_mem_and_depth_limit(&mut input).unwrap();
  assert_eq!(wire.encode(), tagged);
  let mut program = Xcm::<RuntimeCall>::try_from(wire).unwrap();
  assert_eq!(recovery_amount(&program), Some(SPLIT_FEE));
  let topic = [42; 32];
  assert_eq!(program.0.pop(), Some(SetTopic(topic)));
  assert_eq!(recovery_amount(&program), Some(SPLIT_FEE));
  let plain = VersionedXcm::from(program).encode();
  assert_eq!((tagged.len(), plain.len()), (93, 60));

  let ticket = Singleton {
    origin: Location::parent(),
    amount: SPLIT_FEE,
  };
  for (payload, tail) in [(tagged, Some(topic)), (plain.as_slice(), None)] {
    let check = |at_capacity: bool| {
      assert_eq!(current_slot(), at_capacity.then_some(Slot::Free));
      let id = register_relay_asset();
      assert_fee_custody(id, 0, 0);
      enqueue_parent(&fee_only_payment());
      service_parent();
      if at_capacity {
        bind_singleton(ticket.clone());
      }
      let retained = || {
        assert_eq!(
          current_slot(),
          at_capacity.then_some(Slot::Recoverable(ticket.clone()))
        );
        assert_fee_custody(id, 1, 0);
      };
      retained();
      enqueue_parent(payload);
      let retry = || {
        service_parent();
        let mut queue = Vec::new();
        let mut xcm = Vec::new();
        for record in System::events() {
          match record.event {
            RuntimeEvent::MessageQueue(event) => queue.push(event),
            RuntimeEvent::PolkadotXcm(event) => xcm.push(event),
            _ => (),
          }
        }
        let raw_id = blake2_256(payload);
        let [outcome]: [_; 1] = queue.try_into().unwrap();
        match outcome {
          QueueEvent::Processed {
            origin: AggregateMessageOrigin::Parent,
            id,
            success: true,
            ..
          } => assert_eq!(id.0, tail.unwrap_or(raw_id)),
          other => panic!("unexpected Parent retry: {other:?}"),
        }
        let assets = xcm::latest::Assets::from((Location::parent(), SPLIT_FEE));
        let claim = pallet_xcm::Event::AssetsClaimed {
          hash: ticket_key(Location::parent(), SPLIT_FEE),
          origin: Location::parent(),
          assets: xcm::VersionedAssets::from(assets),
        };
        assert_eq!(xcm, [claim]);
        assert_eq!(current_slot(), at_capacity.then_some(Slot::Free));
        assert_fee_custody(id, 1, 1);
      };
      let queued_root = rollback_service(retry);
      retained();
      retry();
      queued_root
    };
    // Same queued state, different test-only admission. No beneficiary authorization is inferred.
    let ordinary = new_test_ext().execute_with(|| check(false));
    with_one_slot(|| assert_eq!(check(true), ordinary));
  }
}

#[test]
fn parent_queue_reuses_only_its_singleton_and_restores_it_on_refusal_and_outer_rollback() {
  with_one_slot(|| {
    let (id, ticket) = retain_one(Location::parent());
    let claim = |n: Balance| ClaimAsset {
      assets: (Location::parent(), n).into(),
      ticket: Location::here(),
    };
    let deposit = |beneficiary| DepositAsset {
      assets: AllCounted(1).into(),
      beneficiary,
    };
    let enqueue =
      |program| enqueue_parent(&VersionedXcm::<RuntimeCall>::from(Xcm(program)).encode());
    let retained = || {
      assert_eq!(current_slot(), Some(Slot::Recoverable(ticket.clone())));
      assert_eq!(ticket.outstanding(), ticket.amount);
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
      vec![
        unpaid(),
        claim(100),
        deposit(local(BOB)),
        SetTopic([1; 32]),
        SetTopic([2; 32]),
      ],
      vec![unpaid(), claim(100), SetTopic([1; 32]), deposit(local(BOB))],
      vec![
        unpaid(),
        SetAppendix(Xcm(vec![fresh.clone()])),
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
      service_parent();
      assert!(System::events().iter().any(|r| matches!(
        &r.event,
        RuntimeEvent::MessageQueue(QueueEvent::ProcessingFailed {
          error: ProcessMessageError::Unsupported,
          ..
        })
      )));
      retained();
    }
    // A fresh top-level reserve must survive the same pre-VM refusal.
    // Roll back the test enqueue as well to isolate each blocked FIFO head.
    for program in [
      vec![unpaid(), fresh.clone(), claim(100), deposit(local(BOB))],
      vec![unpaid(), claim(100), deposit(local(BOB)), fresh],
    ] {
      rollback_service(|| assert_retained(Xcm(program), UnitWeightCost::get(), retained));
      retained();
    }
    enqueue(vec![
      unpaid(),
      claim(100),
      deposit(Location::new(0, [GeneralIndex(7)])),
    ]);
    service_parent();
    assert!(System::events().iter().any(|r| matches!(
      &r.event,
      RuntimeEvent::MessageQueue(QueueEvent::Processed { success: false, .. })
    )));
    retained();

    enqueue(vec![unpaid(), claim(100), deposit(local(BOB))]);
    let deliver = || {
      service_parent();
      assert!(System::events().iter().any(|r| matches!(
        &r.event,
        RuntimeEvent::MessageQueue(QueueEvent::Processed { success: true, .. })
      )));
      assert_eq!(current_slot(), Some(Slot::Free));
      assert_eq!(ticket.outstanding(), 0);
      assert_eq!(Assets::balance(id, &BOB), 100);
      assert_eq!(Assets::total_issuance(id), 100);
    };
    rollback_service(deliver);
    retained();
    deliver();
  });
}

#[test]
fn direct_claim_reuses_only_the_claimers_ticket_without_signed_admission() {
  with_one_slot(|| {
    let (id, ticket) = retain_one(local(ALICE));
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
    assert_eq!(current_slot(), Some(Slot::Recoverable(ticket.clone())));
    assert_eq!(ticket.outstanding(), ticket.amount);
    // The trap already holds the credit. Retrying needs no issuance headroom.
    use frame_support::traits::fungibles::Mutate;
    let funding = Balance::MAX - 100;
    assert_eq!(Assets::mint_into(id, &ALICE, funding), Ok(funding));
    assert_eq!(claim(ALICE, local(BOB)), Ok(()));
    assert_eq!(Assets::total_issuance(id), Balance::MAX);
    assert_eq!(current_slot(), Some(Slot::Free));
    assert_eq!(ticket.outstanding(), 0);
    assert_eq!(Assets::balance(id, &BOB), 100);
    assert_noop!(claim(ALICE, local(BOB)), error(0, XcmError::UnknownClaim));
  });
}
