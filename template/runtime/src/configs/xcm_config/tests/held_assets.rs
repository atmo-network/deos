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

#[test]
fn parent_queue_never_retires_an_unbacked_trap() {
  new_test_ext().execute_with(|| {
    let class = register_relay_asset_with_minimum(100);
    let account = crate::configs::fixture_trap_account();
    let parent = AggregateMessageOrigin::Parent;
    let message = Xcm(vec![unpaid(), ReserveAssetDeposited(assets(99)), Trap(0)]);
    let wire = VersionedXcm::<RuntimeCall>::from(message).encode();
    MessageQueue::enqueue_message(wire.as_slice().try_into().unwrap(), parent.clone());
    let page =
      || pallet_message_queue::Pages::<Runtime>::get(parent.clone(), 0).map(|p| p.encode());
    let initial = page().unwrap();
    let service = || MessageQueue::service_queues(crate::configs::MessageQueueServiceWeight::get());
    for _ in 0..2 {
      let charged = service();
      assert!(charged.all_gte(UnitWeightCost::get().saturating_mul(3) + trap_weight(1)));
      assert_eq!(held(&Location::parent(), Location::parent()), 0);
      assert_eq!(Assets::balance(class, &account), 0);
      assert_eq!(Assets::total_issuance(class), 0);
      assert_eq!(page().as_ref(), Some(&initial));
      assert!(!System::events().iter().any(|r| matches!(
        r.event,
        RuntimeEvent::Assets(AssetEvent::IssuedCredit { .. })
          | RuntimeEvent::PolkadotXcm(pallet_xcm::Event::AssetsTrapFailed { .. })
      )));
    }
    // A real account deposit makes the exact same item serviceable.
    use frame_support::traits::AccountTouch;
    assert_ok!(<Assets as AccountTouch<_, _>>::touch(
      class, &account, &ALICE
    ));
    service();
    assert_eq!(MessageQueue::footprint(parent), Default::default());
    assert_parent_backing(class, 99);
    assert_eq!(Assets::total_issuance(class), 99);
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
    let wire = VersionedXcm::<RuntimeCall>::from(message).encode();
    let parent = AggregateMessageOrigin::Parent;
    MessageQueue::enqueue_message(wire.as_slice().try_into().unwrap(), parent.clone());
    let page =
      || pallet_message_queue::Pages::<Runtime>::get(parent.clone(), 0).map(|p| p.encode());
    let initial = page().unwrap();
    let service = || MessageQueue::service_queues(crate::configs::MessageQueueServiceWeight::get());
    let instructions = UnitWeightCost::get().saturating_mul(5);
    for _ in 0..2 {
      let charged = service();
      assert!(charged.all_gte(instructions));
      assert_eq!(Assets::balance(class, &BOB), 0);
      assert_eq!(Assets::total_issuance(class), funding);
      assert_eq!(page().as_ref(), Some(&initial));
      assert_parent_backing(class, 0);
    }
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
    service();
    assert_eq!(MessageQueue::footprint(parent), Default::default());
    assert_eq!(Assets::balance(class, &BOB), 200);
    assert_eq!(Assets::total_issuance(class), Balance::MAX);
    assert_parent_backing(class, 0);
    service();
    assert_eq!(Assets::balance(class, &BOB), 200);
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

#[test]
fn parent_claim_cannot_sweep_a_second_claimers_subminimum_backing() {
  new_test_ext().execute_with(|| {
    let id = register_relay_asset_with_minimum(100);
    trap(100, 1);
    process_parent(
      Xcm(vec![
        unpaid(),
        ReserveAssetDeposited(assets(1)),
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
    process_parent(
      Xcm(vec![
        unpaid(),
        ReserveAssetDeposited(assets(99)),
        SetHints {
          hints: vec![xcm::latest::Hint::AssetClaimer {
            location: local(ALICE),
          }]
          .try_into()
          .unwrap(),
        },
        Trap(0),
      ]),
      4,
      false,
    );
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
    cumulus_primitives_core::AggregateMessageOrigin,
    frame_support::{
      storage::{TransactionOutcome, with_transaction},
      traits::{EnqueueMessage, ProcessMessage, QueueFootprintQuery, ServiceQueues},
      weights::WeightMeter,
    },
    pallet_message_queue::Event as QueueEvent,
    sp_io::{hashing::blake2_256, storage},
  };

  for complete in [false, true] {
    new_test_ext().execute_with(|| {
        let id = register_relay_asset_with_minimum(100);
        let funding = Balance::MAX - 300;
        assert_eq!(Assets::mint_into(id, &ALICE, funding), Ok(funding));
        assert_eq!(Assets::mint_into(id, &BOB, 100), Ok(100));
        let relay = Location::parent();
        trap(100, 1);
        assert_parent_backing(id, 100);
        assert_eq!(Assets::total_issuance(id), Balance::MAX - 100);

        // Accept an independent deposit before this instruction. The subsequent
        // claim may use the full backed amount even with just 99 issuance units free.
        let absent = AccountId::new([77; 32]);
        let payload = VersionedXcm::<RuntimeCall>::from(Xcm(vec![
          unpaid(), ReserveAssetDeposited(assets(1)), deposit(BOB),
          claim(if complete {100} else {101}), deposit(absent.clone()),
        ])).encode();
        let origin = AggregateMessageOrigin::Parent;
        let limit = crate::configs::MessageQueueServiceWeight::get();
        let check_effects = || {
          assert_eq!(Assets::total_issuance(id), Balance::MAX - 99);
          assert_eq!(Assets::balance(id, &BOB), 101);
          assert_eq!(Assets::balance(id, &ALICE), funding);
          assert_eq!(Assets::balance(id, &absent), if complete {100} else {0});
          assert_parent_backing(id, if complete {0} else {100});
          if !complete {
            assert!(System::events().iter().any(|r| matches!(
              &r.event,
              RuntimeEvent::PolkadotXcm(pallet_xcm::Event::ProcessXcmError {
                error: XcmError::UnknownClaim, ..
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
            &payload, origin.clone(), &mut WeightMeter::with_limit(limit), &mut message_id,
          );
          assert_eq!(outcome, Ok(complete));
          check_effects();
          TransactionOutcome::Rollback(Ok(()))
        });
        rollback.unwrap();
        assert_eq!(storage::root(crate::VERSION.state_version()), root);
        assert_parent_backing(id, 100);
        assert_eq!(Assets::balance(id, &BOB), 100);

        MessageQueue::service_queues(limit);
        check_effects();
        assert_eq!(MessageQueue::footprint(origin), Default::default());
        assert!(System::events().iter().any(|r| matches!(
          &r.event,
          RuntimeEvent::MessageQueue(QueueEvent::Processed { origin: AggregateMessageOrigin::Parent, success, .. })
          if *success == complete
        )));
        if !complete {
          let retry = |delivery| Xcm(vec![
            UnpaidExecution { weight_limit: Unlimited, check_origin: Some(relay.clone()) },
            ClaimAsset { assets: assets(100), ticket: Location::here() },
            delivery,
          ]);
          // A committed withdrawal followed by a failed delivery must restore the whole credit.
          System::reset_events();
          process_parent(retry(DepositAsset {
            assets: AllCounted(1).into(),
            beneficiary: Location::new(0, [GeneralIndex(7)]),
          }), 2, false);
          let events: Vec<_> = System::events().into_iter().filter_map(|r| match r.event {
            RuntimeEvent::PolkadotXcm(event) => Some(event),
            _ => None,
          }).collect();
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
