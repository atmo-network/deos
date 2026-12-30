//! Native queue controls for the same processor as the raw benchmark cases.
use super::*;
use crate::configs::parent_service::{reserve_shortfall, single_head_control};
use parent_split::{CHECK, COLLECTION, QueueWeights, attempt, execution, split};

fn relay_split() -> Xcm<()> {
  let VersionedXcm::V5(msg) =
    VersionedXcm::<()>::decode_all_with_mem_and_depth_limit(&mut &RELAY_SPLIT_PAYLOAD[..]).unwrap()
  else {
    panic!("expected V5 relay wire")
  };
  msg
}

#[test]
fn parent_split_recognizes_terms_not_topic_or_funding() {
  let mut msg = relay_split();
  let terms = Some((SPLIT_FEE, PRINCIPAL, AccountId::new([9; 32])));
  assert_eq!(queue::parent_split(&msg), terms);
  assert_eq!(split(RELAY_SPLIT_PAYLOAD), terms);
  assert!(matches!(msg.0.pop(), Some(SetTopic(_))));
  let bare = VersionedXcm::V5(msg.clone()).encode();
  assert_eq!(bare.len(), 76);
  assert_eq!(queue::parent_split(&msg), terms);
  assert_eq!(split(&bare), None);
  msg.0.push(SetTopic(
    crate::tests::production_block_replay::parent_dmp::ROUTER_SPLIT_TOPIC,
  ));
  assert_eq!(queue::parent_split(&msg), terms);
  assert_eq!(split(&VersionedXcm::V5(msg.clone()).encode()), terms);
  msg.0.push(SetTopic([8; 32]));
  assert_eq!(queue::parent_split(&msg), None);
}

fn small_split() -> Xcm<()> {
  let mut msg = relay_split();
  let fee: Asset = (Location::parent(), 1u128).into();
  msg.0[0] = ReserveAssetDeposited(fee.clone().into());
  msg.0[1] = PayFees { asset: fee };
  msg.0[5] = SetTopic([7; 32]);
  msg
}

#[test]
fn coverage_requires_the_exact_parent_split_shape() {
  let encode = |msg| VersionedXcm::V5(msg).encode();
  let mut msg = small_split();
  let body = encode(msg.clone());
  assert_eq!(split(&body), Some((1, PRINCIPAL, AccountId::new([9; 32]))));
  // A sibling cannot enter the fee path even with the same bytes and a full meter.
  let mut meter = WeightMeter::new();
  let mut id = [1; 32];
  let origin = AggregateMessageOrigin::Sibling(1000u32.into());
  let decision =
    parent_split::process::<TrialQuote>(&origin, &body, &mut meter, &mut id, attempt());
  assert_eq!(decision.queue_result(), None);
  assert_eq!(meter.consumed(), Weight::zero());
  assert_eq!(id, [1; 32]);
  assert_eq!(split(&[body.as_slice(), &[0]].concat()), None);
  for (index, replacement) in [
    (0, ReserveAssetDeposited((Location::parent(), 2u128).into())),
    (
      1,
      PayFees {
        asset: (Location::here(), 1u128).into(),
      },
    ),
    (
      2,
      ReserveAssetDeposited((Location::here(), PRINCIPAL).into()),
    ),
    (3, ClearError),
    (
      4,
      DepositAsset {
        assets: Wild(All),
        beneficiary: local(sink()),
      },
    ),
    (
      4,
      DepositAsset {
        assets: Wild(AllCounted(1)),
        beneficiary: Location::parent(),
      },
    ),
    (5, RefundSurplus),
  ] {
    let mut changed = msg.clone();
    changed.0[index] = replacement;
    assert_eq!(split(&encode(changed)), None);
  }
  msg.0.push(ClearOrigin);
  assert_eq!(split(&encode(msg)), None);
}

fn with_parent(run: impl Fn(u32)) {
  for preset in crate::genesis_config_presets::preset_names() {
    TestExternalities::new(preset_genesis_storage(&[], &preset)).execute_with(|| {
      System::set_block_number(1);
      run(AssetRegistry::location_to_asset(Location::parent()).unwrap());
    });
  }
}

fn page() -> Vec<u8> {
  pallet_message_queue::Pages::<Runtime>::get(AggregateMessageOrigin::Parent, 0)
    .unwrap()
    .encode()
}

#[test]
fn cover_cannot_extend_the_service_meter() {
  for short in [Weight::from_parts(1, 0), Weight::from_parts(0, 1)] {
    for (limit, spent, visits) in [
      (CHECK - short, Weight::zero(), 0),
      (attempt() - short, CHECK, 1),
    ] {
      let overhead = single_head_control::<QueueWeights>();
      let mut meter = WeightMeter::with_consumed_and_limit(overhead, overhead + limit);
      let (result, trial) = with_trial(SPLIT_FEE + 1, false, Some(attempt()), || {
        process_split(RELAY_SPLIT_PAYLOAD, &mut meter, &mut [0; 32])
      });
      assert_eq!(result, Some(Err(ProcessMessageError::Yield)));
      assert_eq!(meter.consumed(), overhead + spent);
      assert_eq!(trial.visits, visits);
      assert_eq!(trial.covered_attempts, 0);
    }
  }
}

#[test]
fn ordinary_work_and_failed_attempts_cannot_reopen_the_window() {
  let first = single_head_control::<QueueWeights>() + CHECK;
  let limit = crate::configs::MessageQueueServiceWeight::get();
  let reserve = |meter: &mut WeightMeter| {
    reserve_shortfall::<QueueWeights>(meter, attempt(), CHECK, COLLECTION, execution())
  };
  for unit in [Weight::from_parts(1, 0), Weight::from_parts(0, 1)] {
    for spent in [first - unit, first + unit] {
      let mut meter = WeightMeter::with_consumed_and_limit(spent, limit);
      assert!(reserve(&mut meter).is_none());
      assert_eq!(meter.consumed(), spent);
    }
    let mut meter = WeightMeter::with_consumed_and_limit(first, limit);
    let mut child = reserve(&mut meter).unwrap();
    assert_eq!(child.limit(), execution());
    assert!(child.try_consume(execution() + unit).is_err());
    // Even an unused execution slice (e.g. preflight refusal) is not returned.
    assert_eq!(meter.consumed(), first + COLLECTION + execution());
    meter.try_consume(CHECK).unwrap();
    assert!(reserve(&mut meter).is_none());
  }
}

#[test]
fn one_unit_offers_share_a_two_axis_limit_and_resume_without_reenqueue() {
  let body = VersionedXcm::V5(small_split()).encode();
  with_parent(|id| {
    let parent = AggregateMessageOrigin::Parent;
    let recipient = AccountId::new([9; 32]);
    for _ in 0..2 {
      MessageQueue::enqueue_message(body.as_slice().try_into().unwrap(), parent.clone());
    }
    let original = page();
    let check = |n: u128| {
      assert_eq!(Assets::balance(id, &recipient), n * PRINCIPAL);
      assert_eq!(Assets::balance(id, &sink()), n);
      assert_eq!(Assets::total_issuance(id), n * (PRINCIPAL + 1));
      assert_eq!(
        MessageQueue::footprint(parent.clone()).storage.count,
        2 - n as u64
      );
    };
    for short in [Weight::from_parts(1, 0), Weight::from_parts(0, 1)] {
      let limit = attempt() - short;
      let trial = run_service(SPLIT_FEE, false, Some(limit));
      assert_eq!(trial.covered_attempts, 0);
      assert_eq!(trial.visits, 2);
      assert_eq!(page(), original);
      check(0);
    }
    for n in 1..=2 {
      let trial = run_service(SPLIT_FEE, false, Some(attempt()));
      assert_eq!(trial.covered_attempts, 1);
      check(n);
    }
    assert_eq!(run_service(SPLIT_FEE, false, Some(attempt())).visits, 0);
    check(2);
  });
}

#[test]
fn earlier_paid_work_closes_the_window_but_later_paid_work_can_still_run() {
  let cheap = VersionedXcm::V5(small_split()).encode();
  for paid_first in [true, false] {
    with_parent(|id| {
      let parent = AggregateMessageOrigin::Parent;
      let mut bodies = [RELAY_SPLIT_PAYLOAD, cheap.as_slice()];
      if !paid_first {
        bodies.reverse();
      }
      for body in bodies {
        MessageQueue::enqueue_message(body.try_into().unwrap(), parent.clone());
      }
      let (_, trial) = with_trial(SPLIT_FEE, false, Some(attempt()), || {
        service_queues();
        let pending = MessageQueue::footprint(parent.clone()).storage.count;
        assert_eq!(pending, u64::from(paid_first));
        assert_eq!(
          Assets::balance(id, &sink()),
          SPLIT_FEE + u128::from(!paid_first)
        );
        service_queues();
        assert_eq!(MessageQueue::footprint(parent), Default::default());
        assert_eq!(Assets::balance(id, &sink()), SPLIT_FEE + 1);
        assert_eq!(Assets::balance(id, &AccountId::new([9; 32])), 2 * PRINCIPAL);
        assert_eq!(Assets::total_issuance(id), SPLIT_FEE + 1 + 2 * PRINCIPAL);
      });
      assert_eq!(trial.covered_attempts, 1);
    });
  }
}

#[test]
fn parent_split_needs_only_combined_issuance_room_before_collection() {
  use frame_support::traits::{
    fungibles::Mutate,
    tokens::{Fortitude, Preservation},
  };
  // Resolve both credits at full issuance, including surplus in the fees register.
  for (principal, price) in [
    (PRINCIPAL, SPLIT_FEE + 1),
    (1, SPLIT_FEE + 1),
    (1, SPLIT_FEE),
    (1, SPLIT_FEE - 1),
  ] {
    let required = SPLIT_FEE + principal;
    let mut msg = relay_split();
    msg.0[2] = ReserveAssetDeposited((Location::parent(), principal).into());
    let body = VersionedXcm::V5(msg).encode();
    with_parent(|id| {
      let holder = AccountId::new([17; 32]);
      let funding = Balance::MAX - required + 1;
      assert_eq!(Assets::mint_into(id, &holder, funding), Ok(funding));
      let parent = AggregateMessageOrigin::Parent;
      MessageQueue::enqueue_message(body.as_slice().try_into().unwrap(), parent.clone());
      let original = page();
      let events = System::events();
      run_service(price, false, Some(attempt()));
      assert_eq!(page(), original);
      assert_eq!(System::events(), events);
      assert_eq!(Assets::total_issuance(id), funding);
      assert_eq!(Assets::balance(id, &sink()), 0);
      assert_eq!(Assets::balance(id, &AccountId::new([9; 32])), 0);
      assert_eq!(
        Assets::burn_from(
          id,
          &holder,
          1,
          Preservation::Preserve,
          Precision::Exact,
          Fortitude::Polite
        ),
        Ok(1)
      );
      run_service(price, false, Some(attempt()));
      assert_eq!(MessageQueue::footprint(parent), Default::default());
      assert_eq!(Assets::total_issuance(id), Balance::MAX);
      assert_eq!(Assets::balance(id, &sink()), price.min(SPLIT_FEE));
      assert_eq!(Assets::balance(id, &AccountId::new([9; 32])), principal);
      assert_parent_backing(id, u128::from(price < SPLIT_FEE));
    });
  }
}

#[test]
fn failed_foreign_credit_rolls_back_both_legs_but_not_the_attempt() {
  use crate::configs::assets_config::AssetRegistryAccount;
  use frame_support::{assert_ok, traits::fungibles::Mutate};
  let recipient = AccountId::new([9; 32]);
  for blocked in [sink(), recipient.clone()] {
    with_parent(|id| {
      let admin = || RuntimeOrigin::signed(AssetRegistryAccount::get());
      assert_eq!(Assets::mint_into(id, &blocked, 1), Ok(1));
      assert_ok!(Assets::block(admin(), id, blocked.clone().into()));
      let parent = AggregateMessageOrigin::Parent;
      MessageQueue::enqueue_message(RELAY_SPLIT_PAYLOAD.try_into().unwrap(), parent.clone());
      let original = page();
      let events = System::events();
      let check = |n: u128| {
        assert_eq!(Assets::total_issuance(id), 1 + n * (SPLIT_FEE + PRINCIPAL));
        for (who, value) in [(sink(), SPLIT_FEE), (recipient.clone(), PRINCIPAL)] {
          assert_eq!(
            Assets::balance(id, &who),
            u128::from(who == blocked) + n * value
          );
        }
        assert_parent_backing(id, 0);
      };
      let (refused, baseline) =
        with_trial(SPLIT_FEE + 1, false, Some(Weight::zero()), service_queues);
      assert_eq!((baseline.visits, baseline.covered_attempts), (2, 0));
      let (failed, trial) = with_trial(SPLIT_FEE + 1, false, Some(attempt()), service_queues);
      assert_eq!((trial.visits, trial.covered_attempts), (2, 1));
      // Same queue overhead and two recognitions. One failed attempt pays exactly once.
      assert_eq!(failed, refused + COLLECTION + execution());
      assert_eq!(page(), original);
      assert_eq!(System::events(), events);
      check(0);
      assert_ok!(Assets::thaw(admin(), id, blocked.clone().into()));
      let trial = run_service(SPLIT_FEE + 1, false, Some(attempt()));
      assert_eq!(trial.visits, 1);
      assert_eq!(MessageQueue::footprint(parent), Default::default());
      check(1);
    });
  }
}
