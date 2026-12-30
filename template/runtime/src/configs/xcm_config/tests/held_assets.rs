//! Check actual trap custody, partial settlement and the instruction commit boundary.

use super::*;
use crate::{
  MessageQueue, System,
  pallet_assets::Event as AssetEvent,
  tests::common::{ALICE, BOB, new_test_ext},
};
use frame_support::{
  assert_ok,
  traits::{
    EnqueueMessage, ProcessMessage, ProcessMessageError, QueueFootprintQuery, ServiceQueues,
    fungibles::{Inspect, Mutate},
  },
  weights::WeightMeter,
};
use polkadot_sdk::cumulus_primitives_core::AggregateMessageOrigin;
use terminal_capacity::{local, unpaid};

fn execute(wire: &[u8], limit: Weight) -> (Result<bool, ProcessMessageError>, Weight) {
  let mut meter = WeightMeter::with_limit(limit);
  let mut id = [1; 32];
  let result = <Runtime as pallet_message_queue::Config>::MessageProcessor::process_message(
    wire,
    AggregateMessageOrigin::Parent,
    &mut meter,
    &mut id,
  );
  assert_eq!(id, [1; 32]);
  (result, meter.consumed())
}

fn assets(amount: Balance) -> xcm::latest::Assets {
  (Location::parent(), amount).into()
}

fn deposit(who: AccountId) -> Instruction<RuntimeCall> {
  DepositAsset {
    assets: AllCounted(1).into(),
    beneficiary: local(who),
  }
}

fn refused_deposit() -> Instruction<RuntimeCall> {
  DepositAsset {
    assets: AllCounted(1).into(),
    beneficiary: Location::new(0, [GeneralIndex(7)]),
  }
}

fn claim(amount: Balance) -> Instruction<RuntimeCall> {
  ClaimAsset {
    assets: assets(amount),
    ticket: Location::here(),
  }
}

fn trap(amount: Balance, nonce: u8) {
  process_parent(
    Xcm(vec![
      unpaid(),
      ReserveAssetDeposited(assets(amount)),
      Trap(0),
    ]),
    nonce,
    false,
  );
}

fn service_queue() -> Weight {
  MessageQueue::service_queues(crate::configs::MessageQueueServiceWeight::get())
}

// Inspect the real queue after two attempts. A retained item includes the
// complete wire program and its page cursor. Both attempts pay for work.
#[track_caller]
pub(super) fn assert_retained(message: Xcm<RuntimeCall>, minimum: Weight, check: impl Fn()) {
  let parent = AggregateMessageOrigin::Parent;
  let wire = VersionedXcm::from(message).encode();
  MessageQueue::enqueue_message(wire.as_slice().try_into().unwrap(), parent.clone());
  // Earlier service may already have retired page zero.
  let pages = || {
    pallet_message_queue::Pages::<Runtime>::iter_prefix(&parent)
      .map(|(index, page)| (index, page.encode()))
      .collect::<Vec<_>>()
  };
  let initial = pages();
  assert_eq!(initial.len(), 1);
  let footprint = MessageQueue::footprint(parent.clone());
  System::reset_events();
  for _ in 0..2 {
    assert!(service_queue().all_gte(minimum));
    assert_eq!(pages(), initial);
    assert_eq!(MessageQueue::footprint(parent.clone()), footprint);
    assert!(!System::events().iter().any(|r| matches!(
      r.event,
      RuntimeEvent::MessageQueue(
        pallet_message_queue::Event::Processed { .. }
          | pallet_message_queue::Event::ProcessingFailed { .. }
      ) | RuntimeEvent::Assets(AssetEvent::IssuedCredit { .. })
        | RuntimeEvent::PolkadotXcm(pallet_xcm::Event::AssetsTrapFailed { .. })
    )));
    check();
  }
}

#[track_caller]
fn parent_processor_weight(expected: bool) -> Weight {
  use polkadot_sdk::pallet_message_queue::Event::Processed;
  assert_eq!(
    MessageQueue::footprint(AggregateMessageOrigin::Parent),
    Default::default()
  );
  let mut outcomes = System::events().into_iter().filter_map(|r| match r.event {
    RuntimeEvent::MessageQueue(Processed {
      origin: AggregateMessageOrigin::Parent,
      success,
      weight_used,
      ..
    }) => Some((success, weight_used)),
    _ => None,
  });
  let (success, weight) = outcomes.next().expect("Parent message processed");
  assert_eq!(success, expected);
  assert_eq!(outcomes.next(), None);
  weight
}

#[track_caller]
pub(super) fn assert_processed_once(expected: bool, check: impl Fn()) {
  System::reset_events();
  for _ in 0..2 {
    service_queue();
    parent_processor_weight(expected);
    check();
  }
}

#[track_caller]
fn assert_delivered_once(class: u32, amount: Balance, supply: Balance) {
  assert_processed_once(true, || {
    assert_eq!(Assets::balance(class, &BOB), amount);
    assert_eq!(Assets::total_issuance(class), supply);
    assert_parent_backing(class, 0);
  });
}

#[test]
fn parent_queue_keeps_an_unbound_reserve_until_first_registration() {
  new_test_ext().execute_with(|| {
    let message = Xcm(vec![
      unpaid(),
      ReserveAssetDeposited(assets(100)),
      deposit(BOB),
    ]);
    assert_retained(message, UnitWeightCost::get().saturating_mul(2), || {
      assert_eq!(
        crate::AssetRegistry::location_to_asset(Location::parent()),
        None
      );
      assert_eq!(held(&Location::parent(), Location::parent()), 0);
    });
    let class = register_relay_asset();
    assert_delivered_once(class, 100, 100);
  });
}

#[test]
fn parent_queue_retains_a_failed_reserve_even_if_a_handler_clears_the_error() {
  for in_appendix in [false, true] {
    new_test_ext().execute_with(|| {
      let reserve = ReserveAssetDeposited(assets(100));
      let message = if in_appendix {
        Xcm(vec![
          unpaid(),
          SetAppendix(Xcm(vec![reserve, deposit(BOB)])),
        ])
      } else {
        Xcm(vec![
          unpaid(),
          SetErrorHandler(Xcm(vec![ClearError])),
          reserve,
          deposit(BOB),
        ])
      };
      assert_retained(message, UnitWeightCost::get(), || {
        assert_eq!(held(&Location::parent(), Location::parent()), 0);
      });
      assert_delivered_once(register_relay_asset(), 100, 100);
    });
  }
}

#[test]
fn parent_queue_keeps_an_unbound_fee_until_issue_then_traps_on_payment_refusal() {
  new_test_ext().execute_with(|| {
    let message = Xcm(vec![
      ReserveAssetDeposited(assets(100)),
      ClearOrigin,
      BuyExecution {
        fees: (Location::parent(), 100u128).into(),
        weight_limit: Unlimited,
      },
      deposit(BOB),
    ]);
    assert_retained(message, UnitWeightCost::get(), || {
      assert_eq!(held(&Location::parent(), Location::parent()), 0);
    });
    let class = register_relay_asset();
    assert_processed_once(false, || {
      assert_eq!(Assets::balance(class, &BOB), 0);
      assert_eq!(Assets::total_issuance(class), 100);
      assert_parent_backing(class, 100);
    });
  });
}

#[test]
fn parent_queue_keeps_a_skipped_reserve_after_a_refused_claim() {
  for prior in [0, 100] {
    new_test_ext().execute_with(|| {
      let class = register_relay_asset();
      trap(100, 1);
      let mut steps = vec![unpaid()];
      if prior > 0 {
        steps.extend([ReserveAssetDeposited(assets(prior)), deposit(BOB)]);
      }
      steps.push(claim(101));
      let minimum = UnitWeightCost::get().saturating_mul(steps.len() as u64);
      steps.extend([ReserveAssetDeposited(assets(100)), deposit(BOB)]);
      assert_retained(Xcm(steps), minimum, || {
        assert_parent_backing(class, 100);
        assert_eq!(Assets::total_issuance(class), 100);
        assert_eq!(Assets::balance(class, &BOB), 0);
      });
      // Independent execution supplies the missing unit. This proves retry,
      // not progress through a blocked Parent queue.
      trap(1, 2);
      assert_parent_backing(class, 101);
      assert_delivered_once(class, prior + 201, prior + 201);
    });
  }
}

#[test]
fn parent_queue_keeps_a_skipped_reserve_even_after_a_successful_handler() {
  for appendix in [false, true] {
    new_test_ext().execute_with(|| {
      let class = register_relay_asset();
      let reserve = || ReserveAssetDeposited(assets(100));
      let fragment = if appendix {
        // This distinct reserve must not stand in for the skipped one.
        SetAppendix(Xcm(vec![reserve(), deposit(BOB)]))
      } else {
        SetErrorHandler(Xcm(vec![ClearError]))
      };
      let message = Xcm(vec![
        unpaid(),
        fragment,
        claim(100),
        reserve(),
        deposit(BOB),
      ]);
      assert_retained(message, UnitWeightCost::get(), || {
        assert_parent_backing(class, 0);
        assert_eq!(Assets::total_issuance(class), 0);
        assert_eq!(Assets::balance(class, &BOB), 0);
      });
      trap(100, 1);
      let expected = if appendix { 300 } else { 200 };
      assert_delivered_once(class, expected, expected);
    });
  }
}

#[test]
fn parent_queue_counts_a_reserve_only_when_the_whole_instruction_commits() {
  use frame_support::storage::{TransactionOutcome, with_transaction};
  use polkadot_sdk::sp_runtime::traits::Convert;
  use sp_io::storage;

  for in_appendix in [false, true] {
    new_test_ext().execute_with(|| {
      let class = register_relay_asset();
      let other = Location::new(1, [Parachain(2000)]);
      let mixed = vec![
        Asset::from((Location::parent(), 100u128)),
        Asset::from((other.clone(), 7u128)),
      ];
      let group = ReserveAssetDeposited(mixed.into());
      let delivery = DepositAsset {
        assets: AllCounted(2).into(),
        beneficiary: local(BOB),
      };
      let message = if in_appendix {
        Xcm(vec![unpaid(), SetAppendix(Xcm(vec![group, delivery]))])
      } else {
        Xcm(vec![unpaid(), group, delivery])
      };
      // The unbound second leg rolls back a successful first mint.
      assert_retained(message, UnitWeightCost::get(), || {
        assert_parent_backing(class, 0);
        assert_eq!(Assets::total_issuance(class), 0);
        assert_eq!(Assets::balance(class, &BOB), 0);
      });
      // The retained location has no assigned class. Compare two first bindings,
      // not a migration or a second submission of the same message.
      let automatic = LocationToAssetId::convert(other.clone());
      let explicit = primitives::assets::TYPE_FOREIGN | 125;
      assert_ne!(automatic, explicit);
      let page = || {
        pallet_message_queue::Pages::<Runtime>::get(AggregateMessageOrigin::Parent, 0)
          .unwrap()
          .encode()
      };
      let pending = page();
      let root = || storage::root(crate::VERSION.state_version());
      let original = root();
      let unused = |id| {
        assert_eq!(AssetRegistry::asset_to_location(id), None);
        assert!(!pallet_assets::Asset::<Runtime>::contains_key(id));
        assert!(!pallet_assets::Account::<Runtime>::contains_key(id, &BOB));
      };
      assert_eq!(AssetRegistry::location_to_asset(other.clone()), None);
      unused(automatic);
      unused(explicit);
      for (second, alternative) in [(automatic, explicit), (explicit, automatic)] {
        let fork: Result<(), DispatchError> = with_transaction(|| {
          let metadata = primitives::assets::CurrencyMetadata {
            name: b"Second".to_vec(),
            symbol: b"TWO".to_vec(),
            decimals: 12,
          };
          if second == automatic {
            assert_ok!(AssetRegistry::register_foreign_asset(
              RuntimeOrigin::root(),
              other.clone(),
              metadata,
              1,
              true
            ));
          } else {
            assert_ok!(AssetRegistry::register_foreign_asset_with_id(
              RuntimeOrigin::root(),
              other.clone(),
              second,
              metadata,
              1,
              true
            ));
          }
          assert_eq!(page(), pending);
          let check = |first_amount, second_amount| {
            for (id, location, amount) in [
              (class, Location::parent(), first_amount),
              (second, other.clone(), second_amount),
            ] {
              assert_eq!(AssetRegistry::location_to_asset(location.clone()), Some(id));
              assert_eq!(AssetRegistry::asset_to_location(id), Some(location.clone()));
              assert_eq!(Assets::balance(id, &BOB), amount);
              assert_eq!(Assets::total_issuance(id), amount);
              assert_eq!(held(&Location::parent(), location), 0);
            }
            assert_parent_backing(class, 0);
            unused(alternative);
          };
          check(0, 0);
          assert_processed_once(true, || check(100, 7));
          TransactionOutcome::Rollback(Ok(()))
        });
        fork.unwrap();
        assert_eq!(root(), original);
        assert_eq!(page(), pending);
      }
      if !in_appendix {
        check_linked_supply(class, other, explicit, page);
      }
    });
  }
}

// Linking preserves a pre-existing issuer. A valid mapping and enough room at
// link time do not reserve that room for an already pending second leg.
fn check_linked_supply(first: u32, other: Location, second: u32, page: impl Fn() -> Vec<u8>) {
  use crate::tests::common::{create_test_asset, mint_tokens};
  use frame_support::storage::{TransactionOutcome, with_transaction};
  use sp_io::storage;

  let pending = page();
  let funding = Balance::MAX - 7;
  assert_ok!(create_test_asset(second, &ALICE));
  assert_ok!(mint_tokens(second, &ALICE, &ALICE, funding));
  let details = || {
    pallet_assets::Asset::<Runtime>::get(second)
      .unwrap()
      .encode()
  };
  let funded = details();
  assert_ok!(AssetRegistry::link_existing_asset(
    RuntimeOrigin::root(),
    other.clone(),
    second
  ));
  assert_eq!(details(), funded);
  let check = |prior: Balance, delivered: bool| {
    let (a, b) = if delivered { (100, 7) } else { (0, 0) };
    assert_eq!(
      AssetRegistry::location_to_asset(other.clone()),
      Some(second)
    );
    assert_eq!(
      AssetRegistry::asset_to_location(second),
      Some(other.clone())
    );
    assert_eq!(Assets::balance(second, &ALICE), prior);
    assert_eq!(Assets::balance(second, &BOB), b);
    assert_eq!(Assets::total_issuance(second), prior + b);
    assert_eq!(Assets::balance(first, &BOB), a);
    assert_eq!(Assets::total_issuance(first), a);
    assert_parent_backing(first, 0);
    assert_eq!(held(&Location::parent(), other.clone()), 0);
  };
  let root = || storage::root(crate::VERSION.state_version());
  let linked = root();
  assert_eq!(page(), pending);
  check(funding, false);
  let baseline: Result<(), DispatchError> = with_transaction(|| {
    assert_processed_once(true, || check(funding, true));
    TransactionOutcome::Rollback(Ok(()))
  });
  baseline.unwrap();
  assert_eq!(root(), linked);

  assert_ok!(mint_tokens(second, &ALICE, &ALICE, 1));
  System::reset_events();
  let short = root();
  for _ in 0..2 {
    assert!(service_queue().all_gte(UnitWeightCost::get()));
    assert_eq!(page(), pending);
    assert!(System::events().is_empty());
    check(funding + 1, false);
    assert_eq!(root(), short);
  }

  assert_ok!(Assets::burn(
    RuntimeOrigin::signed(ALICE),
    second,
    ALICE.into(),
    1
  ));
  assert_eq!(page(), pending);
  check(funding, false);
  assert_processed_once(true, || check(funding, true));
}

#[test]
fn parent_queue_does_not_count_an_unrelated_group_as_a_parent_mint() {
  new_test_ext().execute_with(|| {
    let class = register_relay_asset();
    let locations = [
      Location::new(1, [Parachain(1000)]),
      Location::new(1, [Parachain(2000)]),
    ];
    let other = locations.clone().map(|loc| register_reserve(loc, 1));
    let group = locations.map(|loc| Asset::from((loc, 7u128)));
    let message = Xcm(vec![
      unpaid(),
      ReserveAssetDeposited(group.to_vec().into()),
      DepositAsset {
        assets: AllCounted(2).into(),
        beneficiary: local(BOB),
      },
      ReserveAssetDeposited(assets(100)),
      deposit(BOB),
    ]);
    process_parent(message, 1, true);
    for id in other {
      assert_eq!(Assets::balance(id, &BOB), 7);
      assert_eq!(Assets::total_issuance(id), 7);
    }
    assert_eq!(Assets::balance(class, &BOB), 100);
    assert_eq!(Assets::total_issuance(class), 100);
    assert_parent_backing(class, 0);
  });
}

#[test]
fn parent_queue_retains_a_reserve_skipped_by_the_barrier_or_an_expectation() {
  for mut steps in [vec![], vec![unpaid(), ExpectOrigin(None)]] {
    new_test_ext().execute_with(|| {
      let class = register_relay_asset();
      steps.extend([ReserveAssetDeposited(assets(100)), deposit(BOB)]);
      assert_retained(Xcm(steps), UnitWeightCost::get(), || {
        assert_parent_backing(class, 0);
        assert_eq!(Assets::total_issuance(class), 0);
        assert_eq!(Assets::balance(class, &BOB), 0);
      });
    });
  }
}

#[test]
fn parent_queue_accounts_for_claim_and_reserve_in_actual_execution_order() {
  #[derive(Debug, Clone, Copy)]
  enum Order {
    ReserveFirst,
    ClaimFirst,
    ReserveOnError,
    ClaimInAppendix,
  }
  use Order::*;
  for order in [ReserveFirst, ClaimFirst, ReserveOnError, ClaimInAppendix] {
    for deliver in [true, false] {
      new_test_ext().execute_with(|| {
        let class = register_relay_asset();
        trap(100, 1);
        assert_parent_backing(class, 100);
        let fresh = ReserveAssetDeposited(assets(100));
        let existing = claim(100);
        let delivery = if deliver {
          deposit(BOB)
        } else {
          refused_deposit()
        };
        let steps = match order {
          ReserveFirst => vec![unpaid(), fresh, existing, delivery],
          ClaimFirst => vec![unpaid(), existing, fresh, delivery],
          ReserveOnError => vec![
            unpaid(),
            SetErrorHandler(Xcm(vec![fresh])),
            existing,
            delivery,
          ],
          ClaimInAppendix => vec![unpaid(), SetAppendix(Xcm(vec![existing])), fresh, delivery],
        };
        System::reset_events();
        process_parent(Xcm(steps), 2, deliver);
        let issued = !deliver || !matches!(order, ReserveOnError);
        let total = if issued { 200 } else { 100 };
        let paid = match (deliver, order) {
          (false, _) => 0,
          (true, ReserveFirst | ClaimFirst) => 200,
          (true, _) => 100,
        };
        assert_eq!(Assets::balance(class, &BOB), paid, "{order:?} {deliver}");
        assert_eq!(Assets::total_issuance(class), total, "{order:?} {deliver}");
        assert_parent_backing(class, total - paid);
        let count = |issued| {
          System::events()
            .iter()
            .filter(|r| match &r.event {
              RuntimeEvent::Assets(AssetEvent::IssuedCredit { .. }) => issued,
              RuntimeEvent::PolkadotXcm(pallet_xcm::Event::AssetsClaimed { .. }) => !issued,
              _ => false,
            })
            .count()
        };
        assert_eq!(count(true), usize::from(issued));
        assert_eq!(count(false), 1);
      });
    }
  }
}

#[test]
fn parent_queue_credits_survive_errors_outside_the_parent_reserve_prefix() {
  // The appendix reports index zero in its own fragment. After ClearOrigin,
  // another apparent Parent reserve no longer has the trusted origin.
  for appendix in [true, false] {
    new_test_ext().execute_with(|| {
      let class = register_relay_asset();
      let reserve = || ReserveAssetDeposited(assets(100));
      let message = if appendix {
        Xcm(vec![
          unpaid(),
          SetAppendix(Xcm(vec![Trap(0)])),
          reserve(),
          deposit(BOB),
        ])
      } else {
        Xcm(vec![
          unpaid(),
          reserve(),
          deposit(BOB),
          ClearOrigin,
          reserve(),
        ])
      };
      process_parent(message, 1, false);
      assert_eq!(Assets::balance(class, &BOB), 100);
      assert_eq!(Assets::total_issuance(class), 100);
      assert_parent_backing(class, 0);
    });
  }
}

#[test]
fn parent_queue_never_retires_an_unbacked_trap() {
  new_test_ext().execute_with(|| {
    let class = register_relay_asset_with_minimum(100);
    let account = crate::configs::fixture_trap_account();
    let message = Xcm(vec![unpaid(), ReserveAssetDeposited(assets(99)), Trap(0)]);
    let minimum = UnitWeightCost::get().saturating_mul(3) + trap_weight(1);
    assert_retained(message, minimum, || {
      assert_parent_backing(class, 0);
      assert_eq!(Assets::total_issuance(class), 0);
    });
    // A real account deposit makes the exact same item serviceable.
    use frame_support::traits::AccountTouch;
    assert_ok!(<Assets as AccountTouch<_, _>>::touch(
      class, &account, &ALICE
    ));
    assert_processed_once(false, || {
      assert_parent_backing(class, 99);
      assert_eq!(Assets::total_issuance(class), 99);
    });
    assert_eq!(Assets::mint_into(class, &BOB, 100), Ok(100));
    process_parent(Xcm(vec![unpaid(), claim(99), deposit(BOB)]), 2, true);
    process_parent(Xcm(vec![unpaid(), claim(99), deposit(BOB)]), 3, false);
    assert_eq!(Assets::balance(class, &BOB), 199);
    assert_parent_backing(class, 0);
    assert_eq!(Assets::total_issuance(class), 199);
  });
}

#[test]
fn parent_queue_reserves_terminal_traps_before_mutation_on_both_axes() {
  new_test_ext().execute_with(|| {
    let class = register_relay_asset();
    let wire = VersionedXcm::<RuntimeCall>::from(Xcm(vec![
      unpaid(),
      ReserveAssetDeposited(assets(100)),
      Trap(0),
    ]))
    .encode();
    let initial = UnitWeightCost::get().saturating_mul(3);
    let execute = |limit| execute(&wire, limit);
    let before = sp_io::storage::root(crate::VERSION.state_version());
    let (Err(ProcessMessageError::Overweight(required)), charged) = execute(initial) else {
      panic!("a budget covering only the instructions must refuse before execution");
    };
    assert_eq!(charged, Weight::zero());
    assert!(required.all_gte(initial + trap_weight(1)));
    for short in [Weight::from_parts(1, 0), Weight::from_parts(0, 1)] {
      assert_eq!(
        execute(required - short),
        (
          Err(ProcessMessageError::Overweight(required)),
          Weight::zero()
        )
      );
      assert_eq!(sp_io::storage::root(crate::VERSION.state_version()), before);
      assert_eq!(Assets::total_issuance(class), 0);
      assert_parent_backing(class, 0);
    }
    assert_eq!(execute(required), (Ok(false), initial + trap_weight(1)));
    assert_parent_backing(class, 100);
    assert_eq!(Assets::total_issuance(class), 100);
  });
}

#[test]
fn parent_queue_retries_the_whole_item_after_late_reserve_saturation() {
  use frame_support::traits::tokens::{Fortitude, Precision, Preservation};
  new_test_ext().execute_with(|| {
    let class = register_relay_asset();
    let funding = Balance::MAX - 199;
    assert_eq!(Assets::mint_into(class, &ALICE, funding), Ok(funding));
    let message = Xcm(vec![
      unpaid(),
      ReserveAssetDeposited(assets(100)),
      deposit(BOB),
      ReserveAssetDeposited(assets(100)),
      deposit(BOB),
    ]);
    assert_retained(message, UnitWeightCost::get().saturating_mul(5), || {
      assert_eq!(Assets::balance(class, &BOB), 0);
      assert_eq!(Assets::total_issuance(class), funding);
      assert_parent_backing(class, 0);
    });
    assert_eq!(
      Assets::burn_from(
        class,
        &ALICE,
        1,
        Preservation::Preserve,
        Precision::Exact,
        Fortitude::Polite
      ),
      Ok(1)
    );
    assert_delivered_once(class, 200, Balance::MAX);
  });
}

#[test]
fn parent_queue_reserves_both_holding_legs_and_the_fee_register() {
  use frame_support::traits::AccountTouch;
  use polkadot_sdk::sp_weights::WeightToFee;
  new_test_ext().execute_with(|| {
    let parent = Location::parent();
    let sovereign = LocationToAccountId::convert_location(&parent).unwrap();
    let payment = crate::UNIT;
    assert_ok!(Balances::transfer_keep_alive(
      RuntimeOrigin::signed(ALICE),
      sovereign.clone().into(),
      2 * payment
    ));
    let first = register_relay_asset();
    let other = Location::new(1, [Parachain(7001)]);
    let second = register_reserve(other.clone(), 101);
    let fee: Asset = (Location::here(), payment).into();
    let assets: xcm::latest::Assets = vec![
      Asset::from((parent.clone(), 100u128)),
      Asset::from((other.clone(), 100u128)),
    ]
    .into();
    let wire = VersionedXcm::<RuntimeCall>::from(Xcm(vec![
      unpaid(),
      WithdrawAsset(fee.clone().into()),
      PayFees { asset: fee },
      ReserveAssetDeposited(assets),
      Trap(0),
    ]))
    .encode();
    let instructions = UnitWeightCost::get().saturating_mul(5);
    let needed = instructions + queue::trap_bound(3);
    let remainder = payment - crate::WeightToFee::weight_to_fee(&instructions);
    assert!(remainder > 0);
    let root = sp_io::storage::root(crate::VERSION.state_version());
    for short in [Weight::from_parts(1, 0), Weight::from_parts(0, 1)] {
      assert_eq!(
        execute(&wire, needed - short),
        (Err(ProcessMessageError::Overweight(needed)), Weight::zero())
      );
      assert_eq!(sp_io::storage::root(crate::VERSION.state_version()), root);
    }
    // A subminimum second deposit cannot commit the earlier leg or collect a fee.
    let (result, spent) = execute(&wire, needed);
    assert_eq!(result, Err(ProcessMessageError::Yield));
    assert!(spent.all_lte(needed));
    assert!(spent.all_gte(instructions + trap_weight(2) + trap_weight(1)));
    assert_eq!(sp_io::storage::root(crate::VERSION.state_version()), root);
    let account = crate::configs::fixture_trap_account();
    assert_ok!(<Assets as AccountTouch<_, _>>::touch(
      second, &account, &ALICE
    ));
    assert_eq!(
      execute(&wire, needed),
      (Ok(false), instructions + trap_weight(2) + trap_weight(1))
    );
    assert_eq!(Balances::free_balance(&sovereign), payment);
    assert_native_backing(remainder);
    assert_parent_backing(first, 100);
    assert_eq!(held(&parent, other), 100);
    assert_eq!(Assets::balance(second, &account), 100);
    assert_eq!(
      (
        Assets::total_issuance(first),
        Assets::total_issuance(second)
      ),
      (100, 100)
    );
  });
}

#[test]
fn foreign_union_pair_and_rescind_do_not_release_durable_room() {
  use frame_support::traits::{SameOrOther, fungibles::Balanced};
  use primitives::AssetKind;
  type MarketAssets = <Runtime as polkadot_sdk::pallet_asset_conversion::Config>::Assets;

  // Raw capabilities of the runtime binding, not calls made by an XYK swap.
  new_test_ext().execute_with(|| {
    let id = register_relay_asset();
    let asset = AssetKind::Foreign(id);
    let native = Balances::total_issuance();
    let opening = Balance::MAX - 1;
    assert_eq!(Assets::mint_into(id, &ALICE, opening), Ok(opening));
    System::reset_events();
    let (debt, credit) = MarketAssets::pair(asset, 1).unwrap();
    assert_eq!((debt.asset(), debt.peek()), (asset, 1));
    assert_eq!((credit.asset(), credit.peek()), (asset, 1));
    assert_eq!(Assets::total_issuance(id), opening);
    assert!(matches!(credit.offset(debt), Ok(SameOrOther::None)));
    assert_eq!(System::events().len(), 2);
    assert_eq!(Assets::total_issuance(id), opening);
    assert_eq!(Assets::mint_into(id, &ALICE, 1), Ok(1));
    assert!(MarketAssets::pair(asset, 1).is_err());
    assert_eq!(Assets::total_issuance(id), Balance::MAX);

    System::reset_events();
    let debt = MarketAssets::rescind(asset, 1);
    assert_eq!((debt.asset(), debt.peek()), (asset, 1));
    assert_eq!(Assets::total_issuance(id), opening);
    assert_eq!(Assets::balance(id, &ALICE), Balance::MAX);
    drop(debt);
    assert_eq!(Assets::total_issuance(id), Balance::MAX);
    assert_eq!(Balances::total_issuance(), native);
    let events = System::events();
    assert_eq!(events.len(), 2);
    assert_eq!(
      events[0].event,
      RuntimeEvent::Assets(AssetEvent::IssuedDebt {
        asset_id: id,
        amount: 1
      })
    );
    assert_eq!(
      events[1].event,
      RuntimeEvent::Assets(AssetEvent::BurnedDebt {
        asset_id: id,
        amount: 1
      })
    );
  });
}

#[test]
fn parent_xyk_offsets_debt_while_a_bare_deposit_consumes_room_on_drop() {
  use crate::{
    DeosRouter,
    tests::common::{LIQUIDITY_AMOUNT, add_liquidity, ensure_asset_conversion_pool},
  };
  use frame_support::traits::{fungibles::Balanced, tokens::Precision};
  use primitives::AssetKind;

  new_test_ext().execute_with(|| {
    let id = register_relay_asset();
    let from = AssetKind::Native;
    let to = AssetKind::Foreign(id);
    let opening = Balance::MAX - 1;
    assert_eq!(Assets::mint_into(id, &ALICE, opening), Ok(opening));
    ensure_asset_conversion_pool(from, to);
    assert_ok!(add_liquidity(
      RuntimeOrigin::signed(ALICE),
      from,
      to,
      LIQUIDITY_AMOUNT,
      LIQUIDITY_AMOUNT,
      0,
      0,
      &ALICE,
    ));
    let swap = || {
      let quote = DeosRouter::quote_exact_out(ALICE, from, to, 1).unwrap();
      DeosRouter::swap_exact_output(
        RuntimeOrigin::signed(ALICE),
        from,
        to,
        1,
        quote.amount_in,
        BOB,
        1000,
      )
    };
    System::reset_events();
    // Reuse the same pool and oracle state: even a one-unit swap updates the price guard.
    let before = sp_io::storage::root(crate::VERSION.state_version());
    frame_support::storage::with_transaction(|| {
      assert_ok!(swap());
      assert_eq!(Assets::total_issuance(id), opening);
      assert_eq!(Assets::balance(id, &BOB), 1);
      let ledger = System::events()
        .into_iter()
        .filter_map(|record| match record.event {
          RuntimeEvent::Assets(event) => Some(event),
          _ => None,
        })
        .collect::<Vec<_>>();
      assert!(matches!(
        ledger.as_slice(),
        [AssetEvent::Withdrawn { asset_id, amount: 1, .. }, AssetEvent::Deposited { asset_id: dest, who, amount: 1 }]
          if *asset_id == id && *dest == id && who == &BOB
      ));
      frame_support::storage::TransactionOutcome::Rollback(Ok::<_, DispatchError>(()))
    })
    .unwrap();
    assert_eq!(sp_io::storage::root(crate::VERSION.state_version()), before);

    // Raw trait control, not a second Router operation or a signed issue route.
    let funding = Assets::balance(id, &ALICE);
    let debt = Assets::deposit(id, &ALICE, 1, Precision::Exact).unwrap();
    assert_eq!(Assets::balance(id, &ALICE), funding + 1);
    assert_eq!(Assets::balance(id, &BOB), 0);
    assert_eq!(Assets::total_issuance(id), opening);
    drop(debt);
    assert_eq!(Assets::total_issuance(id), Balance::MAX);
    System::assert_last_event(RuntimeEvent::Assets(AssetEvent::BurnedDebt {
      asset_id: id,
      amount: 1,
    }));
    assert_noop!(swap(), pallet_deos_router::Error::<Runtime>::InsufficientLiquidity);
  });
}

#[test]
fn last_issue_unit_is_spent_before_resolution_and_released_only_on_drop() {
  use frame_support::traits::fungibles::Balanced;

  for resolve in [false, true] {
    new_test_ext().execute_with(|| {
      let id = register_relay_asset();
      let opening = Balance::MAX - 1;
      assert_eq!(Assets::mint_into(id, &ALICE, opening), Ok(opening));
      System::reset_events();

      // Probe the raw ledger beneath the XCM exact-credit check.
      let credit = Assets::issue(id, 2);
      assert_eq!(credit.peek(), 1);
      assert_eq!(Assets::total_issuance(id), Balance::MAX);
      assert_eq!(Assets::balance(id, &BOB), 0);
      let full = sp_io::storage::root(crate::VERSION.state_version());
      assert_eq!(
        Assets::mint_into(id, &BOB, 1),
        Err(sp_runtime::ArithmeticError::Overflow.into())
      );
      // Generic resolution checks fresh deposit room even for an extant credit.
      let credit = Assets::resolve(&BOB, credit).unwrap_err();
      assert_eq!(credit.peek(), 1);
      assert_eq!(sp_io::storage::root(crate::VERSION.state_version()), full);
      if resolve {
        assert!(Assets::resolve_credit_with(&BOB, credit, || Ok(())).is_ok());
      } else {
        drop(credit);
        assert_eq!(Assets::total_issuance(id), opening);
        assert_eq!(Assets::mint_into(id, &BOB, 1), Ok(1));
      }
      assert_eq!(Assets::balance(id, &ALICE), opening);
      assert_eq!(Assets::balance(id, &BOB), 1);
      assert_eq!(Assets::total_issuance(id), Balance::MAX);
    });
  }
}

#[test]
fn parent_foreign_supply_separates_issue_deposit_and_claim_headroom() {
  // A pre-existing trap precedes the large mint. Otherwise the mint precedes ingress.
  for (room, preexisting) in [200u128, 199, 101, 100, 99, 1, 0]
    .into_iter()
    .map(|room| (room, false))
    .chain([100, 99, 1, 0].map(|room| (room, true)))
  {
    new_test_ext().execute_with(|| {
      let id = register_relay_asset();
      let recipient = AccountId::new([77; 32]);
      let native = Balances::total_issuance();
      if preexisting {
        trap(100, 1);
        assert_parent_backing(id, 100);
      }
      let funding = Balance::MAX - room - Assets::total_issuance(id);
      assert_eq!(Assets::mint_into(id, &ALICE, funding), Ok(funding));
      System::reset_events();
      let fits = preexisting || room >= 100;
      if !fits {
        let context = XcmContext {
          origin: Some(Location::parent()),
          message_id: [1; 32],
          topic: None,
        };
        let before = sp_io::storage::root(crate::VERSION.state_version());
        assert_eq!(
          ActorAwareAssetTransactor::mint_asset(&assets(100).inner()[0], &context).unwrap_err(),
          XcmError::Overflow
        );
        assert_eq!(sp_io::storage::root(crate::VERSION.state_version()), before);
      }
      let ingress = if preexisting {
        claim(100)
      } else {
        ReserveAssetDeposited(assets(100))
      };
      let message = Xcm(vec![unpaid(), ingress, deposit(recipient.clone())]);
      if fits {
        process_parent(message, 2, true);
      } else {
        let wire = VersionedXcm::<RuntimeCall>::from(message).encode();
        let initial = sp_io::storage::root(crate::VERSION.state_version());
        let (result, spent) = execute(&wire, crate::configs::MessageQueueServiceWeight::get());
        assert_eq!(result, Err(ProcessMessageError::Yield), "room {room}");
        assert!(spent.all_gte(UnitWeightCost::get().saturating_mul(2)));
        assert_eq!(
          sp_io::storage::root(crate::VERSION.state_version()),
          initial
        );
      }
      let delivered = if fits { 100 } else { 0 };
      assert_eq!(Assets::balance(id, &recipient), delivered);
      assert_eq!(Assets::balance(id, &ALICE), funding);
      assert_parent_backing(id, 0);
      assert_eq!(Assets::total_issuance(id), funding + delivered);
      assert_eq!(Balances::total_issuance(), native);
      let ledger = System::events()
        .into_iter()
        .filter_map(|record| match record.event {
          RuntimeEvent::Assets(event) => Some(event),
          _ => None,
        })
        .collect::<Vec<_>>();
      if !fits {
        assert!(ledger.is_empty());
      } else {
        let source = if preexisting {
          AssetEvent::Withdrawn {
            asset_id: id,
            who: crate::configs::fixture_trap_account(),
            amount: 100,
          }
        } else {
          AssetEvent::IssuedCredit {
            asset_id: id,
            amount: 100,
          }
        };
        assert_eq!(
          ledger,
          vec![
            source,
            AssetEvent::Deposited {
              asset_id: id,
              who: recipient,
              amount: 100
            },
          ]
        );
      }
    });
  }
}

#[test]
fn parent_full_claim_requires_backed_subminimum_remainder() {
  use frame_support::{
    storage::{TransactionOutcome, with_transaction},
    traits::AccountTouch,
  };
  use pallet_xcm::Event as XcmEvent;
  use sp_io::storage;

  let wire = VersionedXcm::from(Xcm::<RuntimeCall>(vec![
    unpaid(),
    claim(100),
    DepositAsset {
      assets: Definite(assets(1)),
      beneficiary: local(BOB),
    },
  ]))
  .encode();
  for touched in [false, true] {
    new_test_ext().execute_with(|| {
      let class = register_relay_asset_with_minimum(100);
      let account = crate::configs::fixture_trap_account();
      let parent = AggregateMessageOrigin::Parent;
      assert_eq!(Assets::mint_into(class, &BOB, 100), Ok(100));
      if touched {
        assert_ok!(<Assets as AccountTouch<_, _>>::touch(
          class, &account, &ALICE
        ));
      }
      trap(100, 1);
      System::reset_events();
      let enqueue = |body: &[u8]| {
        MessageQueue::enqueue_message(body.try_into().unwrap(), parent.clone());
      };
      enqueue(&wire);
      let root = || storage::root(crate::VERSION.state_version());
      let original = root();
      let check = |delivered: Balance| {
        assert_parent_backing(class, 100 - delivered);
        assert_eq!(Assets::balance(class, &BOB), 100 + delivered);
        assert_eq!(Assets::total_issuance(class), 200);
      };
      check(0);
      // Inspect a real deposit before the caller rolls back a failed terminal credit.
      let attempt: Result<(), DispatchError> = with_transaction(|| {
        let (result, _) = execute(&wire, crate::configs::MessageQueueServiceWeight::get());
        assert_eq!(
          result,
          if touched {
            Ok(true)
          } else {
            Err(ProcessMessageError::Yield)
          }
        );
        assert_eq!(Assets::balance(class, &BOB), 101);
        assert_eq!(held(&Location::parent(), Location::parent()), 99);
        assert_eq!(
          Assets::balance(class, &account),
          if touched { 99 } else { 0 }
        );
        assert_eq!(
          pallet_assets::Account::<Runtime>::contains_key(class, &account),
          touched
        );
        // The SDK can record the right even when dropping its unplaced credit.
        assert_eq!(
          Assets::total_issuance(class),
          if touched { 200 } else { 101 }
        );
        let failures = xcm_events()
          .into_iter()
          .filter_map(|event| match event {
            XcmEvent::AssetsTrapFailed { origin, asset, .. } => Some((origin, asset)),
            _ => None,
          })
          .collect::<Vec<_>>();
        if touched {
          assert!(failures.is_empty());
        } else {
          assert_eq!(
            failures,
            [(
              Location::parent(),
              Asset::from((Location::parent(), 99u128))
            )]
          );
        }
        TransactionOutcome::Rollback(Ok(()))
      });
      attempt.unwrap();
      assert_eq!(root(), original);

      let serve = || {
        let spent = service_queue();
        assert!(spent.ref_time() > 0 && spent.proof_size() > 0);
        if touched {
          parent_processor_weight(true);
          check(1);
          assert_residual_trap();
        } else {
          check(0);
          assert!(System::events().is_empty());
          assert_eq!(MessageQueue::footprint(parent.clone()).storage.count, 1);
        }
      };
      let rollback: Result<(), DispatchError> = with_transaction(|| {
        serve();
        TransactionOutcome::Rollback(Ok(()))
      });
      rollback.unwrap();
      assert_eq!(root(), original);
      check(0);
      serve();
      if !touched {
        assert_eq!(root(), original);
        check_ordinary_residual_recovery(class, &wire);
        return;
      }
      let recovery =
        VersionedXcm::from(Xcm::<RuntimeCall>(vec![unpaid(), claim(99), deposit(BOB)])).encode();
      enqueue(&recovery);
      assert_delivered_once(class, 200, 200);
      enqueue(&recovery);
      assert_processed_once(false, || {
        check(100);
        assert!(matches!(
          xcm_events().as_slice(),
          [XcmEvent::ProcessXcmError {
            error: XcmError::UnknownClaim,
            ..
          }]
        ));
      });
    });
  }
}

fn assert_residual_trap() {
  use pallet_xcm::Event as XcmEvent;
  let events = xcm_events();
  let [
    XcmEvent::AssetsClaimed { assets: taken, .. },
    XcmEvent::AssetsTrapped {
      assets: returned, ..
    },
  ] = events.as_slice()
  else {
    panic!("expected full claim followed by residual trap");
  };
  assert_eq!(*taken, xcm::VersionedAssets::from(assets(100)));
  assert_eq!(*returned, xcm::VersionedAssets::from(assets(99)));
}

fn trap_for_alice(amount: Balance, nonce: u8) {
  process_parent(
    Xcm(vec![
      unpaid(),
      ReserveAssetDeposited(assets(amount)),
      SetHints {
        hints: vec![xcm::latest::Hint::AssetClaimer {
          location: local(ALICE),
        }]
        .try_into()
        .unwrap(),
      },
      Trap(0),
    ]),
    nonce,
    false,
  );
}

// Start at the exact queued state after late terminal refusal. Direct processor
// setup is independent of Parent FIFO service, not a bypass for later messages.
fn check_ordinary_residual_recovery(class: u32, wire: &[u8]) {
  use frame_support::{
    storage::{TransactionOutcome, with_transaction},
    traits::AccountTouch,
  };
  use pallet_xcm::Event as XcmEvent;
  use sp_io::storage;

  let account = crate::configs::fixture_trap_account();
  let parent = AggregateMessageOrigin::Parent;
  let page = || {
    pallet_message_queue::Pages::<Runtime>::get(parent.clone(), 0)
      .unwrap()
      .encode()
  };
  let original_page = page();
  let root = || storage::root(crate::VERSION.state_version());
  let original = root();
  assert_eq!(
    <Assets as AccountTouch<_, _>>::touch(class, &account, &ALICE),
    Err(pallet_assets::Error::<Runtime>::AlreadyExists.into())
  );
  assert_eq!(root(), original);

  let check = |parent_right, alice_right, bob, alice, supply| {
    assert_eq!(held(&Location::parent(), Location::parent()), parent_right);
    assert_eq!(held(&local(ALICE), Location::parent()), alice_right);
    assert_eq!(Assets::balance(class, &account), parent_right + alice_right);
    assert_eq!(Assets::balance(class, &BOB), bob);
    assert_eq!(Assets::balance(class, &ALICE), alice);
    assert_eq!(Assets::total_issuance(class), supply);
    assert_eq!(supply, parent_right + alice_right + bob + alice);
  };
  let retry = |extra| {
    trap_for_alice(extra, 2);
    check(100, extra, 100, 0, 200 + extra);
    assert_eq!(page(), original_page);
    System::reset_events();
    service_queue();
    parent_processor_weight(extra == 100);
    assert!(!pallet_message_queue::Pages::<Runtime>::contains_key(
      parent.clone(),
      0
    ));
    let expected = sp_io::hashing::blake2_256(wire);
    assert!(System::events().iter().any(|r| matches!(
      &r.event,
      RuntimeEvent::MessageQueue(pallet_message_queue::Event::Processed {id, ..})
        if id.0 == expected
    )));
  };
  // At 199 the requested 100 would sweep Alice's 99. The failed
  // instruction retires this claim-only item, but consumes neither right.
  let branch: Result<(), DispatchError> = with_transaction(|| {
    retry(99);
    check(100, 99, 100, 0, 299);
    assert!(matches!(
      xcm_events().as_slice(),
      [XcmEvent::ProcessXcmError {
        error: XcmError::UnknownClaim,
        ..
      }]
    ));
    TransactionOutcome::Rollback(Ok(()))
  });
  branch.unwrap();
  assert_eq!(root(), original);

  retry(100);
  check(99, 100, 101, 0, 300);
  assert_residual_trap();

  let alice_claim = |amount, beneficiary| {
    PolkadotXcm::claim_assets(
      RuntimeOrigin::signed(ALICE),
      Box::new(xcm::VersionedAssets::from(assets(amount))),
      Box::new(xcm::VersionedLocation::from(local(beneficiary))),
    )
  };
  let refuse_alice = |amount, beneficiary| {
    let before = root();
    assert_eq!(
      alice_claim(amount, beneficiary),
      Err(
        pallet_xcm::Error::<Runtime>::LocalExecutionIncompleteWithError {
          index: 0,
          error: XcmError::UnknownClaim.into(),
        }
        .into()
      )
    );
    assert_eq!(root(), before);
  };
  // Alice first now risks sweeping Parent's 99. Exact refusal leaves the
  // same root for the reverse order; no second funding or queue repair.
  refuse_alice(100, ALICE);
  check(99, 100, 101, 0, 300);
  let parent_claim = || {
    let body =
      VersionedXcm::from(Xcm::<RuntimeCall>(vec![unpaid(), claim(99), deposit(BOB)])).encode();
    MessageQueue::enqueue_message(body.as_slice().try_into().unwrap(), parent.clone());
  };
  let refuse_parent = |parent_right, alice_right, alice| {
    parent_claim();
    assert_processed_once(false, || {
      check(parent_right, alice_right, 200, alice, 300);
      assert!(matches!(
        xcm_events().as_slice(),
        [XcmEvent::ProcessXcmError {
          error: XcmError::UnknownClaim,
          ..
        }]
      ));
    });
  };

  // Same beneficiary for both signed amounts: Bob can accept even one unit.
  // Taking the maximum exact partial debit leaves two rights sharing one minimum.
  let shared = root();
  let partial: Result<(), DispatchError> = with_transaction(|| {
    refuse_alice(100, BOB);
    assert_ok!(alice_claim(99, BOB));
    check(99, 1, 200, 0, 300);
    refuse_alice(1, BOB);
    refuse_parent(99, 1, 0);
    refuse_alice(1, BOB);
    check(99, 1, 200, 0, 300);
    TransactionOutcome::Rollback(Ok(()))
  });
  partial.unwrap();
  assert_eq!(root(), shared);

  parent_claim();
  assert_processed_once(true, || check(0, 100, 200, 0, 300));
  assert_ok!(alice_claim(100, ALICE));
  check(0, 0, 200, 100, 300);
  refuse_alice(100, ALICE);
  refuse_parent(0, 0, 100);
}

#[test]
fn preset_parent_minimum_change_can_strand_existing_claims() {
  use crate::tests::{
    asset_registry_integration_tests::assert_preset_assets,
    production_block_replay::preset_genesis_storage,
  };
  use frame_support::{
    assert_noop,
    storage::{TransactionOutcome, with_transaction},
  };
  use sp_io::{TestExternalities, storage};

  for preset in crate::genesis_config_presets::preset_names() {
    TestExternalities::new(preset_genesis_storage(&[], &preset)).execute_with(|| {
      let class = assert_preset_assets(&preset);
      System::set_block_number(1);
      let owner = pallet_assets::Asset::<Runtime>::get(class).unwrap().owner;
      // Even the configured owner cannot change a sufficient class with no accounts.
      assert_noop!(
        Assets::set_min_balance(RuntimeOrigin::signed(owner.clone()), class, 100),
        pallet_assets::Error::<Runtime>::NoPermission
      );
      process_parent(
        Xcm(vec![
          unpaid(),
          ReserveAssetDeposited(assets(100)),
          deposit(BOB),
        ]),
        1,
        true,
      );
      trap(99, 2);
      trap_for_alice(1, 3);
      let check = |parent, alice, delivered: Balance| {
        assert_eq!(held(&Location::parent(), Location::parent()), parent);
        assert_eq!(held(&local(ALICE), Location::parent()), alice);
        assert_eq!(
          Assets::balance(class, &crate::configs::fixture_trap_account()),
          parent + alice
        );
        assert_eq!(Assets::balance(class, &BOB), 100 + delivered);
        assert_eq!(Assets::total_issuance(class), 200);
        assert_eq!(
          AssetRegistry::location_to_asset(Location::parent()),
          Some(class)
        );
        assert_eq!(
          AssetRegistry::asset_to_location(class),
          Some(Location::parent())
        );
      };
      check(99, 1, 0);
      let alice_claim = || {
        PolkadotXcm::claim_assets(
          RuntimeOrigin::signed(ALICE),
          Box::new(xcm::VersionedAssets::from(assets(1))),
          Box::new(xcm::VersionedLocation::from(local(BOB))),
        )
      };
      let parent_claim = |ok| process_parent(Xcm(vec![unpaid(), claim(99), deposit(BOB)]), 4, ok);
      let root = || storage::root(crate::VERSION.state_version());
      let original = root();
      let baseline: Result<(), DispatchError> = with_transaction(|| {
        assert_ok!(alice_claim());
        check(99, 0, 1);
        parent_claim(true);
        check(0, 0, 100);
        TransactionOutcome::Rollback(Ok(()))
      });
      baseline.unwrap();
      assert_eq!(root(), original);

      let set = |origin| {
        Assets::force_asset_status(
          origin,
          class,
          owner.clone().into(),
          owner.clone().into(),
          owner.clone().into(),
          owner.clone().into(),
          100,
          true,
          false,
        )
      };
      assert_noop!(
        set(RuntimeOrigin::signed(owner.clone())),
        DispatchError::BadOrigin
      );
      let mut expected = pallet_assets::Asset::<Runtime>::get(class).unwrap();
      expected.min_balance = 100;
      assert_ok!(set(RuntimeOrigin::root()));
      assert_eq!(
        pallet_assets::Asset::<Runtime>::get(class)
          .unwrap()
          .encode(),
        expected.encode()
      );
      check(99, 1, 0);
      assert_noop!(
        alice_claim(),
        pallet_xcm::Error::<Runtime>::LocalExecutionIncompleteWithError {
          index: 0,
          error: XcmError::UnknownClaim.into(),
        }
      );
      System::reset_events();
      parent_claim(false);
      assert!(matches!(
        xcm_events().as_slice(),
        [pallet_xcm::Event::ProcessXcmError {
          error: XcmError::UnknownClaim,
          ..
        }]
      ));
      check(99, 1, 0);
    });
  }
}

#[test]
fn parent_partial_claim_cannot_sweep_the_outstanding_remainder() {
  for amount in [1, 99, 101] {
    new_test_ext().execute_with(|| {
      let id = register_relay_asset_with_minimum(100);
      // An existing destination could accept even a tiny credit.
      assert_eq!(Assets::mint_into(id, &ALICE, 100), Ok(100));
      trap(100, 1);
      System::reset_events();
      process_parent(Xcm(vec![unpaid(), claim(amount), deposit(ALICE)]), 2, false);
      System::assert_has_event(RuntimeEvent::PolkadotXcm(
        pallet_xcm::Event::ProcessXcmError {
          origin: Location::parent(),
          error: XcmError::UnknownClaim,
          message_id: [2; 32],
        },
      ));
      assert!(!System::events().iter().any(|r| matches!(
        &r.event,
        RuntimeEvent::Assets(_)
          | RuntimeEvent::PolkadotXcm(
            pallet_xcm::Event::AssetsClaimed { .. } | pallet_xcm::Event::AssetsTrapped { .. }
          )
      )));
      assert_eq!(Assets::balance(id, &ALICE), 100);
      assert_parent_backing(id, 100);
      process_parent(Xcm(vec![unpaid(), claim(100), deposit(ALICE)]), 3, true);
      process_parent(Xcm(vec![unpaid(), claim(100), deposit(ALICE)]), 4, false);
      assert_eq!(Assets::balance(id, &ALICE), 200);
      assert_parent_backing(id, 0);
      assert_eq!(Assets::total_issuance(id), 200);
    });
  }
}

// This is an outer runtime storage transaction, not a host Recorder transaction.
// Only queue service runs through the proving backend; snapshots use the plain backend.
fn replay_parent_after_outer_rollback(
  ext: &mut polkadot_sdk::sp_io::TestExternalities,
  refused: bool,
  offsets: &[u32],
) -> (Weight, sp_trie::recorder::Recorder<sp_core::Blake2Hasher>) {
  use crate::tests::h1_storage_trace;
  use polkadot_sdk::sp_state_machine::Backend;
  use sp_io::storage;
  use sp_trie::recorder::Recorder;

  let image = |ext: &mut polkadot_sdk::sp_io::TestExternalities| {
    let backend = ext.as_backend();
    let top = backend
      .pairs(Default::default())
      .unwrap()
      .map(Result::unwrap)
      .collect::<std::collections::BTreeMap<_, _>>();
    (*backend.root(), top)
  };
  let before = image(ext);
  ext.execute_with(storage::start_transaction);
  let attempt = Recorder::default();
  let charged = ext.execute_with_recorder(attempt.clone(), service_queue);
  let provisional = image(ext);
  assert_ne!(provisional.0, before.0);
  let proof = attempt.to_storage_proof();
  let keys = attempt.recorded_keys();
  ext.execute_with(storage::rollback_transaction);
  assert_eq!(image(ext), before);
  assert_eq!(attempt.to_storage_proof(), proof);
  assert_eq!(attempt.recorded_keys(), keys);

  if h1_storage_trace::enabled() {
    use pallet_deos_actors::{DeadlineIndexPages, WakeupClock};
    assert_eq!(offsets.len(), 34);
    for page in [0u64, 1] {
      let key = DeadlineIndexPages::<Runtime>::hashed_key_for(WakeupClock::Block, page);
      let observed = Recorder::default();
      ext.execute_with(storage::start_transaction);
      let (weight, operations) = ext.execute_with_recorder(observed.clone(), || {
        h1_storage_trace::key_operations("parent-service", &key, service_queue)
      });
      assert_eq!(weight, charged);
      assert_eq!(image(ext), provisional);
      assert_eq!(observed.to_storage_proof(), proof);
      assert_eq!(observed.recorded_keys(), keys);
      ext.execute_with(storage::rollback_transaction);
      assert_eq!(image(ext), before);
      // The SDK retries the single failed deposit inside this same service call.
      // Compare ordered events, not just totals: the tail must restart at two keys.
      let crosses = offsets[31] == 32;
      assert_deadline_page_attempts(page, crosses, if refused { 2 } else { 1 }, &operations);
    }
  }

  // The restored page, not another enqueue, supplies the committed execution.
  let replay = Recorder::default();
  let service = ext.execute_with_recorder(replay.clone(), || {
    if !h1_storage_trace::enabled() {
      return service_queue();
    }
    let (weight, calls) = h1_storage_trace::logical_calls(service_queue);
    // One complete queue service, not the sum of the two selected-key replays.
    // Includes provisional operations from both attempts on late refusal.
    let [append, exists, get, put] = if refused {
      [8, 70, 445, 109]
    } else {
      [4, 39, 242, 70]
    };
    assert_eq!(
      calls,
      std::collections::BTreeMap::from([
        ("Append".into(), append),
        ("Exists".into(), exists),
        ("Get".into(), get),
        ("Put".into(), put),
      ])
    );
    weight
  });
  assert_eq!(service, charged);
  assert_eq!(image(ext), provisional);
  assert_eq!(replay.to_storage_proof(), proof);
  assert_eq!(replay.recorded_keys(), keys);
  if refused {
    let prefix = sp_io::hashing::twox_128(b"Actors");
    let mut original = before.1;
    let mut restored = provisional.1;
    for top in [&mut original, &mut restored] {
      top.retain(|key, _| key.starts_with(&prefix));
    }
    assert!(!original.is_empty());
    assert_eq!(restored, original);
  }
  (service, replay)
}

fn assert_deadline_page_attempts(
  page: u64,
  crosses: bool,
  attempts: usize,
  operations: &[(String, usize, bool)],
) {
  let (length, puts): (usize, &[usize]) = match (page, crosses) {
    (0, false) => (62, &[2, 10, 12, 22, 24, 34, 36, 46, 48, 57, 59]),
    (0, true) => (57, &[2, 10, 12, 22, 24, 34, 36, 46, 48, 55]),
    (1, false) => (4, &[2]),
    (1, true) => (9, &[2, 7]),
    _ => unreachable!(),
  };
  assert_eq!(operations.len(), length * attempts);
  for attempt in operations.chunks_exact(length) {
    for (index, (method, bytes, missing)) in attempt.iter().enumerate() {
      let expected = match (page, index) {
        (0, _) => 161,
        (_, 0 | 1) => 11,
        _ => 6,
      };
      assert!(!missing);
      assert_eq!(*bytes, expected);
      assert_eq!(method, if puts.contains(&index) { "Put" } else { "Get" });
    }
  }
}

#[test]
fn parent_queue_expired_policy_overclaim_commits_only_without_skipped_reserve() {
  use crate::{
    Actors,
    tests::{
      common::{policy_recipient, seeded_test_ext},
      h1_storage_trace,
    },
  };
  use pallet_deos_actors::{CloseReason, DeadlineIndexPages, WakeupClock};
  use polkadot_sdk::{
    cumulus_primitives_core::ParaId,
    pallet_message_queue::{Event as QueueEvent, Pages, ServiceHead, WeightInfo},
    polkadot_parachain_primitives::primitives::Sibling,
    sp_io::storage,
    sp_runtime::traits::AccountIdConversion,
  };
  type W = <Runtime as pallet_message_queue::Config>::WeightInfo;

  #[derive(Clone, Copy, PartialEq, Eq)]
  enum Case {
    Retire,
    YieldAlone,
    ParentFirst,
    SiblingFirst,
  }
  use Case::*;
  let mut matched = None;
  for case in [Retire, YieldAlone, ParentFirst, SiblingFirst] {
    let skipped = case != Retire;
    seeded_test_ext().execute_with(|| {
      let class = register_relay_asset();
      let end = <Runtime as pallet_deos_actors::Config>::MinWindowLength::get();
      let mut offsets = (0..34).collect::<Vec<_>>();
      offsets.swap(31, 32);
      let (actor, recipient) = policy_recipient(end);
      for offset in &offsets[1..] {
        policy_recipient(end + offset);
      }
      trap(100, 1);
      System::set_block_number(end + 1);
      System::reset_events();
      let identity = Actors::actor_identity(actor).unwrap();
      let count = Actors::active_actor_count();
      let mut steps = vec![
        unpaid(),
        ReserveAssetDeposited(assets(100)),
        deposit(recipient.clone()),
        claim(101),
      ];
      if skipped {
        steps.push(ReserveAssetDeposited(assets(100)));
      }
      let wire = VersionedXcm::<RuntimeCall>::from(Xcm(steps)).encode();
      let origin = AggregateMessageOrigin::Parent;
      let enqueue_parent =
        || MessageQueue::enqueue_message(wire.as_slice().try_into().unwrap(), origin.clone());
      let peer = ParaId::from(1000u32);
      let sibling = AggregateMessageOrigin::Sibling(peer);
      let paid = if matches!(case, ParentFirst | SiblingFirst) {
        let amount = 10_000 * crate::EXISTENTIAL_DEPOSIT;
        let sovereign: AccountId = Sibling::from(peer).into_account_truncating();
        assert_ok!(Balances::transfer_keep_alive(
          RuntimeOrigin::signed(ALICE),
          sovereign.into(),
          2 * amount
        ));
        let (topic, program) =
          crate::tests::production_block_replay::paid_sibling_transfer(amount, &BOB);
        let body = VersionedXcm::from(program).encode();
        if case == ParentFirst {
          enqueue_parent();
        }
        MessageQueue::enqueue_message(body.as_slice().try_into().unwrap(), sibling.clone());
        if case == SiblingFirst {
          enqueue_parent();
        }
        assert_eq!(MessageQueue::footprint(sibling.clone()).storage.count, 1);
        System::reset_events();
        Some((topic, Balances::free_balance(&BOB)))
      } else {
        enqueue_parent();
        None
      };
      assert_eq!(
        ServiceHead::<Runtime>::get(),
        Some(if case == SiblingFirst {
          sibling.clone()
        } else {
          origin.clone()
        })
      );
      let page = || Pages::<Runtime>::get(origin.clone(), 0).map(|p| p.encode());
      let pending = page().unwrap();
      let footprint = MessageQueue::footprint(origin.clone());
      let root = || storage::root(crate::VERSION.state_version());
      let before = root();
      let check = |closed: bool| {
        assert_parent_backing(class, 100);
        assert_eq!(
          Assets::balance(class, &recipient),
          if closed { 100 } else { 0 }
        );
        assert_eq!(
          Assets::total_issuance(class),
          if closed { 200 } else { 100 }
        );
        assert_eq!(Actors::active_actor_count(), count - u32::from(closed));
        assert_eq!(
          Actors::actor_identity(actor),
          (!closed).then_some(identity.clone())
        );
        assert_eq!(
          Actors::sovereign_index(&recipient),
          (!closed).then_some(actor)
        );
        check_parent_deadline_repair(end, &offsets, closed, |_, _, _| {});
        let events = System::events();
        let close = RuntimeEvent::Actors(pallet_deos_actors::Event::ActorClosed {
          actor_id: actor,
          reason: CloseReason::WindowExpired,
        });
        assert_eq!(
          events.iter().filter(|r| r.event == close).count(),
          usize::from(closed)
        );
        assert_eq!(
          events
            .iter()
            .filter(|r| matches!(
              r.event,
              RuntimeEvent::PolkadotXcm(pallet_xcm::Event::ProcessXcmError {
                error: XcmError::UnknownClaim,
                ..
              })
            ))
            .count(),
          usize::from(closed)
        );
      };

      // Admission covers the complete wire and potential traps, not just
      // the four instructions through UnknownClaim. A short meter never enters XCM.
      let required = if skipped {
        UnitWeightCost::get() * 5 + queue::trap_bound(3)
      } else {
        UnitWeightCost::get() * 4 + queue::trap_bound(2)
      };
      for short in [Weight::from_parts(1, 0), Weight::from_parts(0, 1)] {
        assert_eq!(
          execute(&wire, required - short),
          (
            Err(ProcessMessageError::Overweight(required)),
            Weight::zero()
          )
        );
        assert_eq!(root(), before);
      }
      // Inspect the processor result before its caller decides the item transaction.
      let spent = frame_support::storage::with_transaction(|| {
        let (result, spent) = execute(&wire, required);
        assert_eq!(spent, UnitWeightCost::get() * 4);
        assert_eq!(
          result,
          if skipped {
            Err(ProcessMessageError::Yield)
          } else {
            Ok(false)
          }
        );
        check(true);
        frame_support::storage::TransactionOutcome::Rollback(Ok::<_, DispatchError>(spent))
      })
      .unwrap();
      assert_eq!(root(), before);
      check(false);

      // Observe each page in a separate replay of the same queue item. No re-enqueue.
      // Draining the sibling resets the marker. Only Parent-first also gets
      // a visit before that reset. No individual deposit needs an SDK retry.
      let visits = match case {
        Retire => 1,
        YieldAlone | SiblingFirst => 2,
        ParentFirst => 3,
      };
      let serve = |run: &dyn Fn() -> Weight, repairs| {
        let mut observed = None;
        if h1_storage_trace::enabled() {
          for index in [0, 1] {
            let key = DeadlineIndexPages::<Runtime>::hashed_key_for(WakeupClock::Block, index);
            storage::start_transaction();
            let (weight, operations) =
              h1_storage_trace::key_operations("parent-overclaim", &key, run);
            assert_deadline_page_attempts(index, true, repairs, &operations);
            let outcome = (weight, root());
            assert_eq!(observed.get_or_insert(outcome.clone()), &outcome);
            storage::rollback_transaction();
            assert_eq!(root(), before);
          }
        }
        let charged = run();
        if let Some(outcome) = observed {
          assert_eq!((charged, root()), outcome);
        }
        charged
      };
      if case == ParentFirst {
        storage::start_transaction();
      }
      let service = serve(&service_queue, visits);
      let bump = W::bump_service_head();
      let visit = crate::configs::parent_service::single_head_control::<W>() - bump;
      let extra = if let Some((topic, balance)) = paid {
        assert_eq!(MessageQueue::footprint(sibling.clone()), Default::default());
        assert!(!Pages::<Runtime>::contains_key(sibling.clone(), 0));
        assert!(Balances::free_balance(&BOB) > balance);
        let receipts = System::events()
          .into_iter()
          .filter_map(|r| match r.event {
            RuntimeEvent::MessageQueue(QueueEvent::Processed {
              origin,
              id,
              success,
              weight_used,
            }) => {
              assert_eq!(origin, sibling);
              assert_eq!(id.0, topic);
              assert!(success);
              Some(weight_used)
            }
            RuntimeEvent::MessageQueue(
              QueueEvent::ProcessingFailed { .. } | QueueEvent::OverweightEnqueued { .. },
            ) => panic!("unexpected queue refusal"),
            _ => None,
          })
          .collect::<Vec<_>>();
        assert_eq!(receipts.len(), 1);
        let outcome = (root(), receipts[0]);
        assert_eq!(matched.get_or_insert(outcome.clone()), &outcome);
        visit + receipts[0]
      } else if skipped {
        Weight::zero()
      } else {
        // Retiring a singleton still leaves an empty queue probe.
        W::service_queue_base() + W::ready_ring_unknit()
      };
      assert_eq!(service, bump + (visit + spent) * visits as u64 + extra);
      if case == ParentFirst {
        let settled = root();
        storage::rollback_transaction();
        assert_eq!(root(), before);
        // Same queued state and height, but the hook selects its own service cap.
        // This isolates the pallet hook, not the surrounding Executive or Prepass.
        storage::start_transaction();
        let initialize =
          || <MessageQueue as frame_support::traits::OnInitialize<u32>>::on_initialize(end + 1);
        assert_eq!(serve(&initialize, visits), service);
        assert_eq!(root(), settled);
        check(false);
        storage::rollback_transaction();
        // All four queue/page/item probes, the sibling and two executed Parent
        // prefixes are paid before the third Parent processor admission check.
        let prefix = bump + extra + visit * 3 + spent * 2;
        let exact = prefix + required;
        assert!(exact.all_lte(crate::configs::MessageQueueServiceWeight::get()));
        for short in [Weight::from_parts(1, 0), Weight::from_parts(0, 1)] {
          assert_eq!(root(), before);
          storage::start_transaction();
          assert_eq!(
            serve(&|| MessageQueue::service_queues(exact - short), 2),
            prefix
          );
          assert_eq!(root(), settled);
          check(false);
          storage::rollback_transaction();
        }
        assert_eq!(root(), before);
        assert_eq!(serve(&|| MessageQueue::service_queues(exact), 3), service);
        assert_eq!(root(), settled);
      }
      check(!skipped);
      if skipped {
        if case == YieldAlone {
          assert_eq!(
            root(),
            before,
            "Yield must restore the complete queued state"
          );
        }
        assert_eq!(ServiceHead::<Runtime>::get(), Some(origin.clone()));
        assert_eq!(page(), Some(pending));
        assert_eq!(MessageQueue::footprint(origin), footprint);
        assert!(!System::events().iter().any(|r| matches!(
          r.event,
          RuntimeEvent::MessageQueue(
            QueueEvent::Processed {
              origin: AggregateMessageOrigin::Parent,
              ..
            } | QueueEvent::ProcessingFailed { .. }
          )
        )));
      } else {
        assert_eq!(page(), None);
        assert_eq!(parent_processor_weight(false), spent);
      }
    });
  }
}

#[test]
#[ignore = "isolated SDK state-event observation; run without concurrent subscribers"]
fn parent_queue_overclaim_deadline_attempts() {
  crate::tests::h1_storage_trace::recorded(
    parent_queue_expired_policy_overclaim_commits_only_without_skipped_reserve,
  );
}

#[test]
fn parent_definite_deposits_distinguish_repeated_and_distinct_expiry() {
  use crate::{
    Actors,
    tests::common::{policy_recipient, seeded_test_ext},
  };
  use pallet_deos_actors::{CloseReason, Event::ActorClosed};
  use sp_io::storage;

  seeded_test_ext().execute_with(|| {
    let class = register_relay_asset();
    let end = <Runtime as pallet_deos_actors::Config>::MinWindowLength::get();
    let (a, first) = policy_recipient(end);
    let (b, second) = policy_recipient(end);
    assert_ne!(first, second);
    System::set_block_number(end + 1);
    System::reset_events();
    let count = Actors::active_actor_count();
    let survivor = Actors::actor_identity(b).unwrap();
    let root = || storage::root(crate::VERSION.state_version());
    let original = root();
    let instructions = UnitWeightCost::get().saturating_mul(4);
    let required = instructions + queue::trap_bound(1);
    let serve = |distinct: bool| {
      let last = if distinct { &second } else { &first };
      let one = |who: &AccountId| DepositAsset {
        assets: Definite(assets(1)),
        beneficiary: local(who.clone()),
      };
      let wire = VersionedXcm::from(Xcm::<RuntimeCall>(vec![
        unpaid(),
        ReserveAssetDeposited(assets(2)),
        one(&first),
        one(last),
      ]))
      .encode();
      for short in [Weight::from_parts(1, 0), Weight::from_parts(0, 1)] {
        assert_eq!(
          execute(&wire, required - short),
          (
            Err(ProcessMessageError::Overweight(required)),
            Weight::zero()
          )
        );
        assert_eq!(root(), original);
      }
      storage::start_transaction();
      assert_eq!(execute(&wire, required), (Ok(true), instructions));
      storage::rollback_transaction();
      assert_eq!(root(), original);

      storage::start_transaction();
      MessageQueue::enqueue_message(
        wire.as_slice().try_into().unwrap(),
        AggregateMessageOrigin::Parent,
      );
      let queued = root();
      let run = || {
        System::reset_events();
        let spent = service_queue();
        assert_eq!(parent_processor_weight(true), instructions);
        let deposited = |who: &AccountId| {
          RuntimeEvent::Assets(AssetEvent::Deposited {
            asset_id: class,
            who: who.clone(),
            amount: 1,
          })
        };
        let closed = |actor_id| {
          RuntimeEvent::Actors(ActorClosed {
            actor_id,
            reason: CloseReason::WindowExpired,
          })
        };
        let mut expected = vec![
          RuntimeEvent::Assets(AssetEvent::IssuedCredit {
            asset_id: class,
            amount: 2,
          }),
          deposited(&first),
          closed(a),
          deposited(last),
        ];
        if distinct {
          expected.push(closed(b));
        }
        let events = System::events()
          .into_iter()
          .map(|r| r.event)
          .filter(|event| {
            matches!(
              event,
              RuntimeEvent::Assets(_) | RuntimeEvent::Actors(ActorClosed { .. })
            )
          })
          .collect::<Vec<_>>();
        assert_eq!(events, expected);
        assert!(xcm_events().is_empty());
        assert_eq!(Assets::total_issuance(class), 2);
        assert_eq!(Assets::balance(class, &first), if distinct { 1 } else { 2 });
        assert_eq!(Assets::balance(class, &second), u128::from(distinct));
        assert_parent_backing(class, 0);
        assert_eq!(
          Actors::active_actor_count(),
          count - 1 - u32::from(distinct)
        );
        assert!(Actors::actor_identity(a).is_none());
        assert_eq!(Actors::sovereign_index(&first), None);
        assert_eq!(
          Actors::actor_identity(b),
          (!distinct).then_some(survivor.clone())
        );
        assert_eq!(Actors::sovereign_index(&second), (!distinct).then_some(b));
        let settled = root();
        service_queue();
        assert_eq!(root(), settled);
        (spent, settled)
      };
      storage::start_transaction();
      let provisional = run();
      storage::rollback_transaction();
      assert_eq!(root(), queued);
      // Replay the restored item without a second enqueue.
      assert_eq!(run(), provisional);
      storage::rollback_transaction();
      assert_eq!(root(), original);
      (wire.len(), provisional.0)
    };
    assert_eq!(serve(false), serve(true));
  });
}

#[test]
fn parent_queue_single_deposit_meter_does_not_distinguish_policy_expiry() {
  check_parent_policy_deposit(&[0]);
}

#[test]
fn parent_queue_policy_expiry_repairs_the_first_multi_page_deadline_index() {
  let offsets = (0..33).collect::<Vec<_>>();
  check_parent_policy_deposit(&offsets[..32]);
  check_parent_policy_deposit(&offsets);
}

#[test]
fn parent_queue_policy_expiry_swaps_across_surviving_deadline_pages() {
  // After popping slot 33, both children of slot 15 remain on opposite pages.
  let mut offsets = (0..34).collect::<Vec<_>>();
  let (left_root, left) = check_parent_policy_deposit(&offsets);
  offsets.swap(31, 32);
  let (right_root, right) = check_parent_policy_deposit(&offsets);
  assert_ne!(left_root, right_root);
  assert_eq!(left, right);
}

#[test]
#[ignore = "isolated SDK state-event observation; run without concurrent subscribers"]
fn parent_queue_deadline_page_attempts() {
  crate::tests::h1_storage_trace::recorded(
    parent_queue_policy_expiry_swaps_across_surviving_deadline_pages,
  );
}

fn check_parent_deadline_repair(
  end: u32,
  offsets: &[u32],
  destroyed: bool,
  check_original: impl Fn(Vec<u8>, Vec<u8>, bool),
) {
  use crate::Actors;
  use pallet_deos_actors::{
    DeadlineIndexPages, DeadlineIndexPositions, WakeupClock::Block, WakeupKey,
  };

  // Both orders are already heaps. At width 34 the smaller sibling (end + 32)
  // can be on either page. At 32 the same key is popped before the descent.
  let original = offsets
    .iter()
    .map(|i| WakeupKey::Block(end + 1 + i))
    .collect::<Vec<_>>();
  for (page, chunk) in original.chunks(32).enumerate() {
    check_original(
      DeadlineIndexPages::<Runtime>::hashed_key_for(Block, page as u64),
      chunk.encode(),
      true,
    );
  }
  let last_child = offsets.iter().position(|&offset| offset == 31).unwrap();
  let path = [1, 3, 7, 15, last_child];
  for (slot, deadline) in original.iter().enumerate() {
    let visited = slot == 0 || path.contains(&slot) || slot + 1 == original.len();
    check_original(
      DeadlineIndexPositions::<Runtime>::hashed_key_for(deadline),
      (slot as u32).encode(),
      visited,
    );
  }

  let mut heap = original;
  if destroyed {
    heap.swap_remove(0);
    for child in path {
      if child < heap.len() {
        heap.swap((child - 1) / 2, child);
      }
    }
    assert_eq!(
      Actors::deadline_index_positions(WakeupKey::Block(end + 1)),
      None
    );
  }
  assert_eq!(Actors::deadline_index_len(Block), heap.len() as u32);
  for (page, chunk) in heap.chunks(32).enumerate() {
    assert_eq!(
      Actors::deadline_index_pages(Block, page as u64)
        .unwrap()
        .as_slice(),
      chunk
    );
  }
  assert_eq!(
    DeadlineIndexPages::<Runtime>::contains_key(Block, 1),
    heap.len() > 32
  );
  for (index, key) in heap.iter().enumerate() {
    assert_eq!(Actors::deadline_index_positions(key), Some(index as u32));
  }
}

fn check_parent_policy_deposit(offsets: &[u32]) -> (sp_core::H256, (Vec<u8>, Weight, Weight)) {
  use crate::{
    Actors,
    tests::common::{policy_recipient, seeded_test_ext},
  };
  use frame_support::traits::StorageInfoTrait;
  use pallet_deos_actors::{
    ActiveActorCount, ActorBehaviorMonitors, ActorBehaviorPolicies, CloseReason,
  };
  use sp_core::Blake2Hasher;
  use sp_trie::{LayoutV1, read_trie_value, recorder::Recorder};

  #[derive(Clone, Copy, Debug, PartialEq, Eq)]
  enum Case {
    Live,
    Expired,
    OverlaySuccess,
    OverlayRefusal,
  }
  use Case::*;

  let width = offsets.len();
  assert_eq!(offsets[0], 0);
  let deliver = |case: Case| {
    let expired = case != Live;
    let refused = case == OverlayRefusal;
    let end = <Runtime as pallet_deos_actors::Config>::MinWindowLength::get();
    let mut ext = seeded_test_ext();
    let (class, actor, recipient, count, wire) = ext.execute_with(|| {
      let class = register_relay_asset();
      let (actor, recipient) = policy_recipient(end);
      for offset in &offsets[1..] {
        policy_recipient(end + offset);
      }
      let count = Actors::active_actor_count();
      let wire = VersionedXcm::<RuntimeCall>::from(Xcm(vec![
        unpaid(),
        ReserveAssetDeposited(assets(100)),
        deposit(recipient.clone()),
      ]))
      .encode();
      MessageQueue::enqueue_message(
        wire.as_slice().try_into().unwrap(),
        AggregateMessageOrigin::Parent,
      );
      System::reset_events();
      (class, actor, recipient, count, wire)
    });
    ext.commit_all().unwrap();
    let root = *ext.backend.root();
    // Keep the original root fixed. Shadow the same counter on both refusal-pair arms.
    let identity = ext.execute_with(|| {
      System::set_block_number(end + u32::from(expired));
      if matches!(case, OverlaySuccess | OverlayRefusal) {
        ActiveActorCount::<Runtime>::put(if refused { 0 } else { count });
      }
      Actors::actor_identity(actor).unwrap()
    });
    let (service, recorder) = if matches!(case, OverlaySuccess | OverlayRefusal) {
      replay_parent_after_outer_rollback(&mut ext, refused, offsets)
    } else {
      let recorder = Recorder::<Blake2Hasher>::default();
      (
        ext.execute_with_recorder(recorder.clone(), service_queue),
        recorder,
      )
    };
    let records = recorder.recorded_keys();
    assert_eq!(records.len(), 1);
    let keys = &records[&root];
    let proof = recorder.to_storage_proof();
    let bytes = recorder.estimate_encoded_size();
    assert_eq!(
      bytes,
      proof.iter_nodes().map(Encode::encoded_size).sum::<usize>()
    );
    let observed = (keys.len(), proof.len(), bytes);
    let expected = match (width, case) {
      (1, Live) => (27, 51, 6264),
      (1, Expired) => (38, 60, 7127),
      (1, OverlaySuccess) => (37, 60, 7127),
      (1, OverlayRefusal) => (38, 60, 6907),
      (32..=34, Live) => (27, 61, 10362),
      (32, Expired) => (43, 78, 13019),
      (32, OverlaySuccess) => (42, 78, 13019),
      (32, OverlayRefusal) => (43, 77, 12498),
      (33, Expired) => (45, 81, 13185),
      (33, OverlaySuccess) => (44, 81, 13185),
      (33, OverlayRefusal) => (45, 80, 12664),
      (34, Expired) => (45, 81, 13195),
      (34, OverlaySuccess) => (44, 81, 13195),
      (34, OverlayRefusal) => (45, 80, 12674),
      _ => unreachable!("only singleton and first two pages"),
    };
    assert_eq!(observed, expected, "{width} {case:?}");
    if width > 1 {
      let db = proof.to_memory_db::<Blake2Hasher>();
      ext.execute_with(|| {
        check_parent_deadline_repair(end, offsets, expired && !refused, |key, value, visited| {
          assert_eq!(keys.contains_key(key.as_slice()), expired && visited);
          if expired && visited {
            assert_eq!(
              read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &key, None, None).unwrap(),
              Some(value)
            );
          }
        });
      });
    }
    let check = || {
      let processor = parent_processor_weight(!refused);
      let trap = if refused {
        trap_weight(1)
      } else {
        Weight::zero()
      };
      assert_eq!(processor, UnitWeightCost::get().saturating_mul(3) + trap);
      assert!(processor.all_lt(service));
      let held = if refused { 100 } else { 0 };
      assert_eq!(Assets::balance(class, &recipient), 100 - held);
      assert_eq!(Assets::total_issuance(class), 100);
      assert_parent_backing(class, held);
      let destroyed = expired && !refused;
      let remaining = if refused {
        0
      } else {
        count - u32::from(destroyed)
      };
      assert_eq!(Actors::active_actor_count(), remaining);
      assert_eq!(
        Actors::actor_identity(actor),
        (!destroyed).then_some(identity.clone())
      );
      assert_eq!(
        ActorBehaviorPolicies::<Runtime>::contains_key(actor),
        !destroyed
      );
      assert_eq!(
        ActorBehaviorMonitors::<Runtime>::contains_key(actor),
        !destroyed
      );
      assert_eq!(
        Actors::sovereign_index(&recipient),
        (!destroyed).then_some(actor)
      );
      let closed = RuntimeEvent::Actors(pallet_deos_actors::Event::ActorClosed {
        actor_id: actor,
        reason: CloseReason::WindowExpired,
      });
      assert_eq!(
        System::events().iter().any(|r| r.event == closed),
        destroyed
      );
      processor
    };
    let processor = ext.execute_with(check);
    if matches!(case, OverlaySuccess | OverlayRefusal) {
      ext.execute_with(service_queue);
      assert_eq!(ext.execute_with(check), processor);
    }
    ((root, wire, service, processor), records, proof)
  };
  let (live, live_keys, live_proof) = deliver(Live);
  let (expired, expired_keys, expired_proof) = deliver(Expired);
  assert_eq!(live, expired);
  let (success, success_keys, success_proof) = deliver(OverlaySuccess);
  assert_eq!(success, expired);
  let (root, wire, service, processor) = success;
  let (failure, failure_keys, failure_proof) = deliver(OverlayRefusal);
  let trap = trap_weight(1);
  assert_eq!(failure.0, root);
  assert_eq!(failure.1, wire);
  assert_eq!(failure.2, service + trap);
  assert_eq!(failure.3, processor + trap);
  let counter = ActiveActorCount::<Runtime>::hashed_key();
  let mut original = expired_keys[&root].clone();
  assert!(original.remove(counter.as_slice()).is_some());
  assert_eq!(original, success_keys[&root]);
  assert!(!failure_keys[&root].contains_key(counter.as_slice()));
  assert_eq!(success_proof, expired_proof);
  if width > 1 {
    return (root, (wire, service, processor));
  }

  // Runtime rollback restores storage, not this backend recorder. Compare actual
  // node sets rather than treating the net size change as discarded work.
  let x = success_proof.into_nodes();
  let y = failure_proof.into_nodes();
  assert_eq!(x.intersection(&y).count(), 58);
  assert_eq!(
    x.intersection(&y).map(Encode::encoded_size).sum::<usize>(),
    6741
  );
  let info = crate::AllPalletsWithSystem::storage_info();
  let owner = |key: &[u8]| {
    info
      .iter()
      .find(|item| key.starts_with(&item.prefix))
      .unwrap()
  };
  let a = &success_keys[&root];
  let b = &failure_keys[&root];
  let mut success_only = Vec::new();
  let mut refusal_only = Vec::new();
  for (left, right, names) in [(a, b, &mut success_only), (b, a, &mut refusal_only)] {
    for k in left.keys().filter(|k| !right.contains_key(*k)) {
      let item = owner(k);
      names.push((
        std::str::from_utf8(&item.pallet_name).unwrap(),
        std::str::from_utf8(&item.storage_name).unwrap(),
      ));
    }
    names.sort();
  }
  assert_eq!(
    success_only,
    [
      ("Actors", "ActorIdentityCount"),
      ("Actors", "ActorStateHolds"),
      ("Actors", "SystemSovereigns"),
    ]
  );
  assert_eq!(
    refusal_only,
    [
      ("Actors", "SovereignIndex"),
      ("Assets", "Account"),
      ("PolkadotXcm", "HeldAssetTraps"),
      ("System", "Account"),
    ]
  );

  let common = &live_keys[&root];
  let all = &expired_keys[&root];
  assert!(common.iter().all(|(k, access)| all.get(k) == Some(access)));
  let db = expired_proof.to_memory_db::<Blake2Hasher>();
  assert!(
    live_proof
      .into_nodes()
      .is_subset(&expired_proof.into_nodes())
  );

  let mut extra = Vec::new();
  for key in all.keys().filter(|k| !common.contains_key(*k)) {
    let owner = owner(key);
    assert_eq!(owner.pallet_name, b"Actors");
    let original =
      read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None).unwrap();
    extra.push((
      std::str::from_utf8(&owner.storage_name).unwrap(),
      original.map(|v| v.len()),
    ));
  }
  extra.sort();
  assert_eq!(
    extra,
    [
      ("ActiveActorCount", Some(4)),
      ("ActorIdentityCount", Some(4)),
      ("ActorStateHolds", None),
      ("ActorWaitingCursorIndices", None),
      ("ActorWaitingOccupancies", None),
      ("DeadlineHeaders", Some(41)),
      ("DeadlineIndexLen", Some(4)),
      ("DeadlineIndexPages", Some(6)),
      ("DeadlineIndexPositions", Some(4)),
      ("SystemSovereigns", Some(9)),
      ("TriggerDeadlineHandles", None),
    ]
  );
  (root, (wire, service, processor))
}

// Preparation only: no ledger execution or assumption that every deposit fails.
#[test]
fn mixed_deposit_wire_depth_precedes_conversion_and_weighing() {
  use polkadot_sdk::staging_xcm_executor::traits::WeightBounds;
  use xcm::IntoVersion;

  // Each run installs the next appendix and then takes a chain of handlers.
  // Build inside out so no handler overwrites its run's pending appendix.
  fn program(runs: &[usize]) -> Xcm<RuntimeCall> {
    let deposit = || DepositAsset {
      assets: AllCounted(2).into(),
      beneficiary: local(BOB),
    };
    let mut next = None;
    for &length in runs.iter().rev() {
      let mut body = Xcm(vec![deposit()]);
      for _ in 1..length {
        body = Xcm(vec![SetErrorHandler(body), deposit()]);
      }
      if let Some(appendix) = next {
        body.0.insert(0, SetAppendix(appendix));
      }
      next = Some(body);
    }
    let mut prefix = vec![
      unpaid(),
      WithdrawAsset((Here, crate::EXISTENTIAL_DEPOSIT).into()),
      ReserveAssetDeposited(assets(100)),
    ];
    prefix.extend(next.unwrap().0);
    Xcm(prefix)
  }

  new_test_ext().execute_with(|| {
    for version in [3, 4, 5] {
      for (runs, accepted) in [
        (&[9, 8, 7, 6, 5, 4, 3, 2, 1][..], true),
        (&[10][..], version == 3),
        (&[11][..], false),
        (&[10, 9, 8, 7, 6, 5, 4][..], version == 3),
        (&[10, 9, 8, 7, 6, 5, 4, 1][..], false),
      ] {
        let wire = VersionedXcm::from(program(runs))
          .into_version(version)
          .unwrap()
          .encode();
        let decoded =
          VersionedXcm::<RuntimeCall>::decode_all_with_mem_and_depth_limit(&mut &wire[..]);
        assert_eq!(
          decoded.is_ok(),
          accepted,
          "v{version} {runs:?}: {:?}",
          decoded.as_ref().err()
        );
        if !accepted {
          continue;
        }
        let mut current = Xcm::<RuntimeCall>::try_from(decoded.unwrap()).unwrap();
        assert_eq!(current.encode(), program(runs).encode());
        let count = 2 * runs.iter().sum::<usize>() + 2;
        let weight =
          <XcmConfig as xcm_executor::Config>::Weigher::weight(&mut current, Weight::MAX).unwrap();
        assert_eq!(weight, UnitWeightCost::get().saturating_mul(count as u64));
        let prepared = queue::QueueExecutor::prepare(current.clone(), Weight::MAX).unwrap();
        assert_eq!(prepared.weight_of(), weight + queue::trap_bound(3));
        if count == 100 {
          let mut over = current.clone();
          over.0.push(ClearError);
          let bytes = VersionedXcm::from(over)
            .into_version(version)
            .unwrap()
            .encode();
          assert!(
            VersionedXcm::<RuntimeCall>::decode_all_with_mem_and_depth_limit(&mut &bytes[..])
              .is_err()
          );
        }
        let mut properties = Properties {
          weight_credit: Weight::zero(),
          message_id: None,
        };
        assert_ok!(MessageBarrier::<TakeWeightCredit>::should_execute(
          &Location::parent(),
          current.inner_mut(),
          weight,
          &mut properties
        ));
      }
    }
  });
}

#[test]
fn parent_mixed_expiry_close_depends_on_second_credit() {
  for nested in [false, true] {
    check_mixed_expiry(nested);
  }
}

fn check_mixed_expiry(nested: bool) {
  use crate::{
    Actors,
    configs::assets_config::AssetRegistryAccount,
    tests::{
      common::{expired_policy_recipient, seeded_test_ext},
      h1_storage_trace,
    },
  };
  use frame_support::traits::{AccountTouch, Get};
  use pallet_deos_actors::{ActorIdentityCount, CloseReason, SovereignIndex};
  use sp_io::storage;

  seeded_test_ext().execute_with(|| {
    let class = register_relay_asset();
    let (actor, recipient) = expired_policy_recipient();
    let identity = Actors::actor_identity(actor).unwrap();
    let identities = ActorIdentityCount::<Runtime>::get();
    let parent = Location::parent();
    let sovereign = LocationToAccountId::convert_location(&parent).unwrap();
    let ed = crate::EXISTENTIAL_DEPOSIT;
    assert_ok!(Balances::transfer_keep_alive(
      RuntimeOrigin::signed(ALICE),
      sovereign.clone().into(),
      2 * ed
    ));
    assert_ok!(<Assets as AccountTouch<_, _>>::touch(
      class, &recipient, &ALICE
    ));
    let native = Balances::free_balance(&recipient);
    let source = Balances::free_balance(&sovereign);
    let supply = Balances::total_issuance();
    let deposit = || DepositAsset {
      assets: AllCounted(2).into(),
      beneficiary: local(recipient.clone()),
    };
    let mut program = vec![
      unpaid(),
      WithdrawAsset((Here, ed).into()),
      ReserveAssetDeposited(assets(100)),
    ];
    if nested {
      program.push(SetErrorHandler(Xcm(vec![deposit()])));
      program.push(SetAppendix(Xcm(vec![deposit()])));
    }
    program.push(deposit());
    let wire = VersionedXcm::from(Xcm::<RuntimeCall>(program)).encode();
    MessageQueue::enqueue_message(
      wire.as_slice().try_into().unwrap(),
      AggregateMessageOrigin::Parent,
    );
    System::reset_events();
    let root = || storage::root(crate::VERSION.state_version());
    let original = root();
    let unit = UnitWeightCost::get();
    let instructions = unit.saturating_mul(if nested { 8 } else { 4 });
    let required = instructions + queue::trap_bound(if nested { 3 } else { 2 });
    let serve = |blocked| {
      storage::start_transaction();
      if blocked {
        assert_ok!(Assets::block(
          RuntimeOrigin::signed(AssetRegistryAccount::get()),
          class,
          recipient.clone().into()
        ));
        System::reset_events();
      }
      let before = root();
      // On success only the unused handler is refunded. The appendix still
      // executes against empty holding. On failure each fragment retries the restored pair.
      let attempts = if nested && blocked { 3 } else { 1 };
      let expected = if blocked {
        instructions + trap_weight(2)
      } else if nested {
        instructions - unit
      } else {
        instructions
      };
      for short in [Weight::from_parts(1, 0), Weight::from_parts(0, 1)] {
        assert_eq!(
          execute(&wire, required - short),
          (
            Err(ProcessMessageError::Overweight(required)),
            Weight::zero()
          )
        );
        assert_eq!(root(), before);
      }
      storage::start_transaction();
      assert_eq!(execute(&wire, required), (Ok(!blocked), expected));
      storage::rollback_transaction();
      assert_eq!(root(), before);

      storage::start_transaction();
      let spent = service_queue();
      assert_eq!(parent_processor_weight(!blocked), expected);
      assert_eq!(Balances::free_balance(&sovereign), source - ed);
      assert_eq!(Balances::total_issuance(), supply);
      assert_eq!(Assets::total_issuance(class), 100);
      assert_eq!(
        Balances::free_balance(&recipient),
        native + if blocked { 0 } else { ed }
      );
      assert_eq!(
        Assets::balance(class, &recipient),
        if blocked { 0 } else { 100 }
      );
      assert_native_backing(if blocked { ed } else { 0 });
      assert_parent_backing(class, if blocked { 100 } else { 0 });
      assert_eq!(
        Actors::actor_identity(actor),
        blocked.then_some(identity.clone())
      );
      assert_eq!(
        Actors::sovereign_index(&recipient),
        blocked.then_some(actor)
      );
      assert_eq!(
        ActorIdentityCount::<Runtime>::get(),
        identities - u32::from(!blocked)
      );
      let closes = System::events()
        .into_iter()
        .filter(|r| {
          matches!(r.event, RuntimeEvent::Actors(pallet_deos_actors::Event::ActorClosed {
          actor_id, reason: CloseReason::WindowExpired
        }) if actor_id == actor)
        })
        .count();
      assert_eq!(closes, usize::from(!blocked));
      if blocked {
        let events = xcm_events();
        let (terminal, failures) = events.split_last().unwrap();
        assert_eq!(failures.len(), attempts);
        assert!(failures.iter().all(|event| matches!(
          event,
          pallet_xcm::Event::ProcessXcmError {
            error: XcmError::FailedToTransactAsset(_),
            ..
          }
        )));
        let pallet_xcm::Event::AssetsTrapped {
          origin,
          assets: trapped,
          ..
        } = terminal
        else {
          panic!("expected one joint trap after all failed fragments");
        };
        assert_eq!(origin, &parent);
        let both: xcm::latest::Assets = vec![
          Asset::from((Here, ed)),
          Asset::from((parent.clone(), 100u128)),
        ]
        .into();
        assert_eq!(*trapped, xcm::VersionedAssets::from(both));
      } else {
        assert!(xcm_events().is_empty());
      }
      let settled = root();
      service_queue();
      assert_eq!(root(), settled);
      storage::rollback_transaction();
      assert_eq!(root(), before);
      if h1_storage_trace::enabled() {
        // Each key is observed on a separate replay of the same queue service.
        let trace = |key: &[u8]| {
          storage::start_transaction();
          let (charge, ops) = h1_storage_trace::key_operations("mixed-expiry", key, service_queue);
          assert_eq!(charge, spent);
          assert_eq!(root(), settled);
          storage::rollback_transaction();
          assert_eq!(root(), before);
          ops
        };
        let get = |n| ("Get".to_owned(), n, n == 0);
        let put = |n| ("Put".to_owned(), n, n == 0);
        assert_eq!(
          trace(&ActorIdentityCount::<Runtime>::hashed_key()),
          vec![[get(4), get(4), put(4)]; attempts].concat()
        );
        assert_eq!(
          trace(&SovereignIndex::<Runtime>::hashed_key_for(&recipient)),
          vec![[get(8), get(8), get(8), put(0), get(0), get(0)]; attempts].concat()
        );
        // Blocked: can_increase rejects twice per fragment. Liquid: one can_increase,
        // followed by the account mutation's own read and write.
        let mut expected = vec![get(66); 2 * attempts];
        if !blocked {
          expected.push(put(66));
        }
        assert_eq!(
          trace(&pallet_assets::Account::<Runtime>::hashed_key_for(
            class, &recipient
          )),
          expected
        );
      }
      storage::rollback_transaction();
      assert_eq!(root(), original);
      spent
    };
    let liquid = serve(false);
    let refund = if nested { unit } else { Weight::zero() };
    assert_eq!(serve(true), liquid + refund + trap_weight(2));
  });
}

#[test]
#[ignore = "isolated SDK state-event observation; run without concurrent subscribers"]
fn parent_mixed_expiry_attempts() {
  crate::tests::h1_storage_trace::recorded(parent_mixed_expiry_close_depends_on_second_credit);
}

#[test]
fn parent_queue_expired_policy_close_retries_from_backed_custody() {
  use crate::{
    Actors,
    tests::common::{expired_policy_recipient, seeded_test_ext},
  };
  use pallet_deos_actors::{
    ActiveActorCount, ActorBehaviorMonitors, ActorBehaviorPolicies, CloseReason,
  };

  seeded_test_ext().execute_with(|| {
    let class = register_relay_asset();
    let (actor, recipient) = expired_policy_recipient();
    let count = Actors::active_actor_count();
    let identity = Actors::actor_identity(actor).unwrap();
    let send = |source| {
      let wire =
        VersionedXcm::<RuntimeCall>::from(Xcm(vec![unpaid(), source, deposit(recipient.clone())]))
          .encode();
      MessageQueue::enqueue_message(
        wire.as_slice().try_into().unwrap(),
        AggregateMessageOrigin::Parent,
      );
    };
    // Inject an inconsistent finalization counter, not a preflight or ledger refusal.
    // The failed deposit must leave the entire Parent credit claimable.
    ActiveActorCount::<Runtime>::put(0);
    send(ReserveAssetDeposited(assets(100)));
    assert_processed_once(false, || {
      assert_eq!(Assets::balance(class, &recipient), 0);
      assert_eq!(Assets::total_issuance(class), 100);
      assert_parent_backing(class, 100);
      assert_eq!(Actors::actor_identity(actor), Some(identity.clone()));
      assert!(ActorBehaviorPolicies::<Runtime>::contains_key(actor));
      assert!(ActorBehaviorMonitors::<Runtime>::contains_key(actor));
      assert_eq!(Actors::sovereign_index(&recipient), Some(actor));
    });
    ActiveActorCount::<Runtime>::put(count);
    send(claim(100));
    assert_processed_once(true, || {
      assert_eq!(Actors::active_actor_count(), count - 1);
      assert!(Actors::actor_identity(actor).is_none());
      assert!(!ActorBehaviorPolicies::<Runtime>::contains_key(actor));
      assert!(!ActorBehaviorMonitors::<Runtime>::contains_key(actor));
      assert_eq!(Actors::sovereign_index(&recipient), None);
      System::assert_has_event(RuntimeEvent::Actors(
        pallet_deos_actors::Event::ActorClosed {
          actor_id: actor,
          reason: CloseReason::WindowExpired,
        },
      ));
      assert_eq!(Assets::balance(class, &recipient), 100);
      assert_eq!(Assets::total_issuance(class), 100);
      assert_parent_backing(class, 0);
    });
    send(claim(100));
    assert_processed_once(false, || {
      assert_eq!(Assets::balance(class, &recipient), 100);
      assert_eq!(Assets::total_issuance(class), 100);
      assert_parent_backing(class, 0);
    });
  });
}

#[test]
fn parent_queue_tracks_the_effective_claimer_across_origin_changes() {
  new_test_ext().execute_with(|| {
    let class = register_relay_asset();
    let relay = Location::parent();
    let child = Location::new(1, [PalletInstance(42)]);
    let descend = || DescendOrigin([PalletInstance(42)].into());
    let account = crate::configs::fixture_trap_account();
    let send = |program, complete, parent, descendant, delivered| {
      let wire = VersionedXcm::<RuntimeCall>::from(Xcm(program)).encode();
      MessageQueue::enqueue_message(
        wire.as_slice().try_into().unwrap(),
        AggregateMessageOrigin::Parent,
      );
      assert_processed_once(complete, || {
        assert_eq!(held(&relay, relay.clone()), parent);
        assert_eq!(held(&child, relay.clone()), descendant);
        assert_eq!(Assets::balance(class, &account), parent + descendant);
        assert_eq!(Assets::balance(class, &BOB), delivered);
        assert_eq!(
          Assets::total_issuance(class),
          parent + descendant + delivered
        );
        assert_ok!(PolkadotXcm::try_state_trap_account());
      });
    };
    // A terminal trap uses the current origin. Clearing it restores the initial
    // claimer without moving an earlier entitlement in the same class.
    let reserve = || ReserveAssetDeposited(assets(100));
    send(
      vec![unpaid(), reserve(), descend(), Trap(0)],
      false,
      0,
      100,
      0,
    );
    send(
      vec![unpaid(), reserve(), descend(), ClearOrigin, Trap(1)],
      false,
      100,
      100,
      0,
    );
    send(vec![unpaid(), claim(100), deposit(BOB)], true, 0, 100, 100);
    send(vec![unpaid(), claim(1), deposit(BOB)], false, 0, 100, 100);
    let assert_unknown_claim = || {
      assert!(matches!(
        xcm_events().as_slice(),
        [pallet_xcm::Event::ProcessXcmError {
          error: XcmError::UnknownClaim,
          ..
        }]
      ));
    };
    assert_unknown_claim();
    // A partial take trapped under the same origin returns all 40 units to its book.
    send(
      vec![unpaid(), descend(), claim(40), Trap(2)],
      false,
      0,
      100,
      100,
    );
    let events = xcm_events();
    assert!(matches!(events.as_slice(), [
      pallet_xcm::Event::AssetsClaimed { origin: from, assets: taken, .. },
      pallet_xcm::Event::ProcessXcmError { error: XcmError::Trap(2), .. },
      pallet_xcm::Event::AssetsTrapped { origin: to, assets: returned, .. },
    ] if from == &child && to == &child && taken == &xcm::VersionedAssets::from(assets(40))
      && returned == taken));
    let settle = |amount| vec![unpaid(), descend(), claim(amount), deposit(BOB)];
    send(settle(40), true, 0, 60, 140);
    send(settle(60), true, 0, 0, 200);
    send(settle(1), false, 0, 0, 200);
    assert_unknown_claim();
  });
}

#[test]
fn parent_claim_cannot_sweep_a_second_claimers_subminimum_backing() {
  new_test_ext().execute_with(|| {
    let id = register_relay_asset_with_minimum(100);
    trap(100, 1);
    trap_for_alice(1, 2);
    let account = crate::configs::fixture_trap_account();
    let check = || {
      assert_eq!(held(&Location::parent(), Location::parent()), 100);
      assert_eq!(held(&local(ALICE), Location::parent()), 1);
      assert_eq!(Assets::balance(id, &account), 101);
      assert_eq!(Assets::balance(id, &BOB), 0);
      assert_eq!(Assets::total_issuance(id), 101);
    };
    check();
    process_parent(Xcm(vec![unpaid(), claim(100), deposit(BOB)]), 3, false);
    check();
    // An independent credit makes both residual accounts viable.
    trap_for_alice(99, 4);
    process_parent(Xcm(vec![unpaid(), claim(100), deposit(BOB)]), 5, true);
    assert_eq!(held(&local(ALICE), Location::parent()), 100);
    assert_eq!(Assets::balance(id, &account), 100);
    assert_ok!(PolkadotXcm::claim_assets(
      RuntimeOrigin::signed(ALICE),
      Box::new(xcm::VersionedAssets::from(assets(100))),
      Box::new(xcm::VersionedLocation::from(local(ALICE))),
    ));
    assert_eq!(held(&local(ALICE), Location::parent()), 0);
    assert_parent_backing(id, 0);
    assert_eq!(Assets::balance(id, &ALICE), 100);
    assert_eq!(Assets::balance(id, &BOB), 100);
    assert_eq!(Assets::total_issuance(id), 200);
  });
}

#[test]
fn parent_trap_proof_authenticates_absence_accumulation_partial_claim_and_removal() {
  use frame_support::traits::StorageInfoTrait;
  use sp_core::Blake2Hasher;
  use sp_trie::{LayoutV1, read_trie_value, recorder::Recorder};
  let info = <crate::AllPalletsWithSystem as StorageInfoTrait>::storage_info();
  let trap_info = info
    .iter()
    .find(|info| info.pallet_name == b"PolkadotXcm" && info.storage_name == b"HeldAssetTraps")
    .expect("HeldAssetTraps storage info is declared");
  assert_eq!(trap_info.max_size, None);
  for native in [true, false] {
    let mut ext = new_test_ext();
    let parent = Location::parent();
    let location = if native {
      Location::here()
    } else {
      parent.clone()
    };
    let q = if native {
      crate::EXISTENTIAL_DEPOSIT
    } else {
      100
    };
    let id = ext.execute_with(|| {
      if native {
        let sovereign = LocationToAccountId::convert_location(&parent).unwrap();
        assert_ok!(Balances::transfer_keep_alive(
          RuntimeOrigin::signed(ALICE),
          sovereign.into(),
          3 * q
        ));
      }
      register_relay_asset()
    });
    let assets = xcm::latest::Assets::from((location.clone(), q));
    let claimer = xcm::VersionedLocation::from(parent.clone());
    let asset = xcm::VersionedAssetId::from(AssetId(location));
    let trap_key = pallet_xcm::HeldAssetTraps::<Runtime>::hashed_key_for(&claimer, &asset);
    // Prefix and two Blake2_128Concat keys. The amount is stored as u128.
    assert_eq!(
      trap_key.len(),
      32 + 2 * 16 + claimer.encoded_size() + asset.encoded_size()
    );
    for (nonce, before, after) in [(1, 0, q), (2, q, 2 * q), (3, 2 * q, q), (4, q, 0)] {
      ext.commit_all().unwrap();
      let root = *ext.backend.root();
      let recorder = Recorder::<Blake2Hasher>::default();
      ext.execute_with_recorder(recorder.clone(), || {
        let ingress = if native {
          WithdrawAsset(assets.clone())
        } else {
          ReserveAssetDeposited(assets.clone())
        };
        let message = if after > before {
          Xcm(vec![unpaid(), ingress, Trap(0)])
        } else {
          Xcm(vec![
            unpaid(),
            ClaimAsset {
              assets: assets.clone(),
              ticket: Location::here(),
            },
            deposit(BOB),
          ])
        };
        process_parent(message, nonce, after < before);
      });
      ext.execute_with(|| {
        if native {
          assert_native_backing(after);
        } else {
          assert_parent_backing(id, after);
        }
        assert_eq!(
          sp_io::storage::get(&trap_key).map(|v| v.to_vec()),
          (after != 0).then(|| after.encode())
        );
      });
      let db = recorder.to_storage_proof().to_memory_db::<Blake2Hasher>();
      assert_eq!(
        read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &trap_key, None, None).unwrap(),
        (before != 0).then(|| before.encode())
      );
    }
  }
}

#[test]
fn parent_queue_refuses_an_overclaim_without_reverting_prior_reserve_credit() {
  use polkadot_sdk::{
    frame_support::storage::{TransactionOutcome, with_transaction},
    sp_io::{hashing::blake2_256, storage},
  };

  for complete in [false, true] {
    new_test_ext().execute_with(|| {
      let id = register_relay_asset_with_minimum(100);
      let funding = Balance::MAX - 300;
      assert_eq!(Assets::mint_into(id, &ALICE, funding), Ok(funding));
      assert_eq!(Assets::mint_into(id, &BOB, 100), Ok(100));
      trap(100, 1);
      assert_parent_backing(id, 100);
      assert_eq!(Assets::total_issuance(id), Balance::MAX - 100);

      // Accept an independent deposit before this instruction. The subsequent
      // claim may use the full backed amount even with just 99 issuance units free.
      let absent = AccountId::new([77; 32]);
      let payload = VersionedXcm::<RuntimeCall>::from(Xcm(vec![
        unpaid(),
        ReserveAssetDeposited(assets(1)),
        deposit(BOB),
        claim(if complete { 100 } else { 101 }),
        deposit(absent.clone()),
      ]))
      .encode();
      let origin = AggregateMessageOrigin::Parent;
      let limit = crate::configs::MessageQueueServiceWeight::get();
      let check_effects = || {
        assert_eq!(Assets::total_issuance(id), Balance::MAX - 99);
        assert_eq!(Assets::balance(id, &BOB), 101);
        assert_eq!(Assets::balance(id, &ALICE), funding);
        assert_eq!(Assets::balance(id, &absent), if complete { 100 } else { 0 });
        assert_parent_backing(id, if complete { 0 } else { 100 });
        if !complete {
          assert!(System::events().iter().any(|r| matches!(
            &r.event,
            RuntimeEvent::PolkadotXcm(pallet_xcm::Event::ProcessXcmError {
              error: XcmError::UnknownClaim,
              ..
            })
          )));
          assert!(!System::events().iter().any(|r| matches!(
            &r.event,
            RuntimeEvent::PolkadotXcm(
              pallet_xcm::Event::AssetsClaimed { .. } | pallet_xcm::Event::AssetsTrapped { .. }
            )
          )));
        }
      };
      System::reset_events();
      MessageQueue::enqueue_message(payload.as_slice().try_into().unwrap(), origin.clone());
      // Counterfactual: discard the entire processor result, not the queue item.
      let root = storage::root(crate::VERSION.state_version());
      let rollback: Result<(), DispatchError> = with_transaction(|| {
        let mut message_id = blake2_256(&payload);
        let outcome = <Runtime as pallet_message_queue::Config>::MessageProcessor::process_message(
          &payload,
          origin.clone(),
          &mut WeightMeter::with_limit(limit),
          &mut message_id,
        );
        assert_eq!(outcome, Ok(complete));
        check_effects();
        TransactionOutcome::Rollback(Ok(()))
      });
      rollback.unwrap();
      assert_eq!(storage::root(crate::VERSION.state_version()), root);
      assert_parent_backing(id, 100);
      assert_eq!(Assets::balance(id, &BOB), 100);

      assert_processed_once(complete, check_effects);
      if !complete {
        let retry = |delivery| Xcm(vec![unpaid(), claim(100), delivery]);
        // A committed withdrawal followed by a failed delivery must restore the whole credit.
        System::reset_events();
        process_parent(retry(refused_deposit()), 2, false);
        let events = xcm_events();
        assert!(matches!(events.as_slice(), [
            pallet_xcm::Event::AssetsClaimed { hash: claimed, .. },
            pallet_xcm::Event::ProcessXcmError { error: XcmError::FailedToTransactAsset(_), .. },
            pallet_xcm::Event::AssetsTrapped { hash: trapped, .. },
          ] if claimed == trapped));
        assert_parent_backing(id, 100);
        process_parent(retry(deposit(absent.clone())), 3, true);
        process_parent(retry(deposit(absent.clone())), 4, false);
        assert_parent_backing(id, 0);
        assert_eq!(Assets::balance(id, &absent), 100);
        assert_eq!(Assets::balance(id, &BOB), 101);
        assert_eq!(Assets::total_issuance(id), Balance::MAX - 99);
      }
    });
  }
}

#[test]
fn direct_signed_claim_requires_matching_claimer_and_version() {
  check_direct_claim(None);
}

#[test]
fn direct_signed_claim_rolls_back_incomplete_and_delivers_at_full_supply() {
  for room in [99, 0] {
    check_direct_claim(Some(room));
  }
}

fn check_direct_claim(headroom: Option<Balance>) {
  use xcm::IntoVersion;
  crate::tests::common::new_test_ext().execute_with(|| {
    let id = register_relay_asset_with_minimum(100);
    let parent = Location::parent();
    let assets: xcm::latest::Assets = (parent.clone(), 100u128).into();
    let current = xcm::VersionedAssets::from(assets.clone());
    let hash = |origin: Location| {
      polkadot_sdk::sp_core::H256::from(polkadot_sdk::sp_io::hashing::blake2_256(
        &(origin, current.clone()).encode(),
      ))
    };
    let relay = hash(parent.clone());
    let signed = hash(local(ALICE));
    assert_ne!(relay, signed);
    let dispatch = |who, versioned, beneficiary| {
      PolkadotXcm::claim_assets(
        RuntimeOrigin::signed(who),
        Box::new(versioned),
        Box::new(xcm::VersionedLocation::from(local(beneficiary))),
      )
    };
    let claim = |who, versioned| dispatch(who, versioned, BOB);
    let unknown = || {
      DispatchError::from(
        pallet_xcm::Error::<Runtime>::LocalExecutionIncompleteWithError {
          index: 0,
          error: XcmError::UnknownClaim.into(),
        },
      )
    };
    for hinted in [false, true] {
      let mut instructions = vec![
        UnpaidExecution {
          weight_limit: Limited(crate::configs::MessageQueueServiceWeight::get()),
          check_origin: Some(parent.clone()),
        },
        ReserveAssetDeposited(assets.clone()),
      ];
      if hinted {
        instructions.push(SetHints {
          hints: vec![xcm::latest::Hint::AssetClaimer {
            location: local(ALICE),
          }]
          .try_into()
          .unwrap(),
        });
      }
      instructions.push(Trap(0));
      process_parent(Xcm(instructions), 1 + u8::from(hinted), false);
      assert_eq!(held(&parent, parent.clone()), 100);
      assert_eq!(
        held(&local(ALICE), parent.clone()),
        if hinted { 100 } else { 0 }
      );
      assert_eq!(
        Assets::balance(id, crate::configs::fixture_trap_account()),
        if hinted { 200 } else { 100 }
      );
      let before = polkadot_sdk::sp_io::storage::root(crate::VERSION.state_version());
      if !hinted {
        assert_eq!(claim(ALICE, current.clone()), Err(unknown()));
      } else {
        assert_eq!(claim(BOB, current.clone()), Err(unknown()));
        assert_eq!(
          claim(ALICE, current.clone().into_version(4).unwrap()),
          Err(unknown())
        );
      }
      assert_eq!(
        polkadot_sdk::sp_io::storage::root(crate::VERSION.state_version()),
        before
      );
    }
    assert_eq!(Assets::balance(id, &BOB), 0);
    if let Some(room) = headroom {
      let funding = Balance::MAX - 200 - room;
      assert_eq!(Assets::mint_into(id, &ALICE, funding), Ok(funding));
      let native = Balances::total_issuance();
      crate::System::reset_events();
      let before = sp_io::storage::root(crate::VERSION.state_version());
      assert_eq!(
        PolkadotXcm::claim_assets(
          RuntimeOrigin::signed(ALICE),
          Box::new(current.clone()),
          Box::new(xcm::VersionedLocation::from(Location::new(
            0,
            [GeneralIndex(7)]
          ))),
        ),
        Err(
          pallet_xcm::Error::<Runtime>::LocalExecutionIncompleteWithError {
            index: 1,
            error: XcmError::FailedToTransactAsset("").into(),
          }
          .into()
        )
      );
      assert_eq!(sp_io::storage::root(crate::VERSION.state_version()), before);
      assert_eq!(crate::System::event_count(), 0);
      assert_eq!(held(&local(ALICE), parent.clone()), 100);
      assert_ok!(claim(ALICE, current.clone()));
      crate::System::assert_has_event(RuntimeEvent::PolkadotXcm(
        pallet_xcm::Event::AssetsClaimed {
          hash: signed,
          origin: local(ALICE),
          assets: current.clone(),
        },
      ));
      assert_eq!(held(&local(ALICE), parent.clone()), 0);
      assert_parent_backing(id, 100);
      assert_eq!(Assets::balance(id, &ALICE), funding);
      assert_eq!(Assets::balance(id, &BOB), 100);
      assert_eq!(
        crate::pallet_assets::Asset::<Runtime>::get(id)
          .unwrap()
          .supply,
        funding + 200
      );
      assert_eq!(Balances::total_issuance(), native);
      assert_eq!(claim(ALICE, current), Err(unknown()));
      return;
    }
    assert_ok!(claim(ALICE, current.clone()));
    assert_eq!(Assets::balance(id, &BOB), 100);
    assert_eq!(held(&local(ALICE), parent.clone()), 0);
    assert_parent_backing(id, 100);
    assert_eq!(claim(ALICE, current), Err(unknown()));
    assert_eq!(Assets::balance(id, &BOB), 100);
  });
}
