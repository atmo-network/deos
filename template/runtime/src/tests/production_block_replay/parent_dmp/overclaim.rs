//! Separate queue rollback from the committed return of the same due Actor.
use super::*;
use crate::tests::{common::policy_recipient_contract, h1_storage_trace};
use pallet_deos_actors::{
  DeadlineHandles, DeadlineHeaders, DeadlineIndexPages, DeadlineIndexPositions, DeadlinePages,
  ProcessResidence, ServiceNodes, ServiceResidenceKind, WakeupClock, WakeupKey,
};
use polkadot_sdk::{
  cumulus_primitives_core::ParaId,
  frame_support::traits::{EnqueueMessage, ProcessMessage},
  frame_system::Phase,
  pallet_message_queue::{self, ServiceHead},
  polkadot_parachain_primitives::primitives::Sibling,
  sp_keyring::Sr25519Keyring,
  sp_runtime::traits::AccountIdConversion,
  sp_weights::WeightMeter,
};

#[test]
fn parent_first_yield_restores_deadline_before_prepass_return() {
  for preset in crate::genesis_config_presets::preset_names() {
    check_return(&preset);
  }
}

#[test]
#[ignore = "isolated SDK state-event observation; run without concurrent subscribers"]
fn parent_first_yield_initialization_page_attempts() {
  h1_storage_trace::recorded(parent_first_yield_restores_deadline_before_prepass_return);
}

fn check_return(preset: &polkadot_sdk::sp_genesis_builder::PresetId) {
  let end = <Runtime as pallet_deos_actors::Config>::MinWindowLength::get();
  let now = end + 1;
  let due = WakeupKey::Block(now);
  let mut original = (0..34).collect::<Vec<_>>();
  original.swap(31, 32);
  let mut repaired = original[..33].to_vec();
  for (slot, replacement) in [(0, 1), (1, 3), (3, 7), (7, 15), (15, 31), (32, 33)] {
    repaired[slot] = replacement;
  }
  let parent = AggregateMessageOrigin::Parent;
  let peer = ParaId::from(1000u32);
  let sibling = AggregateMessageOrigin::Sibling(peer);
  let alice = Sr25519Keyring::Alice.to_account_id();
  let bob = Sr25519Keyring::Bob.to_account_id();
  let amount = 10_000 * crate::EXISTENTIAL_DEPOSIT;
  let (topic, paid) = paid_sibling_transfer(amount, &bob);
  let paid = VersionedXcm::from(paid).encode();
  // Prepared ready queues, not relay transport or reconstructed history.
  let mut source = externalities_with_bound_code(preset_genesis_storage(&[], preset));
  let (storage, class, actor, identity, handle, wire, balance) = source.execute_with(|| {
    let class = assert_preset_assets(preset);
    System::set_block_number(end);
    prepare_canonical_system_hash_window(end);
    let actor = Actors::next_actor_id();
    for offset in &original {
      assert_ok!(Actors::create_system_actor(
        RuntimeOrigin::root(),
        alice.clone(),
        Mutability::Mutable,
        Some(policy_recipient_contract(end + offset)),
      ));
    }
    let identity = Actors::actor_identity(actor).unwrap();
    let handle = DeadlineHandles::<Runtime>::get(actor).unwrap();
    assert_eq!(handle.key, due);
    assert_eq!(handle.actor.actor_id, actor);
    let backing = VersionedXcm::from(Xcm::<RuntimeCall>(vec![
      unpaid(),
      ReserveAssetDeposited(reserve(100)),
      Trap(0),
    ]))
    .encode();
    assert_eq!(
      <Runtime as pallet_message_queue::Config>::MessageProcessor::process_message(
        &backing,
        parent.clone(),
        &mut WeightMeter::with_limit(crate::configs::MessageQueueServiceWeight::get()),
        &mut polkadot_sdk::sp_io::hashing::blake2_256(&backing),
      ),
      Ok(false)
    );
    assert_parent_backing(class, 100);
    let wire = VersionedXcm::from(Xcm::<RuntimeCall>(vec![
      unpaid(),
      ReserveAssetDeposited(reserve(100)),
      deposit(&identity.sovereign_account),
      ClaimAsset {
        assets: reserve(101),
        ticket: Location::here(),
      },
      ReserveAssetDeposited(reserve(100)),
    ]))
    .encode();
    let sovereign: crate::AccountId = Sibling::from(peer).into_account_truncating();
    assert_ok!(Balances::transfer_keep_alive(
      RuntimeOrigin::signed(alice),
      sovereign.into(),
      2 * amount
    ));
    MessageQueue::enqueue_message(wire.as_slice().try_into().unwrap(), parent.clone());
    MessageQueue::enqueue_message(paid.as_slice().try_into().unwrap(), sibling.clone());
    assert_eq!(ServiceHead::<Runtime>::get(), Some(parent.clone()));
    assert_pending(0, &[&wire]);
    assert_block_index(end, &original);
    (
      current_top_storage(),
      class,
      actor,
      identity,
      handle,
      wire,
      Balances::free_balance(&bob),
    )
  });
  let header = parent_header_for(storage.clone(), &[], end);
  assert_construction_parent_matches_state(&mut source, &header);
  let authored = author_complete_block_after(
    storage,
    &[],
    &header,
    now,
    UserDemand::ActorOnly,
    &Sr25519Keyring::Alice.pair(),
    0,
    &BTreeMap::new(),
  );
  assert_complete_block_replays_natively(&authored, &[]);
  let check = |returned: bool| {
    assert_pending(0, &[&wire]);
    assert_eq!(ServiceHead::<Runtime>::get(), Some(parent.clone()));
    assert_eq!(MessageQueue::footprint(sibling.clone()), Default::default());
    assert!(Balances::free_balance(&bob) > balance);
    assert_parent_backing(class, 100);
    assert_eq!(Assets::total_issuance(class), 100);
    assert_eq!(Assets::balance(class, &identity.sovereign_account), 0);
    assert_eq!(Actors::actor_identity(actor).as_ref(), Some(&identity));
    assert_eq!(
      Actors::sovereign_index(&identity.sovereign_account),
      Some(actor)
    );
    let mut receipts = 0;
    for record in System::events() {
      match record.event {
        RuntimeEvent::MessageQueue(QueueEvent::Processed {
          origin,
          id,
          success,
          ..
        }) => {
          assert_eq!(record.phase, Phase::Initialization);
          assert_eq!(origin, sibling);
          assert_eq!(id.0, topic);
          assert!(success);
          receipts += 1;
        }
        RuntimeEvent::MessageQueue(
          QueueEvent::ProcessingFailed { .. } | QueueEvent::OverweightEnqueued { .. },
        ) => panic!("unexpected queue refusal"),
        RuntimeEvent::Actors(pallet_deos_actors::Event::ActorClosed { actor_id, .. }) => {
          assert_ne!(actor_id, actor)
        }
        _ => (),
      }
    }
    assert_eq!(receipts, 1);
    let process = Actors::actor_processes(actor).unwrap();
    assert_eq!(process.generation, handle.actor.generation);
    if returned {
      assert_block_index(end, &repaired);
      assert!(!DeadlineHandles::<Runtime>::contains_key(actor));
      assert!(!DeadlineHeaders::<Runtime>::contains_key(due));
      assert!(!DeadlinePages::<Runtime>::contains_key(due, handle.page));
      assert!(!DeadlineIndexPositions::<Runtime>::contains_key(due));
      assert_eq!(
        process.residence,
        Some(ProcessResidence::Service(ServiceResidenceKind::Live))
      );
      let node = ServiceNodes::<Runtime>::get(actor).unwrap();
      assert_eq!(node.generation, handle.actor.generation);
      assert_eq!(node.kind, ServiceResidenceKind::Live);
      assert_eq!(node.eligible_from, now + 1);
    } else {
      assert_block_index(end, &original);
      assert_eq!(DeadlineHeaders::<Runtime>::get(due).unwrap().count, 1);
      let page = DeadlinePages::<Runtime>::get(due, handle.page).unwrap();
      assert_eq!(page.entries[usize::from(handle.slot)], Some(handle.actor));
      assert_eq!(
        DeadlineHandles::<Runtime>::get(actor).as_ref(),
        Some(&handle)
      );
      assert_eq!(
        process.residence,
        Some(ProcessResidence::Deadline {
          key: due,
          page: handle.page,
          slot: handle.slot
        })
      );
      assert!(!ServiceNodes::<Runtime>::contains_key(actor));
    }
  };

  replay_return(&authored, check);
}

fn replay_return(authored: &AuthoredBlock, check: impl Fn(bool)) {
  let [context, timestamp, prepass] = authored.block.extrinsics.as_slice() else {
    panic!("expected three inherents")
  };
  assert!(matches!(
    prepass.function,
    RuntimeCall::Actors(pallet_deos_actors::Call::actor_prepass {})
  ));
  let mut ext = externalities_with_bound_code(authored.pre_state.clone());
  let recorder = Recorder::<polkadot_sdk::sp_core::Blake2Hasher>::default();
  ext.register_extension(ProofSizeExt::new(RecordingProofSizeProvider::new(
    recorder.clone(),
  )));
  // Same overlay and Recorder throughout execution; diagnostic reads use the original backend.
  let inspect = |ext: &mut TestExternalities, returned| {
    let before = recorder.estimate_encoded_size();
    ext.execute_with(|| check(returned));
    assert_eq!(recorder.estimate_encoded_size(), before);
  };
  ext.execute_with_recorder(recorder.clone(), || {
    let initialize = || Executive::initialize_block(&authored.block.header);
    if h1_storage_trace::enabled() {
      let key = DeadlineIndexPages::<Runtime>::hashed_key_for(WakeupClock::Block, 1);
      let (_, operations) = h1_storage_trace::key_operations("parent-initialize", &key, initialize);
      assert_eq!(operations.len(), 27);
      for attempt in operations.chunks_exact(9) {
        for (i, (method, bytes, missing)) in attempt.iter().enumerate() {
          assert_eq!(method, if matches!(i, 2 | 7) { "Put" } else { "Get" });
          assert_eq!(*bytes, if i < 2 { 11 } else { 6 });
          assert!(!missing);
        }
      }
    } else {
      initialize();
    }
  });
  inspect(&mut ext, false);
  ext.execute_with_recorder(recorder.clone(), || {
    for xt in [context, timestamp] {
      Executive::apply_extrinsic(xt.clone()).unwrap().unwrap();
    }
  });
  inspect(&mut ext, false);
  ext.execute_with_recorder(recorder.clone(), || {
    Executive::apply_extrinsic(prepass.clone())
      .unwrap()
      .unwrap()
  });
  inspect(&mut ext, true);
  let final_header = ext.execute_with_recorder(recorder.clone(), Executive::finalize_block);
  assert_eq!(final_header, authored.block.header);
  inspect(&mut ext, true);
}
