use super::*;
use crate::{
  ActorContractHeads, ActorContractTailChunks, ActorControlLocators, ActorProcesses,
  ActorRunStateStore, ActorSemanticState, ActorSemanticStates, ActorUnsignaledControlCells,
  DeadlineHandles,
};

#[test]
fn close_dormant_committed_root_proof_preserves_event_prefix_without_old_payload() {
  use polkadot_sdk::{
    sp_core::{Blake2Hasher, H256},
    sp_runtime::StateVersion,
    sp_trie::{LayoutV1, delta_trie_root, recorder::Recorder},
  };
  use std::collections::{BTreeMap, BTreeSet};

  fn snapshot() -> BTreeMap<Vec<u8>, Vec<u8>> {
    let mut pairs = BTreeMap::new();
    let mut cursor = Vec::new();
    while let Some(key) = polkadot_sdk::sp_io::storage::next_key(&cursor) {
      let value = polkadot_sdk::sp_io::storage::get(&key).unwrap().to_vec();
      assert!(pairs.insert(key.clone(), value).is_none());
      cursor = key;
    }
    pairs
  }

  for system in [false, true] {
    let mut ext = new_test_ext();
    let (actor_id, identity) = ext.execute_with(|| {
      System::set_block_number(1);
      let actor_id = Actors::next_actor_id();
      if system {
        assert_ok!(Actors::create_system_actor(
          RuntimeOrigin::root(),
          ALICE,
          Mutability::Mutable,
          None,
        ));
      } else {
        assert_ok!(Actors::create_user_actor(
          RuntimeOrigin::signed(ALICE),
          Mutability::Mutable,
          None,
        ));
      }
      for _ in 0..70 {
        assert_ok!(System::remark_with_event(
          RuntimeOrigin::signed(BOB),
          vec![1]
        ));
      }
      (
        actor_id,
        crate::ActorIdentities::<Test>::get(actor_id).unwrap(),
      )
    });
    ext.commit_all().unwrap();
    let (pre_state, pre_root) = ext.execute_with(|| {
      (
        snapshot(),
        H256::from_slice(&polkadot_sdk::sp_io::storage::root(StateVersion::V1)),
      )
    });
    let events_key = polkadot_sdk::frame_support::storage::storage_prefix(b"System", b"Events");
    let old_events = pre_state.get(&events_key.to_vec()).unwrap();
    assert!(old_events.len() > 33);
    ext.execute_with(|| {
      // Executive resets old events before initialization. This native prefix is not a full block.
      System::reset_events();
      System::set_block_number(2);
      for _ in 0..63 {
        assert_ok!(System::remark_with_event(
          RuntimeOrigin::signed(BOB),
          vec![2]
        ));
      }
      assert_eq!(System::event_count(), 63);
    });
    let recorder = Recorder::<Blake2Hasher>::default();
    let (post_root, read_keys) = ext.execute_with_recorder(recorder.clone(), || {
      assert_ok!(Actors::close_actor(RuntimeOrigin::signed(ALICE), actor_id));
      let read_keys = recorder
        .recorded_keys()
        .into_values()
        .flat_map(|keys| keys.into_keys().map(|key| key.as_ref().to_vec()))
        .collect::<BTreeSet<_>>();
      (
        H256::from_slice(&polkadot_sdk::sp_io::storage::root(StateVersion::V1)),
        read_keys,
      )
    });
    let semantic_key = ActorSemanticStates::<Test>::hashed_key_for(actor_id);
    let actor_namespace = &semantic_key[..16];
    let package_reads = read_keys
      .into_iter()
      .filter(|key| key.starts_with(actor_namespace))
      .collect::<BTreeSet<_>>();
    let class_key = match identity.actor_class {
      ActorClass::User { .. } => crate::OwnerSlotBitmaps::<Test>::hashed_key_for(identity.owner),
      ActorClass::System { sovereign_id } => {
        crate::SystemSovereigns::<Test>::hashed_key_for(sovereign_id)
      }
    };
    let expected_package_reads = BTreeSet::from([
      semantic_key,
      crate::ActorIdentities::<Test>::hashed_key_for(actor_id),
      crate::ActorIdentityCount::<Test>::hashed_key().to_vec(),
      crate::SovereignIndex::<Test>::hashed_key_for(identity.sovereign_account),
      crate::ActorStateHolds::<Test>::hashed_key_for(actor_id),
      ActorContractHeads::<Test>::hashed_key_for(actor_id),
      ActorRunStateStore::<Test>::hashed_key_for(actor_id),
      ActorProcesses::<Test>::hashed_key_for(actor_id),
      ActorControlLocators::<Test>::hashed_key_for(actor_id),
      ActorUnsignaledControlCells::<Test>::hashed_key_for(actor_id),
      crate::GlobalCircuitBreaker::<Test>::hashed_key().to_vec(),
      class_key,
    ]);
    assert_eq!(expected_package_reads.len(), 12);
    assert_eq!(package_reads, expected_package_reads);
    let proof = recorder.to_storage_proof();
    assert!(proof.iter_nodes().all(|node| node != old_events));
    let post_state = ext.execute_with(|| {
      assert_eq!(Actors::actor_identity_count(), 0);
      let events = System::events();
      assert!(events.len() >= 64);
      assert!(events[..63].iter().all(|record| matches!(
        record.event,
        RuntimeEvent::System(polkadot_sdk::frame_system::Event::Remarked { .. })
      )));
      assert!(matches!(
        events.last().unwrap().event,
        RuntimeEvent::Actors(Event::ActorClosed { actor_id: closed, .. }) if closed == actor_id
      ));
      snapshot()
    });
    let keys = pre_state
      .keys()
      .chain(post_state.keys())
      .collect::<BTreeSet<_>>();
    let delta = keys
      .into_iter()
      .filter(|key| pre_state.get(*key) != post_state.get(*key))
      .map(|key| (key.clone(), post_state.get(key).cloned()))
      .collect::<Vec<_>>();
    assert!(!delta.is_empty());
    assert_ne!(pre_root, post_root);
    let mut proof_database = proof.into_memory_db::<Blake2Hasher>();
    assert_eq!(
      delta_trie_root::<LayoutV1<Blake2Hasher>, _, _, _, _, _>(
        &mut proof_database,
        pre_root,
        delta,
        None,
        None,
      )
      .unwrap(),
      post_root,
    );
  }
}

#[test]
fn service_removal_committed_root_proof_has_exact_three_node_inventory() {
  use polkadot_sdk::{
    frame_support::storage::{TransactionOutcome, with_transaction},
    sp_core::{Blake2Hasher, H256},
    sp_runtime::{DispatchError, StateVersion},
    sp_trie::{LayoutV1, delta_trie_root, recorder::Recorder},
  };
  use std::collections::{BTreeMap, BTreeSet};

  for system in [false, true] {
    let mut ext = new_test_ext();
    let actor = ext.execute_with(|| {
      System::set_block_number(1);
      let mut actors = Vec::new();
      for _ in 0..3 {
        let actor_id = if system {
          create_system_with(ALICE, manual_schedule(), None, inert_contract_steps())
        } else {
          create_user_with(
            ALICE,
            Mutability::Mutable,
            manual_schedule(),
            None,
            inert_contract_steps(),
          )
        };
        assert_ok!(Actors::manual_trigger(
          if system {
            RuntimeOrigin::root()
          } else {
            RuntimeOrigin::signed(ALICE)
          },
          actor_id,
        ));
        actors.push(actor_id);
      }
      Actors::load_actor_ref(actors[0]).unwrap()
    });
    ext.commit_all().unwrap();
    let (node, expected_reads, before, pre_root) = ext.execute_with(|| {
      let node = crate::ServiceNodes::<Test>::get(actor.actor_id).unwrap();
      assert_ne!(node.previous.actor_id, node.next.actor_id);
      assert_ne!(node.previous.actor_id, actor.actor_id);
      assert_ne!(node.next.actor_id, actor.actor_id);
      let mutation_keys = BTreeSet::from([
        crate::ServiceNodes::<Test>::hashed_key_for(actor.actor_id),
        crate::ServiceNodes::<Test>::hashed_key_for(node.previous.actor_id),
        crate::ServiceNodes::<Test>::hashed_key_for(node.next.actor_id),
        crate::ServiceHeader::<Test>::hashed_key().to_vec(),
      ]);
      let mut expected_reads = mutation_keys.clone();
      expected_reads.extend([
        ActorControlLocators::<Test>::hashed_key_for(actor.actor_id),
        ActorUnsignaledControlCells::<Test>::hashed_key_for(actor.actor_id),
        ActorProcesses::<Test>::hashed_key_for(actor.actor_id),
      ]);
      let before = mutation_keys
        .into_iter()
        .map(|key| {
          let value = polkadot_sdk::sp_io::storage::get(&key).map(|value| value.to_vec());
          (key, value)
        })
        .collect::<BTreeMap<_, _>>();
      (
        node,
        expected_reads,
        before,
        H256::from_slice(&polkadot_sdk::sp_io::storage::root(StateVersion::V1)),
      )
    });
    let recorder = Recorder::<Blake2Hasher>::default();
    let (read_keys, post_root) = ext.execute_with_recorder(recorder.clone(), || {
      let removed = with_transaction(|| {
        TransactionOutcome::Commit(
          Actors::remove_service_member(actor)
            .map_err(|_| DispatchError::Other("Service removal failed")),
        )
      })
      .unwrap();
      assert_eq!(removed, node);
      let read_keys = recorder
        .recorded_keys()
        .into_values()
        .flat_map(|keys| keys.into_keys().map(|key| key.as_ref().to_vec()))
        .collect::<BTreeSet<_>>();
      (
        read_keys,
        H256::from_slice(&polkadot_sdk::sp_io::storage::root(StateVersion::V1)),
      )
    });
    let actor_namespace = &ActorSemanticStates::<Test>::hashed_key_for(actor.actor_id)[..16];
    let package_reads = read_keys
      .into_iter()
      .filter(|key| key.starts_with(actor_namespace))
      .collect::<BTreeSet<_>>();
    assert_eq!(expected_reads.len(), 7);
    assert_eq!(package_reads, expected_reads);
    let delta = ext.execute_with(|| {
      assert!(!crate::ServiceNodes::<Test>::contains_key(actor.actor_id));
      assert_eq!(
        crate::ServiceNodes::<Test>::get(node.previous.actor_id)
          .unwrap()
          .next,
        node.next,
      );
      assert_eq!(
        crate::ServiceNodes::<Test>::get(node.next.actor_id)
          .unwrap()
          .previous,
        node.previous,
      );
      assert!(ActorProcesses::<Test>::contains_key(actor.actor_id));
      before
        .into_iter()
        .filter_map(|(key, old)| {
          let new = polkadot_sdk::sp_io::storage::get(&key).map(|value| value.to_vec());
          (new != old).then_some((key, new))
        })
        .collect::<Vec<_>>()
    });
    assert_eq!(delta.len(), 4);
    let mut proof_database = recorder.to_storage_proof().into_memory_db::<Blake2Hasher>();
    assert_eq!(
      delta_trie_root::<LayoutV1<Blake2Hasher>, _, _, _, _, _>(
        &mut proof_database,
        pre_root,
        delta,
        None,
        None,
      )
      .unwrap(),
      post_root,
    );
  }
}

#[test]
fn unfunded_policy_is_authored_and_wait_admission_fails_before_effects() {
  for system in [false, true] {
    new_test_ext().execute_with(|| {
      System::set_block_number(1);
      let steps = inert_contract_steps();
      prefund_active_user_creation(ALICE, &steps);
      let contract = user_active_contract(manual_schedule(), None, steps.clone()).unwrap();
      assert_eq!(contract.on_unfunded, crate::OnUnfunded::Close);
      assert_eq!(crate::OnUnfunded::Close.encode(), vec![0]);
      assert_eq!(crate::OnUnfunded::AwaitFunding.encode(), vec![1]);
      let mut waiting = contract.clone();
      waiting.on_unfunded = crate::OnUnfunded::AwaitFunding;
      assert_ne!(
        waiting.semantic_contract_id(),
        contract.semantic_contract_id()
      );
      assert_eq!(waiting.body_commitment(), contract.body_commitment());
      assert!(Actors::build_admission_certificate(&waiting).is_none());
      let expected: polkadot_sdk::sp_runtime::DispatchError = if system {
        Error::<Test>::AwaitFundingNotAllowedForSystemActor
      } else {
        Error::<Test>::AwaitFundingUnavailable
      }
      .into();
      let root = || polkadot_sdk::sp_io::storage::root(polkadot_sdk::sp_runtime::StateVersion::V1);
      let before = root();
      let result = if system {
        Actors::create_system_actor(
          RuntimeOrigin::root(),
          ALICE,
          Mutability::Mutable,
          Some(waiting.clone()),
        )
      } else {
        Actors::create_user_actor(
          RuntimeOrigin::signed(ALICE),
          Mutability::Mutable,
          Some(waiting.clone()),
        )
      };
      assert_eq!(result, Err(expected));
      assert_eq!(root(), before);

      let actor_id = if system {
        create_system_with(ALICE, manual_schedule(), None, steps)
      } else {
        create_user_with(ALICE, Mutability::Mutable, manual_schedule(), None, steps)
      };
      let state = Actors::active_actor_state(actor_id).unwrap();
      assert_eq!(state.contract.on_unfunded, crate::OnUnfunded::Close);
      assert_eq!(
        Actors::active_actor_view(actor_id).unwrap().on_unfunded,
        crate::OnUnfunded::Close
      );
      let before = root();
      assert_eq!(
        Actors::update_contract(RuntimeOrigin::signed(ALICE), actor_id, waiting.clone()),
        Err(expected)
      );
      assert_eq!(root(), before);
      let origin = if system {
        RuntimeOrigin::root()
      } else {
        RuntimeOrigin::signed(ALICE)
      };
      assert_ok!(Actors::deactivate_actor(origin.clone(), actor_id));
      let before = root();
      assert_eq!(
        Actors::activate_actor(origin, actor_id, waiting),
        Err(expected)
      );
      assert_eq!(root(), before);
      #[cfg(feature = "try-runtime")]
      Actors::do_try_state().expect("unsupported financial policy preserves all admitted state");
    });
  }
}

#[test]
fn close_when_contract_boundary_binds_authorship_and_refuses_unavailable_authority() {
  for system in [false, true] {
    new_test_ext().execute_with(|| {
      System::set_block_number(1);
      let steps = inert_contract_steps();
      prefund_active_user_creation(ALICE, &steps);
      let contract = user_active_contract(manual_schedule(), None, steps.clone()).unwrap();
      let mut policy = contract.clone();
      policy.close_when = Some(close_when_action_and_normal_cycle());
      assert_ne!(
        policy.semantic_contract_id(),
        contract.semantic_contract_id()
      );
      assert_eq!(policy.body_commitment(), contract.body_commitment());
      assert!(policy.close_when.as_ref().unwrap().validate().is_ok());
      // The shipped contract makes the policy-bearing Close owner a required compiled binding, so
      // an unavailable authority surfaces as certificate coverage rather than an absent port.
      crate::mock::set_prepared_behavior_lifecycle_weight(false);
      assert!(
        !Actors::close_control_weight_for_contract(&policy)
          .unwrap()
          .all_lte(
            <<Test as crate::Config>::AdmissionCertificateAuthority as crate::AdmissionCertificateAuthorityProvider>::current()
              .unwrap()
              .maximum_lifecycle_weight
          )
      );
      let root = || polkadot_sdk::sp_io::storage::root(polkadot_sdk::sp_runtime::StateVersion::V1);
      let before = root();
      let result = if system {
        Actors::create_system_actor(
          RuntimeOrigin::root(),
          ALICE,
          Mutability::Mutable,
          Some(policy.clone()),
        )
      } else {
        Actors::create_user_actor(
          RuntimeOrigin::signed(ALICE),
          Mutability::Mutable,
          Some(policy.clone()),
        )
      };
      assert_eq!(result, Err(Error::<Test>::BehaviorPolicyUnavailable.into()));
      assert_eq!(root(), before);
      let actor_id = if system {
        create_system_with(ALICE, manual_schedule(), None, steps)
      } else {
        create_user_with(ALICE, Mutability::Mutable, manual_schedule(), None, steps)
      };
      assert!(!Actors::active_actor_view(actor_id).unwrap().has_close_when);
      let before = root();
      assert_eq!(
        Actors::update_contract(RuntimeOrigin::signed(ALICE), actor_id, policy.clone()),
        Err(Error::<Test>::BehaviorPolicyUnavailable.into())
      );
      assert_eq!(root(), before);
      let origin = if system {
        RuntimeOrigin::root()
      } else {
        RuntimeOrigin::signed(ALICE)
      };
      assert_ok!(Actors::deactivate_actor(origin.clone(), actor_id));
      // Respect the control-mutation cooldown so this case validates the authority refusal rather
      // than the rate limiter that would otherwise fire first.
      System::set_block_number(2);
      let before = root();
      assert_eq!(
        Actors::activate_actor(origin, actor_id, policy),
        Err(Error::<Test>::BehaviorPolicyUnavailable.into())
      );
      assert_eq!(root(), before);
      #[cfg(feature = "try-runtime")]
      Actors::do_try_state().expect("unavailable behavior policy cannot acquire live authority");
    });
  }
}

#[test]
fn trigger_grammar_is_single_source_and_non_nested() {
  let manual = RuntimeTrigger::manual();
  let address = RuntimeTrigger::address_event(SourceFilter::OwnerOnly, AssetFilter::Any);
  let at_time = RuntimeTrigger::at_time(10);
  let cadence = RuntimeTrigger::cadenced(10);

  assert_eq!(manual.encode(), vec![0]);
  assert!(manual.manual_source_enabled());
  assert!(!cadence.manual_source_enabled());

  assert_eq!(address.encode()[0], 1);
  assert_eq!(at_time.encode()[0], 2);
  assert_eq!(cadence.encode()[0], 3);

  assert!(TriggerRuntimeState::Stateless.is_compatible_with(&manual));
  assert!(TriggerRuntimeState::Stateless.is_compatible_with(&address));
  assert!(
    TriggerRuntimeState::AtTime {
      anchor_tick: None,
      consumed: false,
    }
    .is_compatible_with(&at_time)
  );
  assert!(TriggerRuntimeState::Cadenced { anchor_tick: None }.is_compatible_with(&cadence));
  assert!(!TriggerRuntimeState::Stateless.is_compatible_with(&at_time));
  assert!(!TriggerRuntimeState::Cadenced { anchor_tick: None }.is_compatible_with(&manual));

  for trigger in [manual, address, at_time, cadence] {
    assert!(trigger.has_canonical_filters());
    let encoded = trigger.encode();
    assert!(encoded.len() <= RuntimeTrigger::max_encoded_len());
    assert_eq!(RuntimeTrigger::decode(&mut &encoded[..]), Ok(trigger));
  }

  let non_canonical_filter = RuntimeTrigger::address_event(
    SourceFilter::Whitelist(BoundedVec::try_from(vec![2, 1]).expect("within whitelist bound")),
    AssetFilter::Any,
  );
  assert!(!non_canonical_filter.has_canonical_filters());
}

#[test]
fn latched_contract_replacement_preserves_temporal_trigger_authority() {
  for zero_step in [false, true] {
    new_test_ext().execute_with(|| {
      frame_system::Pallet::<Test>::set_block_number(1);
      let actor_id = create_system_with(
        ALICE,
        manual_schedule(),
        None,
        if zero_step {
          Default::default()
        } else {
          contract_steps_with_step(make_step(Task::StopCycle))
        },
      );
      assert_eq!(Actors::load_actor_ref(actor_id).unwrap().generation, 1);
      assert_ok!(Actors::manual_trigger(RuntimeOrigin::root(), actor_id));
      frame_system::Pallet::<Test>::set_block_number(2);
      let mut replacement = Actors::actor_contract(actor_id).expect("admitted Contract");
      replacement.trigger = RuntimeTrigger::at_time(10);
      assert_ok!(Actors::update_contract(
        RuntimeOrigin::root(),
        actor_id,
        replacement
      ));
      assert_eq!(Actors::load_actor_ref(actor_id).unwrap().generation, 2);
      assert!(Actors::actor_hot(actor_id).unwrap().pending_signal);
      run_next_idle(Weight::MAX);
      let hot = Actors::actor_hot(actor_id).expect("persistent Actor survives Opening");
      assert!(
        matches!(
          hot.trigger_runtime_state,
          TriggerRuntimeState::AtTime { consumed: true, .. }
        ),
        "Opening consumes AtTime even when replacement preserves another family's latch: {hot:?}",
      );
      assert!(!hot.pending_signal);
      assert!(hot.trigger_wakeup_pointer.is_none());
      assert_eq!(hot.cycle_state, CycleState::Idle);
      assert_eq!(Actors::active_actor_view(actor_id).unwrap().cycle_nonce, 1);
      #[cfg(feature = "try-runtime")]
      Actors::do_try_state().expect("ordinary replacement and Opening preserve temporal authority");
    });
  }
}

#[test]
fn active_trigger_replacement_matrix_preserves_one_canonical_family() {
  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    let triggers = [
      RuntimeTrigger::manual(),
      RuntimeTrigger::address_event(SourceFilter::OwnerOnly, AssetFilter::Any),
      RuntimeTrigger::at_time(10),
      RuntimeTrigger::cadenced(10),
    ];
    let mut actor_id = 0;
    for old_trigger in &triggers {
      for new_trigger in &triggers {
        let create_block = actor_id * 2 + 1;
        frame_system::Pallet::<Test>::set_block_number(create_block);
        let current_id = create_system_with(
          10_000 + actor_id,
          Schedule {
            trigger: old_trigger.clone(),
            cooldown_blocks: 0,
          },
          None,
          contract_steps_with_step(make_step(Task::StopCycle)),
        );
        frame_system::Pallet::<Test>::set_block_number(create_block + 1);
        let replacement = update_contract_partial!(
          RuntimeOrigin::root(),
          current_id,
          Schedule {
            trigger: new_trigger.clone(),
            cooldown_blocks: 0,
          },
          None,
        );
        assert!(
          replacement.is_ok(),
          "trigger replacement failed: old={old_trigger:?}, new={new_trigger:?}, result={replacement:?}"
        );
        let contract = Actors::load_actor_contract(current_id).expect("active Actor Contract");
        let hot = Actors::actor_hot(current_id).expect("active Actor hot state");
        assert_eq!(&contract.trigger, new_trigger);
        assert!(
          hot
            .trigger_runtime_state
            .is_compatible_with(&contract.trigger)
        );
        assert_eq!(
          crate::TriggerDeadlineHandles::<Test>::contains_key(current_id),
          matches!(new_trigger, Trigger::AtTime { .. } | Trigger::Cadenced { .. })
        );
        actor_id += 1;
      }
    }
  });
}

#[test]
fn late_trigger_transition_failure_rolls_back_canonical_and_derived_state() {
  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    let actor_id = create_system_with(
      ALICE,
      Schedule {
        trigger: RuntimeTrigger::at_time(10),
        cooldown_blocks: 0,
      },
      None,
      contract_steps_with_step(make_step(Task::StopCycle)),
    );
    frame_system::Pallet::<Test>::set_block_number(2);
    let root_before = polkadot_sdk::sp_io::storage::root(StateVersion::V1);
    set_fail_create_checkpoint(true);
    assert_noop!(
      update_contract_partial!(
        RuntimeOrigin::root(),
        actor_id,
        Schedule {
          trigger: RuntimeTrigger::address_event(SourceFilter::OwnerOnly, AssetFilter::Any),
          cooldown_blocks: 0,
        },
        None,
      ),
      DispatchError::Other("AtomicityCreateCheckpointFailed")
    );
    assert_eq!(
      polkadot_sdk::sp_io::storage::root(StateVersion::V1),
      root_before
    );
    let contract = Actors::load_actor_contract(actor_id).expect("active Actor Contract");
    let hot = Actors::actor_hot(actor_id).expect("active Actor hot state");
    assert!(matches!(contract.trigger, Trigger::AtTime { .. }));
    assert!(matches!(
      hot.trigger_runtime_state,
      TriggerRuntimeState::AtTime { .. }
    ));
    assert!(crate::TriggerDeadlineHandles::<Test>::contains_key(
      actor_id
    ));
  });
}

#[test]
fn already_live_map_error_fails_closed_without_panicking() {
  new_test_ext().execute_with(|| {
    assert_eq!(
      Actors::placement_error(crate::EnqueueOutcome::AlreadyLive),
      Error::<Test>::QueueCapacityUnavailable.into()
    );
  });
}

#[test]
fn system_creation_accepts_absent_contract() {
  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    assert_ok!(Actors::create_system_actor(
      RuntimeOrigin::root(),
      ALICE,
      Mutability::Mutable,
      None,
    ));
    let identity = Actors::actor_identity(0).expect("dormant identity exists");
    assert_eq!(identity.actor_class, ActorClass::System { sovereign_id: 0 });
    assert!(Actors::active_actor_view(0).is_none());
    assert_eq!(Actors::actor_identity_count(), 1);
    assert_eq!(Actors::active_actor_count(), 0);
  });
}

#[test]
fn exact_slot_user_creation_accepts_absent_contract() {
  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    let owner_slot = 2;
    assert_ok!(Actors::create_user_actor_at_slot(
      RuntimeOrigin::signed(ALICE),
      owner_slot,
      Mutability::Mutable,
      None,
    ));
    let identity = Actors::actor_identity(0).expect("dormant identity exists");
    assert_eq!(identity.actor_class, ActorClass::User { owner_slot });
    assert!(Actors::active_actor_view(0).is_none());
    assert_eq!(Actors::actor_identity_count(), 1);
    assert_eq!(Actors::active_actor_count(), 0);
  });
}

#[test]
fn user_lifecycle_reconciles_exact_state_hold_and_preserves_exact_slot_custody() {
  use polkadot_sdk::frame_support::traits::fungible::InspectHold;

  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    let owner_slot = 7;
    assert_ok!(Actors::create_user_actor_at_slot(
      RuntimeOrigin::signed(ALICE),
      owner_slot,
      Mutability::Mutable,
      None,
    ));
    let actor_id = NextActorId::<Test>::get().saturating_sub(1);
    let sovereign = Actors::actor_identity(actor_id)
      .expect("dormant User identity exists")
      .sovereign_account;
    let reason: RuntimeHoldReason = crate::HoldReason::ActorState.into();
    let total = |record: &crate::ActorStateHoldRecordOf<Test>| {
      let breakdown = record.breakdown;
      breakdown
        .identity
        .saturating_add(breakdown.contract_head)
        .saturating_add(breakdown.contract_body)
        .saturating_add(breakdown.detector)
        .saturating_add(breakdown.run)
    };
    let dormant_hold = crate::ActorStateHolds::<Test>::get(actor_id)
      .expect("dormant User identity owns its retained-state hold");
    assert_eq!(dormant_hold.owner, ALICE);
    assert_ne!(dormant_hold.breakdown.identity, 0);
    assert_eq!(dormant_hold.breakdown.contract_head, 0);
    assert_eq!(dormant_hold.breakdown.contract_body, 0);
    assert_eq!(dormant_hold.breakdown.detector, 0);
    assert_eq!(dormant_hold.breakdown.run, 0);
    assert_eq!(
      Balances::balance_on_hold(&reason, &ALICE),
      total(&dormant_hold)
    );

    let inert_step = inert_contract_steps()[0].clone();
    let steps = BoundedVec::try_from(vec![inert_step; 8]).expect("eight Steps fit");
    let contract =
      user_active_contract(manual_schedule(), None, steps).expect("active User Contract is valid");
    frame_system::Pallet::<Test>::set_block_number(2);
    assert_ok!(Actors::activate_actor(
      RuntimeOrigin::signed(ALICE),
      actor_id,
      contract.clone(),
    ));
    fund_native(actor_id, 1_000);
    let custody = native_balance(&sovereign);
    let active_hold = crate::ActorStateHolds::<Test>::get(actor_id)
      .expect("active User geometry owns its complete hold");
    assert_eq!(active_hold.owner, ALICE);
    assert_ne!(active_hold.breakdown.contract_head, 0);
    assert_ne!(active_hold.breakdown.contract_body, 0);
    assert_eq!(active_hold.breakdown.detector, 0);
    assert_ne!(active_hold.breakdown.run, 0);
    assert!(total(&active_hold) > total(&dormant_hold));
    assert_eq!(
      Balances::balance_on_hold(&reason, &ALICE),
      total(&active_hold)
    );

    frame_system::Pallet::<Test>::set_block_number(3);
    assert_ok!(Actors::deactivate_actor(
      RuntimeOrigin::signed(ALICE),
      actor_id,
    ));
    assert_eq!(
      crate::ActorStateHolds::<Test>::get(actor_id),
      Some(dormant_hold.clone())
    );
    assert_eq!(
      Balances::balance_on_hold(&reason, &ALICE),
      total(&dormant_hold)
    );
    assert_eq!(native_balance(&sovereign), custody);

    frame_system::Pallet::<Test>::set_block_number(4);
    assert_ok!(Actors::activate_actor(
      RuntimeOrigin::signed(ALICE),
      actor_id,
      contract,
    ));
    assert_eq!(
      crate::ActorStateHolds::<Test>::get(actor_id),
      Some(active_hold.clone())
    );
    assert_eq!(
      Balances::balance_on_hold(&reason, &ALICE),
      total(&active_hold)
    );

    frame_system::Pallet::<Test>::set_block_number(5);
    assert_ok!(Actors::close_actor(RuntimeOrigin::signed(ALICE), actor_id,));
    assert!(!crate::ActorStateHolds::<Test>::contains_key(actor_id));
    assert_eq!(Balances::balance_on_hold(&reason, &ALICE), 0);
    assert_eq!(native_balance(&sovereign), custody);

    frame_system::Pallet::<Test>::set_block_number(6);
    let replacement = NextActorId::<Test>::get();
    assert_ok!(Actors::create_user_actor_at_slot(
      RuntimeOrigin::signed(ALICE),
      owner_slot,
      Mutability::Mutable,
      user_active_contract(manual_schedule(), None, inert_contract_steps()),
    ));
    assert_ne!(replacement, actor_id);
    assert_eq!(
      Actors::actor_identity(replacement)
        .expect("replacement User is active")
        .sovereign_account,
      sovereign,
    );
    assert!(crate::ActorStateHolds::<Test>::contains_key(replacement));
    assert_eq!(native_balance(&sovereign), custody);
    #[cfg(feature = "try-runtime")]
    assert_ok!(Actors::do_try_state());
  });
}

#[test]
fn user_close_reclaims_park_and_pending_without_custody_or_hold_leak() {
  use polkadot_sdk::frame_support::traits::fungible::InspectHold;

  #[derive(Clone, Copy)]
  enum Residence {
    Parked,
    Pending,
  }

  for residence in [Residence::Parked, Residence::Pending] {
    new_test_ext().execute_with(|| {
      frame_system::Pallet::<Test>::set_block_number(1);
      let steps = match residence {
        Residence::Parked => contract_steps_with_step(make_step(Task::StopCycle)),
        Residence::Pending => inert_contract_steps(),
      };
      let actor_id = create_user_with(ALICE, Mutability::Mutable, manual_schedule(), None, steps);
      if matches!(residence, Residence::Parked) {
        let mut contract = Actors::load_actor_contract(actor_id).expect("User Contract exists");
        contract.parked_balance_activation = Some(
          crate::ParkedBalanceActivationOf::<Test>::try_from_rules(vec![
            crate::ParkedBalanceRule {
              asset: TestAsset::Native,
              authored_min_delta: 100,
            },
          ])
          .expect("Parked Balance activation is valid"),
        );
        assert_ok!(Actors::update_contract(
          RuntimeOrigin::signed(ALICE),
          actor_id,
          contract,
        ));
      }
      fund_native(actor_id, 1_000_000_000_000_000_000);
      let sovereign = sovereign_account(actor_id);
      assert_ok!(Actors::manual_trigger(
        RuntimeOrigin::signed(ALICE),
        actor_id,
      ));
      match residence {
        Residence::Parked => {
          run_next_idle(Weight::MAX);
          assert!(matches!(
            ActorProcesses::<Test>::get(actor_id).and_then(|process| process.residence),
            Some(crate::ProcessResidence::Parked(_)),
          ));
          assert!(crate::ParkedBalanceEpisodes::<Test>::contains_key(actor_id));
          assert!(crate::PendingCheckOwners::<Test>::contains_key(actor_id));
          assert!(DeadlineHandles::<Test>::contains_key(actor_id));
        }
        Residence::Pending => {
          assert!(matches!(
            ActorProcesses::<Test>::get(actor_id).and_then(|process| process.residence),
            Some(crate::ProcessResidence::Service(
              crate::ServiceResidenceKind::Pending
            )),
          ));
          assert!(crate::ServiceNodes::<Test>::contains_key(actor_id));
        }
      }
      assert!(crate::ActorStateHolds::<Test>::contains_key(actor_id));
      let custody = native_balance(&sovereign);
      frame_system::Pallet::<Test>::set_block_number(
        frame_system::Pallet::<Test>::block_number().saturating_add(1),
      );
      assert_ok!(Actors::close_actor(RuntimeOrigin::signed(ALICE), actor_id,));
      assert!(!ActorSemanticStates::<Test>::contains_key(actor_id));
      assert!(!ActorProcesses::<Test>::contains_key(actor_id));
      assert!(!crate::ServiceNodes::<Test>::contains_key(actor_id));
      assert!(!crate::ParkedBalanceEpisodes::<Test>::contains_key(
        actor_id
      ));
      assert!(!crate::PendingCheckOwners::<Test>::contains_key(actor_id));
      assert!(!DeadlineHandles::<Test>::contains_key(actor_id));
      assert!(!crate::ActorStateHolds::<Test>::contains_key(actor_id));
      let reason: RuntimeHoldReason = crate::HoldReason::ActorState.into();
      assert_eq!(Balances::balance_on_hold(&reason, &ALICE), 0);
      assert_eq!(native_balance(&sovereign), custody);
      #[cfg(feature = "try-runtime")]
      assert_ok!(Actors::do_try_state());
    });
  }
}

#[test]
fn deactivation_removes_active_epoch_and_all_contract_fragments_without_orphans() {
  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    let inert_step = inert_contract_steps()[0].clone();
    let contract_steps = BoundedVec::try_from(vec![inert_step; 8]).expect("eight Steps fit");
    let user_id = create_user_with(
      ALICE,
      Mutability::Mutable,
      manual_schedule(),
      None,
      contract_steps.clone(),
    );
    let system_id = create_system_with(ALICE, manual_schedule(), None, contract_steps);

    for actor_id in [user_id, system_id] {
      assert!(Actors::actor_hot(actor_id).is_some());
      assert!(ActorProcesses::<Test>::contains_key(actor_id));
      assert!(!ActorControlLocators::<Test>::contains_key(actor_id));
      assert!(ActorContractHeads::<Test>::contains_key(actor_id));
      assert!(ActorContractTailChunks::<Test>::contains_key(actor_id, 0));
      assert!(ActorContractTailChunks::<Test>::contains_key(actor_id, 1));
    }

    frame_system::Pallet::<Test>::set_block_number(2);
    assert_ok!(Actors::deactivate_actor(
      RuntimeOrigin::signed(ALICE),
      user_id,
    ));
    assert_ok!(Actors::deactivate_actor(RuntimeOrigin::root(), system_id));

    for actor_id in [user_id, system_id] {
      assert!(Actors::actor_identity(actor_id).is_some());
      assert!(Actors::active_actor_view(actor_id).is_none());
      assert!(!Actors::actor_hot(actor_id).is_some());
      assert!(!ActorControlLocators::<Test>::contains_key(actor_id));
      assert!(!ActorUnsignaledControlCells::<Test>::contains_key(actor_id));
      assert!(!ActorContractHeads::<Test>::contains_key(actor_id));
      assert!(!Actors::actor_control_cell(actor_id).is_some());
      assert!(!ActorContractTailChunks::<Test>::contains_key(actor_id, 0));
      assert!(!ActorContractTailChunks::<Test>::contains_key(actor_id, 1));
      assert!(!ActorRunStateStore::<Test>::contains_key(actor_id));
    }
    #[cfg(feature = "try-runtime")]
    assert_ok!(Actors::do_try_state());
  });
}

#[test]
fn deactivate_activate_preserves_nonce_but_resets_active_epoch_state_for_both_classes() {
  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    let user_id = create_user_with(
      ALICE,
      Mutability::Mutable,
      manual_schedule(),
      None,
      inert_contract_steps(),
    );
    let system_id = create_system_with(ALICE, manual_schedule(), None, inert_contract_steps());
    fund_native(user_id, 1_000_000_000_000);
    fund_native(system_id, 100);
    for actor_id in [user_id, system_id] {
      assert_ok!(Actors::manual_trigger(
        RuntimeOrigin::signed(ALICE),
        actor_id
      ));
    }
    run_idle(Weight::MAX);
    assert_eq!(
      Actors::active_actor_view(user_id)
        .expect("User active")
        .cycle_nonce,
      1
    );
    assert_eq!(
      Actors::active_actor_view(system_id)
        .expect("System active")
        .cycle_nonce,
      1
    );

    frame_system::Pallet::<Test>::set_block_number(2);
    assert_ok!(Actors::deactivate_actor(
      RuntimeOrigin::signed(ALICE),
      user_id,
    ));
    assert_ok!(Actors::deactivate_actor(RuntimeOrigin::root(), system_id));
    for actor_id in [user_id, system_id] {
      let dormant = Actors::actor_identity(actor_id).expect("durable identity");
      assert_eq!(dormant.cycle_nonce, 1);
      assert_eq!(ActorIdentities::<Test>::get(actor_id), Some(dormant));
      assert!(matches!(
        ActorSemanticStates::<Test>::get(actor_id),
        Some(ActorSemanticState::Dormant(record)) if record.generation == 1
      ));
      assert!(Actors::load_actor_ref(actor_id).is_none());
      assert!(!ActorControlLocators::<Test>::contains_key(actor_id));
      assert!(Actors::actor_run_state(actor_id).is_none());
    }

    frame_system::Pallet::<Test>::set_block_number(3);
    assert_ok!(Actors::activate_actor(
      RuntimeOrigin::signed(ALICE),
      user_id,
      user_active_contract(manual_schedule(), None, inert_contract_steps())
        .expect("direct Actor Contract"),
    ));
    assert_ok!(Actors::activate_actor(
      RuntimeOrigin::root(),
      system_id,
      system_active_contract(manual_schedule(), None, inert_contract_steps())
        .expect("direct Actor Contract"),
    ));
    for actor_id in [user_id, system_id] {
      let active = Actors::active_actor_view(actor_id).expect("reactivated actor");
      assert_eq!(active.cycle_nonce, 1);
      assert_eq!(Actors::load_actor_ref(actor_id).unwrap().generation, 2);
      assert!(!ActorIdentities::<Test>::contains_key(actor_id));
      assert!(!ActorControlLocators::<Test>::contains_key(actor_id));
      assert!(!ActorUnsignaledControlCells::<Test>::contains_key(actor_id));
      assert_eq!(
        Actors::actor_processes(actor_id).map(|process| process.generation),
        Some(2)
      );
      assert_eq!(active.unsuccessful_attempt_streak, 0);
      assert!(!active.pending_signal);
    }

    frame_system::Pallet::<Test>::set_block_number(4);
    for actor_id in [user_id, system_id] {
      assert_ok!(Actors::manual_trigger(
        RuntimeOrigin::signed(ALICE),
        actor_id
      ));
    }
    run_idle(Weight::MAX);
    assert_eq!(
      Actors::active_actor_view(user_id)
        .expect("User active")
        .cycle_nonce,
      2
    );
    assert_eq!(
      Actors::active_actor_view(system_id)
        .expect("System active")
        .cycle_nonce,
      2
    );
    frame_system::Pallet::<Test>::set_block_number(5);
    for actor_id in [user_id, system_id] {
      let latest = Actors::actor_identity(actor_id).expect("latest active identity");
      assert_ok!(Actors::deactivate_actor(
        RuntimeOrigin::signed(ALICE),
        actor_id
      ));
      let dormant = ActorIdentities::<Test>::get(actor_id).expect("dormant registry restored");
      assert_eq!(dormant.cycle_nonce, latest.cycle_nonce);
      assert_eq!(dormant.sovereign_account, latest.sovereign_account);
      assert_eq!(dormant.owner, latest.owner);
      assert_eq!(dormant.actor_class, latest.actor_class);
      assert!(!ActorControlLocators::<Test>::contains_key(actor_id));
    }
  });
}

#[test]
fn guaranteed_actor_service_rejects_housekeeping_underflow_in_each_dimension() {
  new_test_ext().execute_with(|| {
    let fixed = <TestWeightInfo as crate::WeightInfo>::scheduler_on_idle_base()
      .saturating_add(Actors::scheduler_complete_outer_weight_upper());

    set_guaranteed_on_idle_weight(Weight::from_parts(
      fixed.ref_time().saturating_sub(1),
      u64::MAX,
    ));
    assert!(Actors::guaranteed_actor_service_weight().is_none());
    set_guaranteed_on_idle_weight(Weight::from_parts(
      u64::MAX,
      fixed.proof_size().saturating_sub(1),
    ));
    assert!(Actors::guaranteed_actor_service_weight().is_none());
  });
}

#[test]
fn owner_slot_capacity_is_enforced() {
  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    let max_slots = <<Test as crate::Config>::MaxOwnerSlots as Get<u8>>::get() as u64;
    for _ in 0..max_slots {
      let _ = create_user_with(
        ALICE,
        Mutability::Mutable,
        manual_schedule(),
        None,
        transfer_contract_steps(BOB, 1),
      );
    }
    assert_noop!(
      Actors::create_user_actor(
        RuntimeOrigin::signed(ALICE),
        Mutability::Mutable,
        user_active_contract(manual_schedule(), None, transfer_contract_steps(BOB, 1)),
      ),
      Error::<Test>::OwnerSlotCapacityExceeded
    );
  });
}

#[test]
fn active_actor_capacity_is_enforced() {
  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    assert_ok!(Actors::set_active_actor_limit(RuntimeOrigin::root(), 1));
    let _first = create_system_with(
      ALICE,
      manual_schedule(),
      None,
      transfer_contract_steps(BOB, 1),
    );
    assert_noop!(
      Actors::create_system_actor(
        RuntimeOrigin::root(),
        ALICE,
        Mutability::Mutable,
        system_active_contract(manual_schedule(), None, transfer_contract_steps(BOB, 1)),
      ),
      Error::<Test>::ActiveActorCapacityExceeded
    );
  });
}

#[test]
fn actor_contract_installs_and_validates_auto_close_target() {
  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    let actor_id = Actors::next_actor_id();
    assert_ok!(Actors::create_system_actor(
      RuntimeOrigin::root(),
      ALICE,
      Mutability::Mutable,
      Some(ActorContract {
        auto_close_at_cycle_nonce: Some(2),
        ..system_active_contract(manual_schedule(), None, inert_contract_steps())
          .expect("direct Actor Contract")
      }),
    ));
    assert_eq!(
      Actors::active_actor_view(actor_id)
        .expect("active actor exists")
        .auto_close_at_cycle_nonce,
      Some(2)
    );

    let next_id = Actors::next_actor_id();
    assert_noop!(
      Actors::create_system_actor(
        RuntimeOrigin::root(),
        ALICE,
        Mutability::Mutable,
        Some(ActorContract {
          auto_close_at_cycle_nonce: Some(0),
          ..system_active_contract(manual_schedule(), None, inert_contract_steps())
            .expect("direct Actor Contract")
        }),
      ),
      Error::<Test>::InvalidAutoCloseNonce
    );
    assert_eq!(Actors::next_actor_id(), next_id);
  });
}

#[test]
fn system_actor_count_is_not_limited_by_owner_slots() {
  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    let attempts = <<Test as crate::Config>::MaxOwnerSlots as Get<u8>>::get() as u64 + 2;
    let mut sovereign_accounts: Vec<AccountId> = Vec::new();
    for _ in 0..attempts {
      let actor_id = create_system_with(
        ALICE,
        manual_schedule(),
        None,
        transfer_contract_steps(BOB, 1),
      );
      let inst = Actors::active_actor_view(actor_id).expect("Actors exists");
      assert_eq!(
        inst.actor_class,
        ActorClass::System {
          sovereign_id: actor_id,
        }
      );
      sovereign_accounts.push(inst.sovereign_account);
    }
    assert_eq!(OwnerSlotBitmaps::<Test>::get(ALICE), [0; 32]);
    for i in 0..sovereign_accounts.len() {
      for j in i + 1..sovereign_accounts.len() {
        assert_ne!(sovereign_accounts[i], sovereign_accounts[j]);
      }
    }
  });
}

#[test]
fn actor_class_separates_user_slots_from_system_actors() {
  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    let user_id = create_user_with(
      ALICE,
      Mutability::Mutable,
      manual_schedule(),
      None,
      transfer_contract_steps(BOB, 10),
    );
    assert_eq!(
      Actors::active_actor_view(user_id)
        .expect("user Actors exists")
        .actor_class,
      ActorClass::User { owner_slot: 0 }
    );
    assert_eq!(OwnerSlotBitmaps::<Test>::get(ALICE)[0], 0b0000_0001);
    let system_id = create_system_with(
      ALICE,
      manual_schedule(),
      None,
      transfer_contract_steps(BOB, 1),
    );
    let system = Actors::active_actor_view(system_id).expect("system Actors exists");
    assert_eq!(
      system.actor_class,
      ActorClass::System {
        sovereign_id: system_id,
      }
    );
    assert_eq!(OwnerSlotBitmaps::<Test>::get(ALICE)[0], 0b0000_0001);
    assert!(has_actor_event(|event| {
      matches!(
        event,
        Event::ActorCreated {
          actor_id,
          owner,
          actor_class,
          initial_lifecycle: InitialLifecycle::Active,
          ..
        } if *actor_id == system_id
          && *owner == ALICE
          && matches!(actor_class, ActorClass::System { .. })
      )
    }));
  });
}

#[test]
fn owner_slot_reused_after_close() {
  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    let id0 = create_user_with(
      ALICE,
      Mutability::Mutable,
      manual_schedule(),
      None,
      transfer_contract_steps(BOB, 1),
    );
    let id1 = create_user_with(
      ALICE,
      Mutability::Mutable,
      manual_schedule(),
      None,
      transfer_contract_steps(BOB, 1),
    );
    let slot0 = Actors::active_actor_view(id0)
      .expect("id0 exists")
      .actor_class
      .owner_slot()
      .expect("User actor has an owner slot");
    let slot1 = Actors::active_actor_view(id1)
      .expect("id1 exists")
      .actor_class
      .owner_slot()
      .expect("User actor has an owner slot");
    assert_eq!(slot0, 0);
    assert_eq!(slot1, 1);
    assert_ok!(Actors::close_actor(RuntimeOrigin::signed(ALICE), id0));
    let id2 = create_user_with(
      ALICE,
      Mutability::Mutable,
      manual_schedule(),
      None,
      transfer_contract_steps(BOB, 1),
    );
    let slot2 = Actors::active_actor_view(id2)
      .expect("id2 exists")
      .actor_class
      .owner_slot()
      .expect("User actor has an owner slot");
    assert_eq!(slot2, slot0);
    assert!(Actors::active_actor_view(id0).is_none());
  });
}

#[test]
fn create_user_at_slot_fails_when_requested_slot_is_occupied() {
  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    let target_slot = 2;
    let _first = create_user_with_slot(
      ALICE,
      target_slot,
      Mutability::Mutable,
      manual_schedule(),
      None,
      transfer_contract_steps(BOB, 1),
    );
    assert_noop!(
      Actors::create_user_actor_at_slot(
        RuntimeOrigin::signed(ALICE),
        target_slot,
        Mutability::Mutable,
        user_active_contract(manual_schedule(), None, transfer_contract_steps(BOB, 1)),
      ),
      Error::<Test>::OwnerSlotOccupied
    );
  });
}

#[test]
fn create_user_at_slot_fails_when_requested_slot_is_out_of_range() {
  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    let invalid_slot = <<Test as crate::Config>::MaxOwnerSlots as Get<u8>>::get();
    assert_noop!(
      Actors::create_user_actor_at_slot(
        RuntimeOrigin::signed(ALICE),
        invalid_slot,
        Mutability::Mutable,
        user_active_contract(manual_schedule(), None, transfer_contract_steps(BOB, 1)),
      ),
      Error::<Test>::InvalidOwnerSlot
    );
  });
}

#[test]
fn owner_slot_bitmap_covers_byte_boundaries_highest_slot_and_reuse() {
  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    for slot in [7, 8, 15, 16] {
      create_user_with_slot(
        ALICE,
        slot,
        Mutability::Mutable,
        manual_schedule(),
        None,
        transfer_contract_steps(BOB, 1),
      );
    }
    let highest = create_user_with_slot(
      ALICE,
      254,
      Mutability::Mutable,
      manual_schedule(),
      None,
      transfer_contract_steps(BOB, 1),
    );
    let bitmap = Actors::owner_slot_bitmap(ALICE);
    assert_eq!(bitmap[0], 0b1000_0000);
    assert_eq!(bitmap[1], 0b1000_0001);
    assert_eq!(bitmap[2], 0b0000_0001);
    assert_eq!(bitmap[31], 0b0100_0000);
    assert_eq!(
      Actors::active_actor_view(highest)
        .unwrap()
        .actor_class
        .owner_slot(),
      Some(254)
    );
    assert_noop!(
      Actors::create_user_actor_at_slot(
        RuntimeOrigin::signed(ALICE),
        255,
        Mutability::Mutable,
        user_active_contract(manual_schedule(), None, transfer_contract_steps(BOB, 1)),
      ),
      Error::<Test>::InvalidOwnerSlot
    );
    let sovereign = Actors::active_actor_view(highest)
      .unwrap()
      .sovereign_account;
    assert_ok!(Actors::close_actor(RuntimeOrigin::signed(ALICE), highest));
    assert_eq!(Actors::owner_slot_bitmap(ALICE)[31], 0);
    let replacement = create_user_with_slot(
      ALICE,
      254,
      Mutability::Mutable,
      manual_schedule(),
      None,
      transfer_contract_steps(BOB, 1),
    );
    assert_eq!(
      Actors::active_actor_view(replacement)
        .unwrap()
        .sovereign_account,
      sovereign
    );
  });
}

#[test]
fn close_actor_emits_owner_initiated_reason() {
  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    let active_before = Actors::active_actor_count();
    let actor_id = create_user_with(
      ALICE,
      Mutability::Mutable,
      manual_schedule(),
      None,
      transfer_contract_steps(BOB, 1),
    );
    assert_eq!(Actors::active_actor_count(), active_before + 1);
    frame_system::Pallet::<Test>::reset_events();
    assert_ok!(Actors::close_actor(RuntimeOrigin::signed(ALICE), actor_id));
    assert!(Actors::active_actor_view(actor_id).is_none());
    assert_eq!(Actors::active_actor_count(), active_before);
    let events: Vec<_> = frame_system::Pallet::<Test>::events()
      .into_iter()
      .filter_map(|record| match record.event {
        RuntimeEvent::Actors(event) => Some(event),
        _ => None,
      })
      .collect();
    assert_eq!(events.len(), 1, "pure close emits only its close boundary");
    assert!(matches!(
      events[0],
      Event::ActorClosed {
        actor_id: id,
        reason: CloseReason::OwnerInitiated,
      } if id == actor_id
    ));
  });
}

#[test]
fn address_ingress_reuses_existing_transaction_and_fails_closed_at_depth_limit() {
  fn run_nested(depth: u32, actor_id: ActorId) -> polkadot_sdk::sp_runtime::DispatchResult {
    if depth == 0 {
      return Actors::notify_address_event(actor_id, TestAsset::Native, 1, &ALICE);
    }
    polkadot_sdk::frame_support::storage::with_transaction(|| {
      match run_nested(depth - 1, actor_id) {
        Ok(()) => polkadot_sdk::frame_support::storage::TransactionOutcome::Commit(Ok(())),
        Err(error) => {
          polkadot_sdk::frame_support::storage::TransactionOutcome::Rollback(Err(error))
        }
      }
    })
  }

  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    let actor_id = create_system_with(
      ALICE,
      on_address_event_schedule(SourceFilter::Any, AssetFilter::Any),
      None,
      transfer_contract_steps(BOB, 1),
    );
    let available_depth =
      u32::from(polkadot_sdk::frame_support::storage::transactional::TRANSACTIONAL_LIMIT);

    assert_ok!(run_nested(available_depth - 2, actor_id));
    assert!(Actors::pending_signal(actor_id));
  });

  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    let actor_id = create_system_with(
      ALICE,
      on_address_event_schedule(SourceFilter::Any, AssetFilter::Any),
      None,
      transfer_contract_steps(BOB, 1),
    );
    let root_before = polkadot_sdk::sp_io::storage::root(StateVersion::V1);
    let events_before = System::events();
    let available_depth =
      u32::from(polkadot_sdk::frame_support::storage::transactional::TRANSACTIONAL_LIMIT);

    assert!(run_nested(available_depth, actor_id).is_err());
    assert!(!Actors::pending_signal(actor_id));
    assert_eq!(System::events(), events_before);
    assert_eq!(
      polkadot_sdk::sp_io::storage::root(StateVersion::V1),
      root_before
    );
  });
}

#[test]
fn on_address_event_owner_filter_is_enforced() {
  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    let schedule = on_address_event_schedule(SourceFilter::OwnerOnly, AssetFilter::Any);
    let actor_id = create_user_with(
      ALICE,
      Mutability::Mutable,
      schedule,
      None,
      transfer_contract_steps(BOB, 10),
    );
    fund_native(actor_id, 1_000);
    let bob_before = native_balance(&BOB);
    assert_ok!(Actors::notify_address_event(
      actor_id,
      TestAsset::Native,
      100,
      &BOB
    ));
    run_idle(Weight::MAX);
    assert_eq!(native_balance(&BOB), bob_before);
    assert_ok!(Actors::notify_address_event(
      actor_id,
      TestAsset::Native,
      100,
      &ALICE
    ));
    frame_system::Pallet::<Test>::set_block_number(2);
    run_idle(Weight::MAX);
    assert_eq!(native_balance(&BOB), bob_before.saturating_add(10));
  });
}

#[test]
fn on_address_event_without_source_is_ignored_for_owner_filter() {
  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    let schedule = on_address_event_schedule(SourceFilter::OwnerOnly, AssetFilter::Any);
    let actor_id = create_user_with(
      ALICE,
      Mutability::Mutable,
      schedule,
      None,
      transfer_contract_steps(BOB, 10),
    );
    fund_native(actor_id, 1_000);
    let bob_before = native_balance(&BOB);
    assert_ok!(Actors::notify_address_event_without_source(
      actor_id,
      TestAsset::Native,
      100
    ));
    run_idle(Weight::MAX);
    assert_eq!(native_balance(&BOB), bob_before);
  });
}

#[cfg(not(feature = "runtime-benchmarks"))]
#[test]
fn stable_hot_mutation_and_store_seams_update_primary_and_fail_closed_on_topology_fault() {
  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    let actor_id = create_system_with(ALICE, manual_schedule(), None, inert_contract_steps());
    assert_eq!(
      Actors::mutate_control_hot_or(actor_id, 99, |hot| {
        hot.unsuccessful_attempt_streak = 7;
        7
      }),
      7
    );
    let (_, frame_hot, _) =
      Actors::load_control_authority_with_authority(actor_id).expect("frame authority exists");
    let projected_hot = Actors::actor_hot(actor_id).expect("canonical projection exists");
    assert_eq!(frame_hot, projected_hot);
    assert_eq!(frame_hot.unsuccessful_attempt_streak, 7);

    let mut replacement = projected_hot;
    replacement.unsuccessful_attempt_streak = 6;
    assert_eq!(
      Actors::try_store_control_hot_with_authority(actor_id, replacement.clone(),),
      Ok(())
    );
    let (_, frame_hot, _) = Actors::load_control_authority_with_authority(actor_id)
      .expect("stored frame authority exists");
    assert_eq!(frame_hot, replacement);
    assert_eq!(Actors::actor_hot(actor_id), Some(replacement.clone()));

    crate::ActorSemanticStates::<Test>::remove(actor_id);
    let root_before = polkadot_sdk::sp_io::storage::root(StateVersion::V1);
    assert!(Actors::actor_hot(actor_id).is_none());
    assert_eq!(
      Actors::mutate_control_hot_or(actor_id, 99, |hot| {
        hot.unsuccessful_attempt_streak = 8;
        8
      }),
      99
    );
    assert!(Actors::actor_hot(actor_id).is_none());
    let mut rejected = replacement;
    rejected.unsuccessful_attempt_streak = 8;
    assert_eq!(
      Actors::try_store_control_hot_with_authority(actor_id, rejected,),
      Err(crate::scheduler::EnqueueOutcome::CorruptedTopology)
    );
    assert!(Actors::actor_hot(actor_id).is_none());
    assert_eq!(
      polkadot_sdk::sp_io::storage::root(StateVersion::V1),
      root_before
    );
  });
}

#[cfg(not(feature = "runtime-benchmarks"))]
#[test]
fn lifecycle_mutations_keep_frame_identity_and_hot_authority_in_lockstep() {
  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    let actor_id = create_system_with(ALICE, manual_schedule(), None, inert_contract_steps());
    assert_ok!(Actors::pause_actor(RuntimeOrigin::signed(ALICE), actor_id));
    let (frame_identity, frame_hot, _) = Actors::load_control_authority_with_authority(actor_id)
      .expect("paused frame authority exists");
    assert_eq!(
      frame_identity,
      Actors::actor_identity(actor_id).expect("canonical identity")
    );
    assert_eq!(
      frame_hot,
      Actors::actor_hot(actor_id).expect("canonical hot state")
    );
    assert!(frame_hot.lifecycle.is_paused());

    frame_system::Pallet::<Test>::set_block_number(2);
    assert_ok!(Actors::resume_actor(RuntimeOrigin::signed(ALICE), actor_id));
    let (frame_identity, frame_hot, _) = Actors::load_control_authority_with_authority(actor_id)
      .expect("resumed frame authority exists");
    assert_eq!(
      frame_identity,
      Actors::actor_identity(actor_id).expect("canonical identity")
    );
    assert_eq!(
      frame_hot,
      Actors::actor_hot(actor_id).expect("canonical hot state")
    );
    assert_eq!(frame_hot.lifecycle, ActiveLifecycle::Active);
  });
}

#[test]
fn schedule_replacement_preserves_late_conflict_refusal_order() {
  for retained in [false, true] {
    for locator in [false, true] {
      new_test_ext().execute_with(|| {
        System::set_block_number(1);
        let id = create_system_with(ALICE, manual_schedule(), None, inert_contract_steps());
        let mut contract = Actors::load_actor_contract(id).unwrap();
        if retained {
          System::set_block_number(2);
          contract.close_when = Some(close_when_action_and_normal_cycle());
          assert_ok!(Actors::update_contract(
            RuntimeOrigin::root(),
            id,
            contract.clone()
          ));
        }
        System::set_block_number(3);
        contract.trigger = Trigger::cadenced(2);
        // Inject after public classification. Idle policy replacement carries its loaded
        // source through cancellation; plain replacement reloads before testing for a Run.
        crate::mock::set_system_validation_hook(move || {
          if locator {
            ActorControlLocators::<Test>::insert(id, crate::ActorControlLocation::Unsignaled);
          } else {
            polkadot_sdk::sp_io::storage::set(
              &ActorUnsignaledControlCells::<Test>::hashed_key_for(id),
              &[0],
            );
          }
        });
        let expected = if retained {
          Error::<Test>::ActorInvariant
        } else {
          Error::<Test>::ActorRunInvariant
        };
        let update = || Actors::update_contract(RuntimeOrigin::root(), id, contract.clone());
        assert_noop!(update(), expected);
        assert_ok!(update());
        assert_eq!(Actors::load_actor_contract(id), Some(contract));
      });
    }
  }
}

#[cfg(not(feature = "runtime-benchmarks"))]
#[test]
fn policy_only_contract_replacement_uses_frame_authority_with_canonical_control() {
  new_test_ext().execute_with(|| {
    let actor_id = create_suspended_system_retry(1);
    let crate::LoadedActorStateOf::Active(state) = Actors::load_actor_state(actor_id) else {
      panic!("active frame state");
    };
    let mut replacement = state.contract;
    replacement.close_when = Some(crate::tests::close_when_action_and_normal_cycle());

    assert_ok!(Actors::update_contract(
      RuntimeOrigin::root(),
      actor_id,
      replacement.clone(),
    ));
    let crate::LoadedActorStateOf::Active(updated) = Actors::load_actor_state(actor_id) else {
      panic!("updated frame state");
    };
    let (_, _, admission) = Actors::load_control_authority_with_authority(actor_id)
      .expect("updated frame admission exists");
    assert_eq!(updated.hot.lifecycle, ActiveLifecycle::Active);
    assert_eq!(updated.contract, replacement);
    assert!(admission.has_valid_identity());
    assert!(ActorIdentities::<Test>::get(actor_id).is_none());
    assert!(Actors::actor_hot(actor_id).is_some());
    assert!(ActorProcesses::<Test>::contains_key(actor_id));
    assert!(!ActorControlLocators::<Test>::contains_key(actor_id));
  });
}

#[cfg(not(feature = "runtime-benchmarks"))]
#[test]
fn user_contract_replacement_reconciles_state_hold_from_frame_authority() {
  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    let actor_id = create_user_with(
      ALICE,
      Mutability::Mutable,
      manual_schedule(),
      None,
      inert_contract_steps(),
    );
    let hold_before = crate::ActorStateHolds::<Test>::get(actor_id).expect("User hold exists");
    let crate::LoadedActorStateOf::Active(state) = Actors::load_actor_state(actor_id) else {
      panic!("active User frame state");
    };
    let mut replacement = state.contract;
    replacement.close_when = Some(crate::tests::close_when_action_and_normal_cycle());
    frame_system::Pallet::<Test>::set_block_number(2);

    assert_ok!(Actors::update_contract(
      RuntimeOrigin::signed(ALICE),
      actor_id,
      replacement,
    ));
    let hold_after = crate::ActorStateHolds::<Test>::get(actor_id).expect("User hold survives");
    assert_eq!(hold_after.owner, hold_before.owner);
    // The replacement installs policy state, so the body hold grows with that body while identity,
    // head, run and detector components stay put.
    assert_eq!(
      hold_after.breakdown.identity,
      hold_before.breakdown.identity
    );
    assert_eq!(
      hold_after.breakdown.contract_head,
      hold_before.breakdown.contract_head
    );
    assert_eq!(hold_after.breakdown.run, hold_before.breakdown.run);
    assert_eq!(
      hold_after.breakdown.detector,
      hold_before.breakdown.detector
    );
    assert_eq!(hold_after.breakdown.contract_body, 139);
    assert!(ActorIdentities::<Test>::get(actor_id).is_none());
    assert!(Actors::actor_hot(actor_id).is_some());
    assert!(ActorProcesses::<Test>::contains_key(actor_id));
    assert!(!ActorControlLocators::<Test>::contains_key(actor_id));
    #[cfg(feature = "try-runtime")]
    assert_ok!(crate::Pallet::<Test>::do_try_state());
  });
}

#[cfg(not(feature = "runtime-benchmarks"))]
#[test]
fn temporal_schedule_replacement_invalidates_loaded_frame_reference_with_canonical_control() {
  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    let actor_id = create_system_with(ALICE, timer_schedule(5), None, inert_contract_steps());
    let crate::LoadedActorStateOf::Active(state) = Actors::load_actor_state(actor_id) else {
      panic!("active temporal frame state");
    };
    assert!(state.hot.trigger_wakeup_pointer.is_some());
    let mut replacement = state.contract;
    replacement.trigger = Trigger::manual();
    frame_system::Pallet::<Test>::set_block_number(2);

    assert_ok!(Actors::update_contract(
      RuntimeOrigin::root(),
      actor_id,
      replacement,
    ));
    let crate::LoadedActorStateOf::Active(state) = Actors::load_actor_state(actor_id) else {
      panic!("updated frame authority exists");
    };
    assert!(state.hot.trigger_wakeup_pointer.is_none());
    assert!(!crate::TriggerDeadlineHandles::<Test>::contains_key(
      actor_id
    ));
    assert!(ActorIdentities::<Test>::get(actor_id).is_none());
    assert!(Actors::actor_hot(actor_id).is_some());
    assert!(ActorProcesses::<Test>::contains_key(actor_id));
    assert!(!ActorControlLocators::<Test>::contains_key(actor_id));
  });
}

#[cfg(not(feature = "runtime-benchmarks"))]
#[test]
fn pause_and_resume_use_frame_authority_with_canonical_control() {
  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    let actor_id = create_system_with(ALICE, manual_schedule(), None, inert_contract_steps());

    assert_ok!(Actors::pause_actor(RuntimeOrigin::signed(ALICE), actor_id));
    let crate::LoadedActorStateOf::Active(paused) = Actors::load_actor_state(actor_id) else {
      panic!("paused frame authority exists");
    };
    assert!(paused.hot.lifecycle.is_paused());
    assert!(ActorIdentities::<Test>::get(actor_id).is_none());
    assert!(Actors::actor_hot(actor_id).is_some());
    assert!(ActorProcesses::<Test>::contains_key(actor_id));
    assert!(!ActorControlLocators::<Test>::contains_key(actor_id));

    frame_system::Pallet::<Test>::set_block_number(2);
    assert_ok!(Actors::resume_actor(RuntimeOrigin::signed(ALICE), actor_id));
    let crate::LoadedActorStateOf::Active(resumed) = Actors::load_actor_state(actor_id) else {
      panic!("resumed frame authority exists");
    };
    assert_eq!(resumed.hot.lifecycle, ActiveLifecycle::Active);
    assert!(ActorIdentities::<Test>::get(actor_id).is_none());
    assert!(Actors::actor_hot(actor_id).is_some());
    assert!(ActorProcesses::<Test>::contains_key(actor_id));
    assert!(!ActorControlLocators::<Test>::contains_key(actor_id));
  });
}

#[cfg(not(feature = "runtime-benchmarks"))]
#[test]
fn pause_and_resume_fail_closed_without_canonical_authority() {
  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    let actor_id = create_system_with(ALICE, manual_schedule(), None, inert_contract_steps());
    ActorContractHeads::<Test>::remove(actor_id);
    let hot_before = Actors::actor_hot(actor_id);
    let events_before = System::events();
    assert_noop!(
      Actors::pause_actor(RuntimeOrigin::signed(ALICE), actor_id),
      Error::<Test>::ActorInvariant
    );
    assert_eq!(Actors::actor_hot(actor_id), hot_before);
    assert_eq!(System::events(), events_before);
  });

  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    let actor_id = create_system_with(ALICE, manual_schedule(), None, inert_contract_steps());
    assert_ok!(Actors::pause_actor(RuntimeOrigin::signed(ALICE), actor_id));
    frame_system::Pallet::<Test>::set_block_number(2);
    ActorContractHeads::<Test>::remove(actor_id);
    let hot_before = Actors::actor_hot(actor_id);
    let events_before = System::events();
    assert_noop!(
      Actors::resume_actor(RuntimeOrigin::signed(ALICE), actor_id),
      Error::<Test>::ActorInvariant
    );
    assert_eq!(Actors::actor_hot(actor_id), hot_before);
    assert_eq!(System::events(), events_before);
  });
}

#[cfg(not(feature = "runtime-benchmarks"))]
#[test]
fn permissionless_sweep_fails_closed_without_canonical_authority() {
  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    let actor_id = create_system_with(ALICE, manual_schedule(), None, inert_contract_steps());
    ActorContractHeads::<Test>::remove(actor_id);
    let identity_before = Actors::actor_identity(actor_id);
    let hot_before = Actors::actor_hot(actor_id);
    let events_before = System::events();
    assert_noop!(
      Actors::permissionless_sweep(RuntimeOrigin::signed(CHARLIE), actor_id),
      Error::<Test>::ActorInvariant
    );
    let sweep_ids: BoundedVec<u64, <Test as crate::Config>::MaxSweepBatch> =
      BoundedVec::try_from(vec![actor_id]).expect("batch fits");
    assert_noop!(
      Actors::permissionless_sweep_many(RuntimeOrigin::signed(CHARLIE), sweep_ids),
      Error::<Test>::ActorInvariant
    );
    assert_eq!(Actors::actor_identity(actor_id), identity_before);
    assert_eq!(Actors::actor_hot(actor_id), hot_before);
    assert_eq!(System::events(), events_before);
  });
}

#[cfg(not(feature = "runtime-benchmarks"))]
#[test]
fn permissionless_sweep_many_rolls_back_an_earlier_close_on_missing_canonical_authority() {
  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    let terminal = create_system_with(ALICE, manual_schedule(), None, inert_contract_steps());
    set_actor_cycle_nonce_coherent(terminal, u64::MAX);
    let corrupt = create_system_with(ALICE, manual_schedule(), None, inert_contract_steps());
    ActorContractHeads::<Test>::remove(corrupt);
    let corrupt_contract_before = ActorContractHeads::<Test>::get(corrupt);
    let corrupt_hot_before = Actors::actor_hot(corrupt);
    let events_before = System::events();
    let sweep_ids: BoundedVec<u64, <Test as crate::Config>::MaxSweepBatch> =
      BoundedVec::try_from(vec![terminal, corrupt]).expect("batch fits");

    assert_noop!(
      Actors::permissionless_sweep_many(RuntimeOrigin::signed(CHARLIE), sweep_ids),
      Error::<Test>::ActorInvariant
    );
    assert!(Actors::active_actor_state(terminal).is_some());
    assert_eq!(
      Actors::actor_identity(terminal)
        .expect("terminal identity rolls back")
        .cycle_nonce,
      u64::MAX
    );
    assert!(Actors::actor_identity(corrupt).is_none());
    assert_eq!(Actors::actor_hot(corrupt), corrupt_hot_before);
    assert!(!ActorControlLocators::<Test>::contains_key(corrupt));
    assert!(!crate::ActorUnsignaledControlCells::<Test>::contains_key(
      corrupt
    ));
    assert_eq!(
      ActorContractHeads::<Test>::get(corrupt),
      corrupt_contract_before
    );
    assert_eq!(System::events(), events_before);
  });
}

#[cfg(not(feature = "runtime-benchmarks"))]
#[test]
fn close_and_deactivate_fail_closed_without_canonical_authority() {
  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    let actor_id = create_system_with(ALICE, manual_schedule(), None, inert_contract_steps());
    ActorContractHeads::<Test>::remove(actor_id);
    let identity_before = Actors::actor_identity(actor_id);
    let hot_before = Actors::actor_hot(actor_id);
    let events_before = System::events();
    assert_noop!(
      Actors::close_actor(RuntimeOrigin::signed(ALICE), actor_id),
      Error::<Test>::ActorInvariant
    );
    assert_eq!(Actors::actor_identity(actor_id), identity_before);
    assert_eq!(Actors::actor_hot(actor_id), hot_before);
    assert_eq!(System::events(), events_before);
  });

  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    let actor_id = create_system_with(ALICE, manual_schedule(), None, inert_contract_steps());
    ActorContractHeads::<Test>::remove(actor_id);
    let identity_before = Actors::actor_identity(actor_id);
    let hot_before = Actors::actor_hot(actor_id);
    let events_before = System::events();
    assert_noop!(
      Actors::deactivate_actor(RuntimeOrigin::signed(ALICE), actor_id),
      Error::<Test>::ActorInvariant
    );
    assert_eq!(Actors::actor_identity(actor_id), identity_before);
    assert_eq!(Actors::actor_hot(actor_id), hot_before);
    assert_eq!(System::events(), events_before);
  });
}

#[cfg(not(feature = "runtime-benchmarks"))]
#[test]
fn active_reactivation_fails_closed_without_canonical_authority() {
  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    let actor_id = create_system_with(ALICE, manual_schedule(), None, inert_contract_steps());
    let contract = Actors::load_actor_contract(actor_id).expect("active Contract exists");
    ActorContractHeads::<Test>::remove(actor_id);
    let identity_before = Actors::actor_identity(actor_id);
    let hot_before = Actors::actor_hot(actor_id);
    let events_before = System::events();

    assert_noop!(
      Actors::activate_actor(RuntimeOrigin::signed(ALICE), actor_id, contract),
      Error::<Test>::ActorInvariant
    );
    assert_eq!(Actors::actor_identity(actor_id), identity_before);
    assert_eq!(Actors::actor_hot(actor_id), hot_before);
    assert_eq!(System::events(), events_before);
  });
}

#[cfg(not(feature = "runtime-benchmarks"))]
#[test]
fn contract_update_fails_closed_without_canonical_authority() {
  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    let actor_id = create_system_with(ALICE, manual_schedule(), None, inert_contract_steps());
    let mut replacement = Actors::load_actor_contract(actor_id).expect("active Contract exists");
    replacement.steps = transfer_contract_steps(BOB, 1);
    replacement.close_when = None;
    ActorContractHeads::<Test>::remove(actor_id);
    let contract_before = Actors::load_actor_contract(actor_id);
    let admission_before =
      Actors::load_control_authority_with_authority(actor_id).map(|(_, _, cell)| cell);
    let hot_before = Actors::actor_hot(actor_id);
    let events_before = System::events();

    assert_noop!(
      Actors::update_contract(RuntimeOrigin::signed(ALICE), actor_id, replacement,),
      Error::<Test>::ActorInvariant
    );
    assert_eq!(Actors::load_actor_contract(actor_id), contract_before);
    assert_eq!(
      Actors::load_control_authority_with_authority(actor_id).map(|(_, _, cell)| cell),
      admission_before
    );
    assert_eq!(Actors::actor_hot(actor_id), hot_before);
    assert_eq!(System::events(), events_before);
  });
}

#[test]
fn manual_trigger_persists_across_pause_resume() {
  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    let actor_id = create_system_with(
      ALICE,
      manual_schedule(),
      None,
      transfer_contract_steps(BOB, 10),
    );
    fund_native(actor_id, 1_000);
    assert_ok!(Actors::manual_trigger(
      RuntimeOrigin::signed(ALICE),
      actor_id
    ));
    assert_ok!(Actors::pause_actor(RuntimeOrigin::signed(ALICE), actor_id));
    assert!(
      Actors::active_actor_view(actor_id)
        .expect("Actors exists")
        .pending_signal
    );
    frame_system::Pallet::<Test>::set_block_number(2);
    assert_ok!(Actors::resume_actor(RuntimeOrigin::signed(ALICE), actor_id));
    assert!(
      Actors::active_actor_view(actor_id)
        .expect("Actors exists")
        .pending_signal
    );
    run_idle(Weight::MAX);
    let inst = Actors::active_actor_view(actor_id).expect("Actors exists");
    assert!(!inst.pending_signal);
    assert_eq!(inst.cycle_nonce, 1);
  });
}

#[test]
fn system_pause_resume_churn_is_limited_for_governance_and_owner_origins() {
  new_test_ext().execute_with(|| {
    let actor_id = create_system_with(ALICE, manual_schedule(), None, inert_contract_steps());
    frame_system::Pallet::<Test>::set_block_number(1);
    assert_ok!(Actors::manual_trigger(
      RuntimeOrigin::signed(ALICE),
      actor_id
    ));
    assert_ok!(Actors::pause_actor(RuntimeOrigin::root(), actor_id));
    assert_noop!(
      Actors::resume_actor(RuntimeOrigin::signed(ALICE), actor_id),
      Error::<Test>::ControlMutationRateLimited
    );
    assert_eq!(
      Actors::actor_identity(actor_id)
        .expect("paused System actor identity")
        .last_control_mutation_block,
      1
    );

    frame_system::Pallet::<Test>::set_block_number(2);
    assert_ok!(Actors::resume_actor(RuntimeOrigin::signed(ALICE), actor_id));
    assert_noop!(
      Actors::pause_actor(RuntimeOrigin::root(), actor_id),
      Error::<Test>::ControlMutationRateLimited
    );
    assert_eq!(
      Actors::actor_identity(actor_id)
        .expect("active System actor identity")
        .last_control_mutation_block,
      2
    );
  });
}

#[test]
fn paused_head_uses_complete_loaded_state_admission() {
  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    let actor_id = create_system_with(ALICE, manual_schedule(), None, inert_contract_steps());
    assert_ok!(Actors::manual_trigger(
      RuntimeOrigin::signed(ALICE),
      actor_id
    ));
    assert_ok!(Actors::pause_actor(RuntimeOrigin::signed(ALICE), actor_id));
    Actors::execute_cycle(Actors::scheduler_complete_outer_weight_upper());

    let paused = Actors::actor_hot(actor_id).expect("paused actor");
    assert!(paused.pending_signal);
    assert_eq!(
      Actors::actor_identity(actor_id)
        .expect("identity")
        .cycle_nonce,
      0
    );
    assert!(paused.queue_ticket.is_none());
  });
}

#[test]
fn manual_trigger_waits_through_cooldown_without_second_signal() {
  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    let schedule = Schedule {
      trigger: Trigger::manual(),
      cooldown_blocks: 5,
    };
    let actor_id = create_user_with(
      ALICE,
      Mutability::Mutable,
      schedule,
      None,
      transfer_contract_steps(BOB, 10),
    );
    fund_native(actor_id, 2_000);
    assert_ok!(Actors::manual_trigger(
      RuntimeOrigin::signed(ALICE),
      actor_id
    ));
    run_idle(Weight::MAX);
    assert_eq!(
      Actors::active_actor_view(actor_id)
        .expect("Actors exists")
        .cycle_nonce,
      1
    );
    // The canonical first occurrence commits at the B+1 block, so the next-cycle cooldown is
    // anchored at block 2 and the second signal waits until block 7.
    assert_eq!(frame_system::Pallet::<Test>::block_number(), 2);
    assert_ok!(Actors::manual_trigger(
      RuntimeOrigin::signed(ALICE),
      actor_id
    ));
    assert_eq!(
      active_eligibility(actor_id).execution_phase,
      ActorExecutionPhase::WaitingBlock(7)
    );
    assert_eq!(
      Actors::active_actor_view(actor_id)
        .expect("Actors exists")
        .cycle_nonce,
      1
    );
    run_canonical_round_at(7, Weight::MAX);
    let instance = Actors::active_actor_view(actor_id).expect("Actors exists");
    assert_eq!(instance.cycle_nonce, 2);
    assert!(!instance.pending_signal);
  });
}

#[test]
fn manual_trigger_waits_for_schedule_window_without_second_signal() {
  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    let actor_id = create_user_with(
      ALICE,
      Mutability::Mutable,
      manual_schedule(),
      Some(ScheduleWindow {
        start: 10,
        end: 110,
      }),
      transfer_contract_steps(BOB, 10),
    );
    fund_native(actor_id, 1_000);
    assert_ok!(Actors::manual_trigger(
      RuntimeOrigin::signed(ALICE),
      actor_id
    ));
    assert_eq!(
      active_eligibility(actor_id).execution_phase,
      ActorExecutionPhase::WaitingBlock(10)
    );
    assert_eq!(
      Actors::active_actor_view(actor_id)
        .expect("Actors exists")
        .cycle_nonce,
      0
    );
    run_canonical_round_at(10, Weight::MAX);
    assert_eq!(
      Actors::active_actor_view(actor_id)
        .expect("Actors exists")
        .cycle_nonce,
      1
    );
  });
}

#[test]
fn dormant_activation_anchors_first_eligibility_at_activation_time() {
  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    assert_ok!(Actors::create_system_actor(
      RuntimeOrigin::root(),
      ALICE,
      Mutability::Mutable,
      None,
    ));
    let actor_id = 0;
    frame_system::Pallet::<Test>::set_block_number(10);
    assert_ok!(Actors::activate_actor(
      RuntimeOrigin::signed(ALICE),
      actor_id,
      ActorContract {
        funding: FundingSourcePolicy::AnyVerifiedIngress,
        ..system_active_contract(timer_schedule(20), None, inert_contract_steps())
          .expect("direct Actor Contract")
      },
    ));
    let instance = Actors::active_actor_view(actor_id).expect("active Actors exists");
    // Activation anchors the fresh epoch at block 10; the first gate is one exact cadence later.
    assert_eq!(instance.schedule_anchor, 10);
    assert_eq!(instance.last_cycle_block, None);
    assert_eq!(scheduled_wakeup_block(actor_id), Some(30));
  });
}

#[test]
fn absent_schedule_window_never_expires() {
  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    let actor_id = create_system_with(
      ALICE,
      manual_schedule(),
      None,
      transfer_contract_steps(BOB, 1),
    );
    frame_system::Pallet::<Test>::set_block_number(u64::MAX);
    let instance = Actors::active_actor_view(actor_id).expect("actor remains live");
    assert!(!Actors::is_window_expired(&instance));
  });
}

#[test]
fn exact_update_noops_preserve_all_actor_state_and_emit_nothing() {
  new_test_ext().execute_with(|| {
    let encoded_actor_state = |actor_id| {
      (
        Actors::actor_hot(actor_id).encode(),
        Actors::load_actor_contract(actor_id).encode(),
        ActorRunStateStore::<Test>::get(actor_id).encode(),
      )
    };
    let plan_id = create_suspended_system_retry(1);
    let plan_before = encoded_actor_state(plan_id);
    let stored_contract = Actors::load_actor_contract(plan_id).expect("active Actor Contract");
    frame_system::Pallet::<Test>::reset_events();
    assert_ok!(update_contract_partial!(
      RuntimeOrigin::root(),
      plan_id,
      stored_contract.steps,
      stored_contract.close_when.clone(),
    ));
    assert_eq!(encoded_actor_state(plan_id), plan_before);
    assert!(frame_system::Pallet::<Test>::events().is_empty());

    let policy_id = create_suspended_system_retry(2);
    let policy_before = encoded_actor_state(policy_id);
    let policy = Actors::load_actor_contract(policy_id)
      .expect("active Actor Contract")
      .funding;
    frame_system::Pallet::<Test>::reset_events();
    assert_ok!(update_contract_partial!(
      RuntimeOrigin::root(),
      policy_id,
      policy,
    ));
    assert_eq!(encoded_actor_state(policy_id), policy_before);
    assert!(frame_system::Pallet::<Test>::events().is_empty());

    let schedule_id = create_suspended_system_retry(3);
    let schedule_before = encoded_actor_state(schedule_id);
    let stored_schedule = Actors::load_actor_contract(schedule_id).expect("active Actor Contract");
    let schedule = RuntimeSchedule {
      trigger: stored_schedule.trigger,
      cooldown_blocks: stored_schedule.cooldown_blocks,
    };
    let schedule_window = stored_schedule.window;
    frame_system::Pallet::<Test>::reset_events();
    assert_ok!(update_contract_partial!(
      RuntimeOrigin::root(),
      schedule_id,
      schedule,
      schedule_window,
    ));
    assert_eq!(encoded_actor_state(schedule_id), schedule_before);
    assert!(frame_system::Pallet::<Test>::events().is_empty());

    let auto_close_id = create_suspended_system_retry(4);
    let continuation_before =
      ActorRunStateStore::<Test>::get(auto_close_id).expect("suspended run exists");
    frame_system::Pallet::<Test>::reset_events();
    assert_ok!(replace_auto_close(
      RuntimeOrigin::root(),
      auto_close_id,
      Some(2),
    ));
    assert!(ActorRunStateStore::<Test>::get(auto_close_id).is_none());
    assert!(has_actor_event(|event| matches!(
      event,
      Event::CycleCancelled {
        actor_id,
        cycle_nonce,
        reason: CancellationReason::ContractReplaced,
      } if *actor_id == auto_close_id && *cycle_nonce == continuation_before.cycle_nonce
    )));
    assert!(has_actor_event(|event| matches!(
      event,
      Event::ContractUpdated { actor_id } if *actor_id == auto_close_id
    )));
    let auto_close_before = encoded_actor_state(auto_close_id);
    frame_system::Pallet::<Test>::reset_events();
    assert_ok!(replace_auto_close(
      RuntimeOrigin::root(),
      auto_close_id,
      Some(2),
    ));
    assert_eq!(encoded_actor_state(auto_close_id), auto_close_before);
    assert!(frame_system::Pallet::<Test>::events().is_empty());
  });
}

#[cfg(not(feature = "runtime-benchmarks"))]
#[test]
fn authored_cancellation_restores_frame_authority_with_canonical_control() {
  new_test_ext().execute_with(|| {
    let actor_id = create_suspended_system_retry(9);
    frame_system::Pallet::<Test>::set_block_number(10);
    run_idle(Weight::MAX);
    assert!(ActorProcesses::<Test>::contains_key(actor_id));
    assert!(ActorRunStateStore::<Test>::get(actor_id).is_some());
    assert!(!ActorControlLocators::<Test>::contains_key(actor_id));

    assert_ok!(Actors::cancel_run(RuntimeOrigin::signed(ALICE), actor_id,));
    assert!(ActorRunStateStore::<Test>::get(actor_id).is_none());
    assert!(ActorIdentities::<Test>::get(actor_id).is_none());
    assert!(Actors::actor_hot(actor_id).is_some());
    assert!(ActorProcesses::<Test>::contains_key(actor_id));
    assert!(!ActorControlLocators::<Test>::contains_key(actor_id));
    let crate::LoadedActorStateOf::Active(state) = Actors::load_actor_state(actor_id) else {
      panic!("frame authority is restored");
    };
    assert_eq!(state.hot.cycle_state, CycleState::Idle);
    assert!(state.hot.wakeup_pointer.is_none());
    assert!(state.hot.queue_ticket.is_none());
  });
}

#[cfg(not(feature = "runtime-benchmarks"))]
#[test]
fn activation_and_deactivation_reject_each_legacy_key_before_transition() {
  for locator in [true, false] {
    new_test_ext().execute_with(|| {
      System::set_block_number(1);
      let id = create_system_with(ALICE, manual_schedule(), None, inert_contract_steps());
      let contract = Actors::load_actor_contract(id).unwrap();
      let inject = || {
        if locator {
          ActorControlLocators::<Test>::insert(id, crate::ActorControlLocation::Unsignaled);
        } else {
          // Presence alone must block the transition, even without a decodable primary.
          polkadot_sdk::sp_io::storage::set(
            &ActorUnsignaledControlCells::<Test>::hashed_key_for(id),
            &[0],
          );
        }
      };
      let clear = || {
        ActorControlLocators::<Test>::remove(id);
        ActorUnsignaledControlCells::<Test>::remove(id);
      };
      System::set_block_number(2);
      inject();
      assert!(Actors::load_frame_actor_service_state(id).is_none());
      assert_noop!(
        Actors::deactivate_actor(RuntimeOrigin::root(), id),
        Error::<Test>::ActorInvariant
      );
      clear();
      assert_ok!(Actors::deactivate_actor(RuntimeOrigin::root(), id));
      System::set_block_number(3);
      inject();
      assert_noop!(
        Actors::activate_actor(RuntimeOrigin::root(), id, contract.clone()),
        Error::<Test>::ActorInvariant
      );
      clear();
      assert_ok!(Actors::activate_actor(RuntimeOrigin::root(), id, contract));
      assert!(Actors::load_frame_actor_service_state(id).is_some());
    });
  }
}

#[cfg(not(feature = "runtime-benchmarks"))]
#[test]
fn deactivation_uses_frame_authority_with_canonical_control() {
  new_test_ext().execute_with(|| {
    let actor_id = create_suspended_system_retry(9);
    frame_system::Pallet::<Test>::set_block_number(10);
    run_idle(Weight::MAX);

    assert_ok!(Actors::deactivate_actor(RuntimeOrigin::root(), actor_id));
    assert!(ActorControlLocators::<Test>::get(actor_id).is_none());
    assert!(Actors::actor_hot(actor_id).is_none());
    assert!(
      Actors::actor_control_cell(actor_id)
        .map(|(_, cell)| cell.admission)
        .is_none()
    );
    assert!(matches!(
      Actors::load_actor_state(actor_id),
      crate::LoadedActorStateOf::Dormant(_)
    ));
  });
}

#[cfg(not(feature = "runtime-benchmarks"))]
#[test]
fn authored_ready_close_removes_frame_authority_with_canonical_control() {
  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    let actor_id = create_user_with(
      ALICE,
      Mutability::Mutable,
      manual_schedule(),
      None,
      contract_steps_with_step(make_step(Task::StopCycle)),
    );
    assert_ok!(Actors::manual_trigger(
      RuntimeOrigin::signed(ALICE),
      actor_id
    ));
    assert!(ActorProcesses::<Test>::contains_key(actor_id));
    assert!(!ActorControlLocators::<Test>::contains_key(actor_id));
    frame_system::Pallet::<Test>::set_block_number(2);

    assert_ok!(Actors::close_actor(RuntimeOrigin::signed(ALICE), actor_id));

    assert!(!ActorProcesses::<Test>::contains_key(actor_id));
    assert!(!ActorControlLocators::<Test>::contains_key(actor_id));
    assert!(ActorIdentities::<Test>::get(actor_id).is_none());
    assert!(Actors::actor_hot(actor_id).is_none());
    assert!(matches!(
      Actors::load_actor_state(actor_id),
      crate::LoadedActorStateOf::NotRegistered
    ));
    #[cfg(feature = "try-runtime")]
    assert_ok!(crate::Pallet::<Test>::do_try_state());
  });
}

#[cfg(not(feature = "runtime-benchmarks"))]
#[test]
fn cadenced_waiting_deactivation_invalidates_frame_wakeup_with_canonical_control() {
  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    let actor_id = create_system_with(ALICE, timer_schedule(1), None, inert_contract_steps());
    assert_eq!(scheduled_wakeup_block(actor_id), Some(2));
    assert!(!ActorControlLocators::<Test>::contains_key(actor_id));
    frame_system::Pallet::<Test>::set_block_number(2);

    assert_ok!(Actors::deactivate_actor(RuntimeOrigin::root(), actor_id));

    assert!(ActorProcesses::<Test>::get(actor_id).is_none());
    assert!(!ActorControlLocators::<Test>::contains_key(actor_id));
    assert_eq!(scheduled_wakeup_block(actor_id), None);
    assert!(matches!(
      Actors::load_actor_state(actor_id),
      crate::LoadedActorStateOf::Dormant(_)
    ));
    #[cfg(feature = "try-runtime")]
    assert_ok!(crate::Pallet::<Test>::do_try_state());
  });
}

#[cfg(not(feature = "runtime-benchmarks"))]
#[test]
fn ready_deactivation_consumes_frame_ticket_with_canonical_control() {
  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    let actor_id = create_system_with(
      ALICE,
      manual_schedule(),
      None,
      contract_steps_with_step(make_step(Task::StopCycle)),
    );
    assert_ok!(Actors::manual_trigger(
      RuntimeOrigin::signed(ALICE),
      actor_id
    ));
    assert!(ActorProcesses::<Test>::contains_key(actor_id));
    assert!(!ActorControlLocators::<Test>::contains_key(actor_id));
    frame_system::Pallet::<Test>::set_block_number(2);

    assert_ok!(Actors::deactivate_actor(RuntimeOrigin::root(), actor_id));

    assert!(!ActorProcesses::<Test>::contains_key(actor_id));
    assert!(!ActorControlLocators::<Test>::contains_key(actor_id));
    assert!(Actors::actor_hot(actor_id).is_none());
    assert!(matches!(
      Actors::load_actor_state(actor_id),
      crate::LoadedActorStateOf::Dormant(_)
    ));
    #[cfg(feature = "try-runtime")]
    assert_ok!(crate::Pallet::<Test>::do_try_state());
  });
}

#[test]
fn contract_policy_schedule_deactivation_and_close_cancel_with_typed_reasons() {
  new_test_ext().execute_with(|| {
    let plan_id = create_suspended_system_retry(1);
    frame_system::Pallet::<Test>::reset_events();
    assert_ok!(update_contract_partial!(
      RuntimeOrigin::root(),
      plan_id,
      inert_contract_steps(),
      None,
    ));
    assert!(has_actor_event(|event| matches!(
      event,
      Event::CycleCancelled { actor_id, reason: CancellationReason::ContractReplaced, .. }
        if *actor_id == plan_id
    )));

    let policy_id = create_suspended_system_retry(2);
    frame_system::Pallet::<Test>::reset_events();
    assert_ok!(update_contract_partial!(
      RuntimeOrigin::root(),
      policy_id,
      FundingSourcePolicy::AnyVerifiedIngress
    ));
    assert!(has_actor_event(|event| matches!(
      event,
      Event::CycleCancelled { actor_id, reason: CancellationReason::ContractReplaced, .. }
        if *actor_id == policy_id
    )));

    let schedule_id = create_suspended_system_retry(3);
    frame_system::Pallet::<Test>::reset_events();
    assert_ok!(update_contract_partial!(
      RuntimeOrigin::root(),
      schedule_id,
      Schedule {
        trigger: Trigger::manual(),
        cooldown_blocks: 1,
      },
      None
    ));
    assert!(has_actor_event(|event| matches!(
      event,
      Event::CycleCancelled { actor_id, reason: CancellationReason::ContractReplaced, .. }
        if *actor_id == schedule_id
    )));

    let deactivate_id = create_suspended_system_retry(4);
    frame_system::Pallet::<Test>::reset_events();
    assert_ok!(Actors::deactivate_actor(RuntimeOrigin::root(), deactivate_id));
    let deactivate_events: Vec<_> = frame_system::Pallet::<Test>::events()
      .into_iter()
      .filter_map(|record| match record.event {
        RuntimeEvent::Actors(event) => Some(event),
        _ => None,
      })
      .collect();
    assert!(matches!(deactivate_events[0], Event::CycleCancelled { actor_id, reason: CancellationReason::Deactivated, .. } if actor_id == deactivate_id));
    assert!(matches!(deactivate_events[1], Event::CycleSummary { actor_id, .. } if actor_id == deactivate_id));
    assert!(matches!(deactivate_events[2], Event::ActorDeactivated { actor_id } if actor_id == deactivate_id));

    let close_id = create_suspended_system_retry(5);
    let sovereign = sovereign_account(close_id);
    let balance_before = native_balance(&sovereign);
    frame_system::Pallet::<Test>::reset_events();
    assert_ok!(Actors::close_actor(RuntimeOrigin::root(), close_id));
    assert_eq!(native_balance(&sovereign), balance_before);
    let close_events: Vec<_> = frame_system::Pallet::<Test>::events()
      .into_iter()
      .filter_map(|record| match record.event {
        RuntimeEvent::Actors(event) => Some(event),
        _ => None,
      })
      .collect();
    assert!(matches!(close_events[0], Event::CycleCancelled { actor_id, reason: CancellationReason::Closing(CloseReason::OwnerInitiated), .. } if actor_id == close_id));
    assert!(matches!(close_events[1], Event::CycleSummary { actor_id, .. } if actor_id == close_id));
    assert!(matches!(close_events[2], Event::ActorClosed { actor_id, reason: CloseReason::OwnerInitiated } if actor_id == close_id));
  });
}

#[test]
fn window_expiry_cancels_while_failure_cutoff_finalizes_before_close() {
  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    setup_temporary_retry_pool();
    let window_id = create_system_with(
      ALICE,
      Schedule {
        trigger: Trigger::manual(),
        cooldown_blocks: 200,
      },
      Some(ScheduleWindow { start: 1, end: 101 }),
      temporary_retry_swap_plan(),
    );
    fund_native(window_id, 100);
    set_temporary_dex_failure(true);
    assert_ok!(Actors::manual_trigger(RuntimeOrigin::signed(ALICE), window_id));
    run_idle(Weight::MAX);
    frame_system::Pallet::<Test>::reset_events();
    run_canonical_reentry_at(102, Weight::MAX);
    let expiry_events: Vec<_> = frame_system::Pallet::<Test>::events()
      .into_iter()
      .filter_map(|record| match record.event {
        RuntimeEvent::Actors(event) => Some(event),
        _ => None,
      })
      .collect();
    assert!(matches!(expiry_events[0], Event::CycleCancelled { actor_id, reason: CancellationReason::Closing(CloseReason::WindowExpired), .. } if actor_id == window_id));
    assert!(matches!(expiry_events[1], Event::CycleSummary { actor_id, .. } if actor_id == window_id));
    assert!(matches!(expiry_events[2], Event::ActorClosed { actor_id, reason: CloseReason::WindowExpired } if actor_id == window_id));

    let cutoff_id = create_suspended_system_retry(103);
    let first_due = Actors::actor_run_state(cutoff_id)
      .expect("first suspended retry")
      .eligible_at;
    run_canonical_reentry_at(first_due, Weight::MAX);
    let cutoff_due = Actors::actor_run_state(cutoff_id)
      .expect("second suspended retry")
      .eligible_at;
    frame_system::Pallet::<Test>::reset_events();
    run_canonical_reentry_at(cutoff_due, Weight::MAX);
    let cutoff_events: Vec<_> = frame_system::Pallet::<Test>::events()
      .into_iter()
      .filter_map(|record| match record.event {
        RuntimeEvent::Actors(event) => Some(event),
        _ => None,
      })
      .collect();
    assert!(matches!(cutoff_events[0], Event::CycleContinued { actor_id, .. } if actor_id == cutoff_id));
    assert!(!cutoff_events.iter().any(|event| matches!(
      event,
      Event::CycleCancelled { actor_id, .. } if *actor_id == cutoff_id
    )));
    let summary_index = cutoff_events
      .iter()
      .position(|event| matches!(event, Event::CycleSummary { actor_id, result: CycleResult::Failed, .. } if *actor_id == cutoff_id))
      .expect("terminal summary");
    let close_index = cutoff_events
      .iter()
      .position(|event| matches!(event, Event::ActorClosed { actor_id, reason: CloseReason::ConsecutiveFailures } if *actor_id == cutoff_id))
      .expect("terminal close");
    assert!(summary_index < close_index);
  });
}

#[test]
fn user_immutable_manual_source_changes_readiness_without_mutating_contract() {
  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    let actor_id = create_user_with(
      ALICE,
      Mutability::Immutable,
      manual_schedule(),
      None,
      transfer_contract_steps(BOB, 1),
    );
    fund_native(actor_id, 1_000);
    let contract_before = Actors::load_actor_contract(actor_id).expect("immutable contract");
    assert_ok!(Actors::manual_trigger(
      RuntimeOrigin::signed(ALICE),
      actor_id
    ));
    assert!(Actors::pending_signal(actor_id));
    assert_eq!(Actors::load_actor_contract(actor_id), Some(contract_before));
    run_idle(Weight::MAX);
    assert_eq!(
      Actors::active_actor_view(actor_id)
        .expect("immutable actor remains")
        .cycle_nonce,
      1
    );
  });
}

#[test]
fn user_immutable_rejects_every_owner_mutation_and_close_path() {
  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    let actor_id = create_user_with(
      ALICE,
      Mutability::Immutable,
      manual_schedule(),
      None,
      transfer_contract_steps(BOB, 1),
    );
    assert_noop!(
      Actors::pause_actor(RuntimeOrigin::signed(ALICE), actor_id),
      polkadot_sdk::sp_runtime::DispatchError::BadOrigin
    );
    assert_noop!(
      Actors::resume_actor(RuntimeOrigin::signed(ALICE), actor_id),
      polkadot_sdk::sp_runtime::DispatchError::BadOrigin
    );
    let replacement = transfer_contract_steps(CHARLIE, 1);
    assert_noop!(
      update_contract_partial!(RuntimeOrigin::signed(ALICE), actor_id, replacement, None,),
      Error::<Test>::ImmutableActor
    );
    assert_noop!(
      replace_auto_close(RuntimeOrigin::signed(ALICE), actor_id, Some(2)),
      Error::<Test>::ImmutableActor
    );
    assert_noop!(
      Actors::deactivate_actor(RuntimeOrigin::signed(ALICE), actor_id),
      Error::<Test>::ImmutableActor
    );
    assert_noop!(
      Actors::cancel_run(RuntimeOrigin::signed(ALICE), actor_id),
      Error::<Test>::ImmutableActor
    );
    assert_noop!(
      Actors::close_actor(RuntimeOrigin::signed(ALICE), actor_id),
      Error::<Test>::ImmutableActor
    );
    let retained = Actors::active_actor_view(actor_id).expect("immutable actor remains active");
    assert_eq!(retained.mutability, Mutability::Immutable);
    assert_eq!(retained.cycle_nonce, 0);
  });
}

#[test]
fn update_contract_rejects_mint_for_user_actor() {
  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    let actor_id = create_user_with(
      ALICE,
      Mutability::Mutable,
      manual_schedule(),
      None,
      transfer_contract_steps(BOB, 1),
    );
    let replacement = contract_steps_with_step(make_step(Task::Mint {
      asset: TestAsset::Native,
      amount: AmountResolution::Fixed(1),
    }));
    assert_noop!(
      update_contract_partial!(RuntimeOrigin::signed(ALICE), actor_id, replacement, None,),
      Error::<Test>::MintNotAllowedForUserActor
    );
  });
}

#[test]
fn permissionless_sweep_many_closes_multiple_and_reports_counts() {
  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    let user_a_prefunded = user_prefunding_requirement(&transfer_contract_steps(BOB, 1));
    let user_b_prefunded = user_prefunding_requirement(&transfer_contract_steps(ALICE, 1));
    let user_a = create_user_with(
      ALICE,
      Mutability::Mutable,
      manual_schedule(),
      None,
      transfer_contract_steps(BOB, 1),
    );
    let user_b = create_user_with(
      BOB,
      Mutability::Mutable,
      manual_schedule(),
      None,
      transfer_contract_steps(ALICE, 1),
    );
    let _ = (user_a_prefunded, user_b_prefunded);
    set_actor_cycle_nonce_coherent(user_a, u64::MAX);
    set_actor_cycle_nonce_coherent(user_b, u64::MAX);
    let system_alive = create_system_with(
      ALICE,
      manual_schedule(),
      None,
      transfer_contract_steps(BOB, 1),
    );
    let sweep_ids: BoundedVec<u64, <Test as crate::Config>::MaxSweepBatch> =
      BoundedVec::try_from(vec![user_a, user_b, system_alive]).expect("batch fits");
    assert_ok!(Actors::permissionless_sweep_many(
      RuntimeOrigin::signed(CHARLIE),
      sweep_ids,
    ));
    assert!(Actors::active_actor_view(user_a).is_none());
    assert!(Actors::active_actor_view(user_b).is_none());
    assert!(Actors::active_actor_view(system_alive).is_some());
    assert!(has_actor_event(|event| {
      matches!(
        event,
        Event::SweepBatchProcessed {
          requested: 3,
          closed: 2,
          alive: 1,
          missing: 0,
        }
      )
    }));
  });
}

#[test]
fn permissionless_sweep_many_rolls_back_prior_closes_on_late_failure() {
  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    let user_a_prefunded = user_prefunding_requirement(&transfer_contract_steps(BOB, 1));
    let user_b_prefunded = user_prefunding_requirement(&transfer_contract_steps(ALICE, 1));
    let user_a = create_user_with(
      ALICE,
      Mutability::Mutable,
      manual_schedule(),
      None,
      transfer_contract_steps(BOB, 1),
    );
    let user_b = create_user_with(
      BOB,
      Mutability::Mutable,
      manual_schedule(),
      None,
      transfer_contract_steps(ALICE, 1),
    );
    let _ = (user_a_prefunded, user_b_prefunded);
    set_actor_cycle_nonce_coherent(user_a, u64::MAX);
    set_actor_cycle_nonce_coherent(user_b, u64::MAX);
    OwnerSlotBitmaps::<Test>::remove(BOB);
    let sweep_ids: BoundedVec<u64, <Test as crate::Config>::MaxSweepBatch> =
      BoundedVec::try_from(vec![user_a, user_b]).expect("batch fits");
    let root_before = polkadot_sdk::sp_io::storage::root(StateVersion::V1);
    let events_before = System::events();

    assert_noop!(
      Actors::permissionless_sweep_many(RuntimeOrigin::signed(CHARLIE), sweep_ids),
      Error::<Test>::InvalidOwnerSlot
    );
    assert!(Actors::active_actor_view(user_a).is_some());
    assert!(Actors::active_actor_view(user_b).is_some());
    assert_eq!(System::events(), events_before);
    assert_eq!(
      polkadot_sdk::sp_io::storage::root(StateVersion::V1),
      root_before
    );
  });
}

#[test]
fn percentage_of_current_uses_preservable_native_balance_for_user() {
  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    let task = Task::Transfer {
      to: BOB,
      asset: TestAsset::Native,
      amount: AmountResolution::Percent(Perbill::one()),
    };
    let contract_steps = contract_steps_with_step(make_step(task.clone()));
    let pipeline_fee = pipeline_opening_fee(&contract_steps);
    let actor_id = create_user_with(
      ALICE,
      Mutability::Mutable,
      percentage_trigger_schedule(),
      None,
      contract_steps,
    );
    let actor = sovereign_account(actor_id);
    let funding = 500;
    fund_native(actor_id, funding);
    let expected_action_fee =
      <TestWeightToFee as polkadot_sdk::sp_weights::WeightToFee>::weight_to_fee(
        &Actors::weight_upper_bound(&task),
      );
    let actor_before = native_balance(&actor);
    let expected_transfer = actor_before
      .saturating_sub(address_event_trigger_fee())
      .saturating_sub(pipeline_fee)
      .saturating_sub(expected_action_fee)
      .saturating_sub(TestMinUserBalance::get());
    let bob_before = native_balance(&BOB);
    signal_percentage_trigger(actor_id, TestAsset::Native);
    run_idle(Weight::MAX);
    assert_eq!(
      native_balance(&BOB),
      bob_before.saturating_add(expected_transfer)
    );
    assert_eq!(native_balance(&actor), TestMinUserBalance::get());
    assert!(expected_transfer > 0);
  });
}

#[test]
fn actor_not_found_on_nonexistent_id() {
  new_test_ext().execute_with(|| {
    assert_noop!(
      Actors::pause_actor(RuntimeOrigin::signed(ALICE), 999),
      Error::<Test>::ActorNotFound
    );
  });
}

#[test]
fn actor_id_overflow_at_max() {
  new_test_ext().execute_with(|| {
    NextActorId::<Test>::put(u64::MAX);
    assert_noop!(
      Actors::create_user_actor(
        RuntimeOrigin::signed(ALICE),
        Mutability::Mutable,
        user_active_contract(manual_schedule(), None, transfer_contract_steps(BOB, 10)),
      ),
      Error::<Test>::ActorIdOverflow
    );
  });
}

#[cfg(not(feature = "runtime-benchmarks"))]
#[test]
fn actor_id_collision_check_uses_frame_authority_with_canonical_control() {
  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    let actor_id = create_system_with(ALICE, manual_schedule(), None, inert_contract_steps());
    assert!(Actors::active_actor_exists(actor_id));

    let next_actor_id = NextActorId::<Test>::get();
    NextActorId::<Test>::put(actor_id);
    assert_noop!(
      Actors::create_system_actor(
        RuntimeOrigin::root(),
        ALICE,
        Mutability::Mutable,
        system_active_contract(manual_schedule(), None, inert_contract_steps()),
      ),
      Error::<Test>::ActorIdOccupied
    );
    NextActorId::<Test>::put(next_actor_id);
    assert!(Actors::active_actor_exists(actor_id));
    #[cfg(feature = "try-runtime")]
    assert_ok!(crate::Pallet::<Test>::do_try_state());
  });
}

#[test]
fn actor_id_collision_rejects_each_orphan_canonical_partition_without_writes() {
  for partition in 0..2 {
    for actor_type in [ActorType::User, ActorType::System] {
      new_test_ext().execute_with(|| {
        let source = create_suspended_system_retry(1);
        let target = NextActorId::<Test>::get();
        match partition {
          0 => ActorRunStateStore::<Test>::insert(
            target,
            ActorRunStateStore::<Test>::get(source).expect("source Run state"),
          ),
          1 => ActorContractHeads::<Test>::insert(
            target,
            ActorContractHeads::<Test>::get(source).expect("source Contract head"),
          ),
          _ => unreachable!(),
        }
        assert!(!ActorControlLocators::<Test>::contains_key(target));
        assert!(!ActorIdentities::<Test>::contains_key(target));
        assert_noop!(
          match actor_type {
            ActorType::User =>
              Actors::create_user_actor(RuntimeOrigin::signed(ALICE), Mutability::Mutable, None),
            ActorType::System =>
              Actors::create_system_actor(RuntimeOrigin::root(), ALICE, Mutability::Mutable, None),
          },
          Error::<Test>::ActorIdOccupied
        );
      });
    }
  }
}

#[cfg(feature = "try-runtime")]
#[test]
fn dormant_immutable_system_audit_requires_genesis_authority() {
  new_test_ext().execute_with(|| {
    let actor_id = Actors::next_actor_id();
    assert_ok!(Actors::create_system_actor(
      RuntimeOrigin::root(),
      ALICE,
      Mutability::Mutable,
      None
    ));
    assert_ok!(Actors::do_try_state());
    crate::ActorSemanticStates::<Test>::mutate(actor_id, |semantic| {
      let Some(crate::ActorSemanticState::Dormant(record)) = semantic else {
        panic!("Dormant semantic authority exists");
      };
      record.identity.mutability = Mutability::Immutable;
    });
    ActorIdentities::<Test>::mutate(actor_id, |identity| {
      identity
        .as_mut()
        .expect("Dormant scalar identity exists")
        .mutability = Mutability::Immutable;
    });
    let before = polkadot_sdk::sp_io::storage::root(StateVersion::V1);
    assert_eq!(
      Actors::do_try_state(),
      Err(polkadot_sdk::sp_runtime::TryRuntimeError::Other(
        "Immutable Dormant System Actor is not declared by genesis",
      )),
    );
    assert_eq!(polkadot_sdk::sp_io::storage::root(StateVersion::V1), before);
  });
}

#[test]
fn duplicate_dormant_and_active_identity_rejects_eligibility_and_close() {
  new_test_ext().execute_with(|| {
    let actor_id = create_system_with(ALICE, manual_schedule(), None, inert_contract_steps());
    let identity = Actors::actor_identity(actor_id).expect("active identity");
    ActorIdentities::<Test>::insert(actor_id, identity);
    let before = polkadot_sdk::sp_io::storage::root(StateVersion::V1);
    assert_eq!(
      Actors::actor_eligibility(actor_id),
      Err(ActorClassificationError::ActorInvariant)
    );
    assert!(Actors::actor_identity(actor_id).is_none());
    assert_noop!(
      Actors::close_actor(RuntimeOrigin::root(), actor_id),
      Error::<Test>::ActorInvariant
    );
    assert_noop!(
      Actors::resume_actor(RuntimeOrigin::root(), actor_id),
      Error::<Test>::ActorInvariant
    );
    assert_eq!(polkadot_sdk::sp_io::storage::root(StateVersion::V1), before);
  });
}

#[test]
fn eligibility_rejects_foreign_run_state_in_nonrunning_states() {
  for identity_state in 0..3 {
    new_test_ext().execute_with(|| {
      let source = create_suspended_system_retry(1);
      let target = NextActorId::<Test>::get();
      match identity_state {
        0 => assert_eq!(eligibility(target), ActorEligibility::NotRegistered),
        1 => {
          assert_ok!(Actors::create_system_actor(
            RuntimeOrigin::root(),
            BOB,
            Mutability::Mutable,
            None
          ));
          assert_eq!(eligibility(target), ActorEligibility::Dormant);
        }
        2 => {
          assert_eq!(
            create_system_with(BOB, manual_schedule(), None, inert_contract_steps()),
            target
          );
          assert!(matches!(eligibility(target), ActorEligibility::Active(_)));
        }
        _ => unreachable!(),
      }
      ActorRunStateStore::<Test>::insert(
        target,
        ActorRunStateStore::<Test>::get(source).expect("source Run state"),
      );
      assert!(ActorRunStateStore::<Test>::get(target).is_some());
      let before = polkadot_sdk::sp_io::storage::root(StateVersion::V1);
      assert_eq!(
        Actors::actor_eligibility(target),
        Err(ActorClassificationError::ActorInvariant)
      );
      assert_noop!(
        Actors::resume_actor(RuntimeOrigin::root(), target),
        Error::<Test>::ActorInvariant
      );
      assert_eq!(polkadot_sdk::sp_io::storage::root(StateVersion::V1), before);
    });
  }
}

#[test]
fn control_authority_matrix_is_class_mutability_and_breaker_complete() {
  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    let actors = [
      (
        create_user_with(
          ALICE,
          Mutability::Mutable,
          manual_schedule(),
          None,
          inert_contract_steps(),
        ),
        ActorType::User,
      ),
      (
        create_user_with(
          ALICE,
          Mutability::Immutable,
          timer_schedule(2),
          None,
          inert_contract_steps(),
        ),
        ActorType::User,
      ),
      (
        create_system_with_mutability(
          ALICE,
          Mutability::Mutable,
          manual_schedule(),
          None,
          inert_contract_steps(),
        ),
        ActorType::System,
      ),
      (
        create_system_with_mutability(
          ALICE,
          Mutability::Immutable,
          timer_schedule(2),
          None,
          inert_contract_steps(),
        ),
        ActorType::System,
      ),
    ];

    for breaker in [false, true] {
      GlobalCircuitBreaker::<Test>::put(breaker);
      for (actor_id, actor_type) in actors {
        let actor = Actors::active_actor_view(actor_id).expect("matrix actor exists");
        assert_ok!(Actors::ensure_control_origin(
          RuntimeOrigin::signed(ALICE),
          &actor,
        ));
        assert_noop!(
          Actors::ensure_control_origin(RuntimeOrigin::signed(BOB), &actor),
          Error::<Test>::NotOwner
        );
        if actor_type == ActorType::System {
          assert_ok!(Actors::ensure_control_origin(RuntimeOrigin::root(), &actor));
        } else {
          assert_noop!(
            Actors::ensure_control_origin(RuntimeOrigin::root(), &actor),
            Error::<Test>::NotGovernance
          );
        }
      }
    }
  });
}

#[test]
fn not_owner_on_foreign_actor() {
  new_test_ext().execute_with(|| {
    let actor_id = create_user_with(
      ALICE,
      Mutability::Mutable,
      manual_schedule(),
      None,
      transfer_contract_steps(BOB, 10),
    );
    assert_noop!(
      Actors::pause_actor(RuntimeOrigin::signed(BOB), actor_id),
      Error::<Test>::NotOwner
    );
  });
}

#[test]
fn not_governance_on_user_actor_via_root() {
  new_test_ext().execute_with(|| {
    let actor_id = create_user_with(
      ALICE,
      Mutability::Mutable,
      manual_schedule(),
      None,
      transfer_contract_steps(BOB, 10),
    );
    assert_noop!(
      Actors::pause_actor(RuntimeOrigin::root(), actor_id),
      Error::<Test>::NotGovernance
    );
  });
}

#[test]
fn governance_can_manage_system_actor_control_surface() {
  new_test_ext().execute_with(|| {
    let actor_id = create_system_with(ALICE, manual_schedule(), None, inert_contract_steps());
    assert_ok!(Actors::pause_actor(RuntimeOrigin::root(), actor_id));
    assert_eq!(
      Actors::active_actor_view(actor_id)
        .expect("system actor")
        .lifecycle,
      ActiveLifecycle::Paused
    );
    frame_system::Pallet::<Test>::set_block_number(2);
    assert_ok!(Actors::resume_actor(RuntimeOrigin::root(), actor_id));
    assert_eq!(
      Actors::active_actor_view(actor_id)
        .expect("system actor")
        .lifecycle,
      ActiveLifecycle::Active
    );
    assert_ok!(Actors::manual_trigger(RuntimeOrigin::root(), actor_id));
    assert!(
      Actors::active_actor_view(actor_id)
        .expect("system actor")
        .pending_signal
    );
    let updated_schedule = timer_schedule(3);
    frame_system::Pallet::<Test>::set_block_number(3);
    assert_ok!(update_contract_partial!(
      RuntimeOrigin::root(),
      actor_id,
      updated_schedule.clone(),
      None,
    ));
    let updated_view = Actors::active_actor_view(actor_id).expect("system actor");
    assert_eq!(updated_view.trigger, updated_schedule.trigger);
    assert_eq!(
      updated_view.cooldown_blocks,
      updated_schedule.cooldown_blocks
    );
    mutate_actor_hot_coherent(actor_id, |hot| hot.unsuccessful_attempt_streak = 2);
    frame_system::Pallet::<Test>::set_block_number(4);
    let updated_plan = transfer_contract_steps(BOB, 1);
    assert_ok!(update_contract_partial!(
      RuntimeOrigin::root(),
      actor_id,
      updated_plan.clone(),
      None,
    ));
    let updated = Actors::active_actor_view(actor_id).expect("system actor");
    assert_eq!(updated.steps, updated_plan);
    assert_eq!(updated.unsuccessful_attempt_streak, 0);
    frame_system::Pallet::<Test>::set_block_number(5);
    assert_ok!(replace_auto_close(RuntimeOrigin::root(), actor_id, Some(5),));
    assert_eq!(
      Actors::active_actor_view(actor_id)
        .expect("system actor")
        .auto_close_at_cycle_nonce,
      Some(5)
    );
    frame_system::Pallet::<Test>::set_block_number(6);
    assert_ok!(replace_auto_close(RuntimeOrigin::root(), actor_id, Some(7),));
    assert_eq!(
      Actors::active_actor_view(actor_id)
        .expect("system actor")
        .auto_close_at_cycle_nonce,
      Some(7)
    );
    assert_ok!(Actors::close_actor(RuntimeOrigin::root(), actor_id));
    assert!(Actors::active_actor_view(actor_id).is_none());
  });
}

#[test]
fn resume_on_active_is_an_exact_noop() {
  new_test_ext().execute_with(|| {
    let actor_id = create_system_with(
      ALICE,
      manual_schedule(),
      None,
      transfer_contract_steps(BOB, 10),
    );
    let before = Actors::active_actor_view(actor_id).expect("actor exists");
    System::reset_events();
    assert_ok!(Actors::resume_actor(RuntimeOrigin::signed(ALICE), actor_id));
    assert_eq!(Actors::active_actor_view(actor_id), Some(before));
    assert!(System::events().is_empty());
  });
}

#[test]
fn pause_on_paused_is_an_exact_noop() {
  new_test_ext().execute_with(|| {
    let actor_id = create_system_with(
      ALICE,
      manual_schedule(),
      None,
      transfer_contract_steps(BOB, 10),
    );
    assert_ok!(Actors::pause_actor(RuntimeOrigin::signed(ALICE), actor_id));
    frame_system::Pallet::<Test>::set_block_number(1);
    let before = Actors::active_actor_view(actor_id).expect("actor exists");
    System::reset_events();
    assert_ok!(Actors::pause_actor(RuntimeOrigin::signed(ALICE), actor_id));
    assert_eq!(Actors::active_actor_view(actor_id), Some(before));
    assert!(System::events().is_empty());
  });
}

#[test]
fn already_paused_on_manual_trigger() {
  new_test_ext().execute_with(|| {
    let actor_id = create_system_with(
      ALICE,
      manual_schedule(),
      None,
      transfer_contract_steps(BOB, 10),
    );
    assert_ok!(Actors::pause_actor(RuntimeOrigin::signed(ALICE), actor_id));
    assert_noop!(
      Actors::manual_trigger(RuntimeOrigin::signed(ALICE), actor_id),
      Error::<Test>::ActorPaused
    );
  });
}

#[test]
fn governance_updates_active_actor_limit_and_creation_respects_it() {
  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    let old_limit: u32 = <<Test as crate::Config>::MaxActiveActors as Get<u32>>::get()
      .min(<<Test as crate::Config>::MaxQueueLength as Get<u32>>::get());
    assert_eq!(Actors::configured_active_actor_limit(), old_limit);
    assert_ok!(Actors::set_active_actor_limit(RuntimeOrigin::root(), 2));
    assert!(has_actor_event(|event| {
      matches!(
        event,
        Event::ActiveActorLimitSet {
          old_limit: prev,
          new_limit: 2,
        } if *prev == old_limit
      )
    }));
    frame_system::Pallet::<Test>::reset_events();
    assert_ok!(Actors::set_active_actor_limit(RuntimeOrigin::root(), 2));
    assert!(frame_system::Pallet::<Test>::events().is_empty());
    let _ = create_system_with(
      ALICE,
      manual_schedule(),
      None,
      transfer_contract_steps(BOB, 1),
    );
    let _ = create_system_with(
      ALICE,
      manual_schedule(),
      None,
      transfer_contract_steps(BOB, 1),
    );
    assert_noop!(
      Actors::create_system_actor(
        RuntimeOrigin::root(),
        ALICE,
        Mutability::Mutable,
        system_active_contract(manual_schedule(), None, transfer_contract_steps(BOB, 1)),
      ),
      Error::<Test>::ActiveActorCapacityExceeded
    );
  });
}

#[test]
fn active_actor_limit_update_validates_bounds() {
  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    let _ = create_system_with(
      ALICE,
      manual_schedule(),
      None,
      transfer_contract_steps(BOB, 1),
    );
    let _ = create_system_with(
      ALICE,
      manual_schedule(),
      None,
      transfer_contract_steps(BOB, 1),
    );
    assert_noop!(
      Actors::set_active_actor_limit(RuntimeOrigin::root(), 1),
      Error::<Test>::ActiveActorLimitBelowCurrent
    );
    assert_noop!(
      Actors::set_active_actor_limit(RuntimeOrigin::root(), 0),
      Error::<Test>::ActiveActorLimitTooLow
    );
    assert_noop!(
      Actors::set_active_actor_limit(RuntimeOrigin::root(), u32::MAX),
      Error::<Test>::ActiveActorLimitTooHigh
    );
    assert_noop!(
      Actors::set_active_actor_limit(
        RuntimeOrigin::root(),
        <<Test as crate::Config>::MaxQueueLength as Get<u32>>::get().saturating_add(1),
      ),
      Error::<Test>::ActiveActorLimitExceedsQueueCapacity
    );
    crate::ActiveActorLimit::<Test>::put(0);
    assert_eq!(Actors::effective_active_actor_limit(), 0);
    assert_noop!(
      Actors::create_system_actor(
        RuntimeOrigin::root(),
        ALICE,
        Mutability::Mutable,
        system_active_contract(manual_schedule(), None, transfer_contract_steps(BOB, 1)),
      ),
      Error::<Test>::ActiveActorCapacityExceeded
    );
    #[cfg(feature = "try-runtime")]
    assert!(crate::Pallet::<Test>::do_try_state().is_err());
  });
}

#[test]
fn invalid_schedule_window_end_before_start() {
  new_test_ext().execute_with(|| {
    let window = ScheduleWindow {
      start: 100,
      end: 50,
    };
    assert_noop!(
      Actors::create_user_actor(
        RuntimeOrigin::signed(ALICE),
        Mutability::Mutable,
        user_active_contract(
          manual_schedule(),
          Some(window),
          transfer_contract_steps(BOB, 10)
        ),
      ),
      Error::<Test>::InvalidScheduleWindow
    );
  });
}

#[test]
fn schedule_window_requires_an_exact_end_plus_one_terminal_block() {
  new_test_ext().execute_with(|| {
    let window = ScheduleWindow {
      start: u64::MAX - 100,
      end: u64::MAX,
    };
    assert_noop!(
      Actors::create_user_actor(
        RuntimeOrigin::signed(ALICE),
        Mutability::Mutable,
        user_active_contract(
          manual_schedule(),
          Some(window),
          transfer_contract_steps(BOB, 10),
        ),
      ),
      Error::<Test>::InvalidScheduleWindow
    );
  });
}

#[test]
fn in_progress_window_is_admissible_when_now_is_inside() {
  new_test_ext().execute_with(|| {
    // Section 7.3.3: an in-progress window (start <= now <= end) is admissible;
    // only an already-expired window (end < now) is rejected.
    frame_system::Pallet::<Test>::set_block_number(50);
    let window = ScheduleWindow {
      start: 10,
      end: 200,
    };
    prefund_active_user_creation(ALICE, &transfer_contract_steps(BOB, 10));
    assert_ok!(Actors::create_user_actor(
      RuntimeOrigin::signed(ALICE),
      Mutability::Mutable,
      user_active_contract(
        manual_schedule(),
        Some(window),
        transfer_contract_steps(BOB, 10),
      ),
    ));
  });
}

#[test]
fn already_expired_window_is_rejected() {
  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(300);
    let window = ScheduleWindow {
      start: 10,
      end: 200,
    };
    assert_noop!(
      Actors::create_user_actor(
        RuntimeOrigin::signed(ALICE),
        Mutability::Mutable,
        user_active_contract(
          manual_schedule(),
          Some(window),
          transfer_contract_steps(BOB, 10),
        ),
      ),
      Error::<Test>::InvalidScheduleWindow
    );
  });
}

#[test]
fn inclusive_window_span_exact_minimum_is_admissible() {
  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    // Inclusive span: end - start + 1 >= MinWindowLength (100). start 1, end 100
    // has span 100 and is admissible; start 1, end 99 has span 99 and is rejected.
    prefund_active_user_creation(ALICE, &transfer_contract_steps(BOB, 10));
    assert_ok!(Actors::create_user_actor(
      RuntimeOrigin::signed(ALICE),
      Mutability::Mutable,
      user_active_contract(
        manual_schedule(),
        Some(ScheduleWindow { start: 1, end: 100 }),
        transfer_contract_steps(BOB, 10),
      ),
    ));
    assert_noop!(
      Actors::create_user_actor(
        RuntimeOrigin::signed(BOB),
        Mutability::Mutable,
        user_active_contract(
          manual_schedule(),
          Some(ScheduleWindow { start: 1, end: 99 }),
          transfer_contract_steps(CHARLIE, 10),
        ),
      ),
      Error::<Test>::InvalidScheduleWindow
    );
  });
}

#[test]
fn future_window_terminal_and_exact_next_block_reject_overflow_without_mutation() {
  new_test_ext().execute_with(|| {
    let max = u64::MAX;
    frame_system::Pallet::<Test>::set_block_number(max - 101);
    let actor_id = create_system_with(
      ALICE,
      manual_schedule(),
      Some(ScheduleWindow {
        start: max - 100,
        end: max - 1,
      }),
      inert_contract_steps(),
    );
    assert_eq!(
      Actors::actor_hot(actor_id).expect("hot").terminal_at,
      Some(max)
    );
    #[cfg(feature = "try-runtime")]
    assert_ok!(crate::Pallet::<Test>::do_try_state());
  });

  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(u64::MAX);
    let before = polkadot_sdk::sp_io::storage::root(StateVersion::V1);
    assert_noop!(
      Actors::create_system_actor(
        RuntimeOrigin::root(),
        ALICE,
        Mutability::Mutable,
        system_active_contract(manual_schedule(), None, inert_contract_steps()),
      ),
      Error::<Test>::SchedulerIndexExhausted
    );
    assert_eq!(polkadot_sdk::sp_io::storage::root(StateVersion::V1), before);
  });
}

#[test]
fn mint_works_for_system_actor() {
  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    let contract_steps = contract_steps_with_step(make_step(Task::Mint {
      asset: TestAsset::Native,
      amount: AmountResolution::Fixed(500),
    }));
    let actor_id = create_system_with(ALICE, manual_schedule(), None, contract_steps);
    let actor = sovereign_account(actor_id);
    // Mint on empty account works — mint policy skips source-balance check
    let before = native_balance(&actor);
    assert_ok!(Actors::manual_trigger(RuntimeOrigin::signed(ALICE), actor_id));
    run_idle(Weight::MAX);
    assert_eq!(native_balance(&actor), before + 500);
    assert!(has_actor_event(|e| matches!(
      e,
      Event::MintExecuted { actor_id: id, asset: TestAsset::Native, amount: 500, .. } if *id == actor_id
    )));
  });
}

#[test]
fn mint_percentage_of_current_uses_target_not_preservable_surface() {
  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    let asset = TestAsset::Local(5);
    let contract_steps = contract_steps_with_step(make_step(Task::Mint {
      asset,
      amount: AmountResolution::Percent(Perbill::from_percent(50)),
    }));
    let actor_id = create_system_with(ALICE, manual_schedule(), None, contract_steps);
    let actor = sovereign_account(actor_id);
    set_asset_balance(&actor, asset, 100);

    assert_ok!(Actors::manual_trigger(RuntimeOrigin::root(), actor_id));
    run_idle(Weight::MAX);

    assert_eq!(asset_balance(&actor, asset), 150);
    assert!(has_actor_event(|event| matches!(
      event,
      Event::MintExecuted {
        actor_id: id,
        asset: minted_asset,
        amount: 50,
        ..
      } if *id == actor_id && *minted_asset == asset
    )));
  });
}

#[test]
fn invalid_schedule_window_too_short() {
  new_test_ext().execute_with(|| {
    // MinWindowLength = 100 in mock
    let window = ScheduleWindow { start: 10, end: 50 };
    assert_noop!(
      Actors::create_user_actor(
        RuntimeOrigin::signed(ALICE),
        Mutability::Mutable,
        user_active_contract(
          manual_schedule(),
          Some(window),
          transfer_contract_steps(BOB, 10)
        ),
      ),
      Error::<Test>::InvalidScheduleWindow
    );
  });
}

#[test]
fn manual_readiness_mutates_hot_state_without_rewriting_contract() {
  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    let actor_id = create_system_with(ALICE, manual_schedule(), None, inert_contract_steps());
    let contract_before = Actors::actor_contract(actor_id).expect("actor contract exists");

    assert_ok!(Actors::manual_trigger(
      RuntimeOrigin::signed(ALICE),
      actor_id
    ));

    assert!(
      Actors::actor_hot(actor_id)
        .expect("actor hot state exists")
        .pending_signal
    );
    assert_eq!(Actors::actor_contract(actor_id), Some(contract_before));
  });
}

#[test]
fn active_actors_set_maintains_integrity() {
  new_test_ext().execute_with(|| {
    System::set_block_number(1);
    let schedule = timer_schedule(1);
    let inert_plan = inert_contract_steps();
    for _ in 0..3 {
      assert_ok!(Actors::create_system_actor(
        RuntimeOrigin::root(),
        ALICE,
        Mutability::Mutable,
        system_active_contract(schedule.clone(), None, inert_plan.clone()),
      ));
    }
    assert_eq!(ActorProcesses::<Test>::iter_keys().count(), 3);
    assert!(Actors::active_actor_view(0).is_some());
    assert!(Actors::active_actor_view(1).is_some());
    assert!(Actors::active_actor_view(2).is_some());
    let inst = Actors::active_actor_view(1).unwrap();
    let _ = Balances::deposit_creating(&inst.sovereign_account, 1_000_000);
    assert_ok!(Actors::close_actor(RuntimeOrigin::root(), 1));
    assert_eq!(ActorProcesses::<Test>::iter_keys().count(), 2);
    assert!(Actors::active_actor_view(0).is_some());
    assert!(Actors::active_actor_view(2).is_some());
    assert!(Actors::active_actor_view(1).is_none());
  });
}

#[test]
fn auto_close_configuration_enforces_origin_mutability_and_target_rules() {
  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    let immutable_id = create_user_with(
      ALICE,
      Mutability::Immutable,
      manual_schedule(),
      None,
      inert_contract_steps(),
    );
    assert_noop!(
      replace_auto_close(RuntimeOrigin::signed(ALICE), immutable_id, Some(2)),
      Error::<Test>::ImmutableActor
    );
    let mutable_id = create_system_with(ALICE, manual_schedule(), None, inert_contract_steps());
    assert_noop!(
      replace_auto_close(RuntimeOrigin::signed(BOB), mutable_id, Some(2)),
      Error::<Test>::NotOwner
    );
    assert_ok!(Actors::manual_trigger(
      RuntimeOrigin::signed(ALICE),
      mutable_id
    ));
    run_idle(Weight::MAX);
    assert_noop!(
      replace_auto_close(RuntimeOrigin::signed(ALICE), mutable_id, Some(1)),
      Error::<Test>::InvalidAutoCloseNonce
    );
    let horizon = TestMaxAutoCloseNonceHorizon::get();
    assert_noop!(
      replace_auto_close(
        RuntimeOrigin::signed(ALICE),
        mutable_id,
        Some(1u64.saturating_add(horizon).saturating_add(1)),
      ),
      Error::<Test>::AutoCloseNonceHorizonExceeded
    );
    let boundary_target = 1u64.saturating_add(horizon);
    assert_ok!(replace_auto_close(
      RuntimeOrigin::signed(ALICE),
      mutable_id,
      Some(boundary_target),
    ));
    let boundary_block = frame_system::Pallet::<Test>::block_number();
    frame_system::Pallet::<Test>::set_block_number(boundary_block.saturating_add(1));
    assert_noop!(
      replace_auto_close(
        RuntimeOrigin::signed(ALICE),
        mutable_id,
        Some(boundary_target.saturating_add(1)),
      ),
      Error::<Test>::AutoCloseNonceHorizonExceeded
    );
    frame_system::Pallet::<Test>::set_block_number(boundary_block.saturating_add(2));
    assert_ok!(replace_auto_close(
      RuntimeOrigin::signed(ALICE),
      mutable_id,
      None,
    ));
    assert_eq!(
      Actors::active_actor_view(mutable_id)
        .expect("system actor remains active")
        .auto_close_at_cycle_nonce,
      None
    );
  });
}

#[test]
fn auto_close_replacement_uses_the_nonce_terminated_by_cancellation() {
  for suspended in [false, true] {
    new_test_ext().execute_with(|| {
      set_declarative_lifecycle_gate(false);
      System::set_block_number(1);
      let suffix = if suspended {
        setup_temporary_retry_pool();
        set_temporary_dex_failure(true);
        temporary_retry_swap_plan()
      } else {
        transfer_contract_steps(BOB, 7)
      };
      let steps = vec![
        transfer_contract_steps(BOB, 10)[0].clone(),
        suffix[0].clone(),
      ]
      .try_into()
      .unwrap();
      let id = create_user_with(ALICE, Mutability::Mutable, manual_schedule(), None, steps);
      fund_native(id, 10_000_000_000);
      let bob = native_balance(&BOB);
      assert_ok!(Actors::manual_trigger(RuntimeOrigin::signed(ALICE), id));
      let last = if suspended { 4 } else { 2 };
      for block in 2..=last {
        run_canonical_block_at(block, Weight::MAX);
      }
      System::set_block_number(last + 1);
      let run = Actors::actor_run_state(id).unwrap();
      assert_eq!((run.cursor, run.cycle_nonce), (1, 1));
      assert_eq!(Actors::actor_identity(id).unwrap().cycle_nonce, 0);
      assert_eq!(native_balance(&BOB), bob + 10);
      assert_eq!(scheduled_wakeup_block(id), suspended.then_some(6));
      assert_eq!(
        Actors::actor_hot(id).unwrap().cycle_state,
        if suspended {
          CycleState::Suspended
        } else {
          CycleState::Running
        }
      );

      let replace = |target| replace_auto_close(RuntimeOrigin::signed(ALICE), id, target);
      let root = || polkadot_sdk::sp_io::storage::root(polkadot_sdk::sp_runtime::StateVersion::V1);
      let before = root();
      assert_ok!(replace(None));
      assert_eq!(root(), before);
      let boundary = 1 + TestMaxAutoCloseNonceHorizon::get();
      assert_noop!(
        replace_auto_close(RuntimeOrigin::signed(BOB), id, Some(boundary)),
        Error::<Test>::NotOwner
      );
      assert_noop!(replace(Some(1)), Error::<Test>::InvalidAutoCloseNonce);
      assert_noop!(
        replace(Some(boundary + 1)),
        Error::<Test>::AutoCloseNonceHorizonExceeded
      );
      assert_eq!(Actors::actor_run_state(id), Some(run.clone()));
      assert_eq!(scheduled_wakeup_block(id), suspended.then_some(6));

      assert_ok!(replace(Some(boundary)));
      assert_eq!(Actors::actor_identity(id).unwrap().cycle_nonce, 1);
      assert!(Actors::actor_run_state(id).is_none());
      assert!(!DeadlineHandles::<Test>::contains_key(id));
      assert_eq!(native_balance(&BOB), bob + 10);
      assert_eq!(
        Actors::actor_contract(id)
          .unwrap()
          .auto_close_at_cycle_nonce,
        Some(boundary)
      );
      let events = System::events()
        .into_iter()
        .filter_map(|record| match record.event {
          RuntimeEvent::Actors(
            event @ (Event::CycleCancelled { .. }
            | Event::CycleSummary { .. }
            | Event::ContractUpdated { .. }),
          ) => Some(event),
          _ => None,
        })
        .collect::<Vec<_>>();
      assert_eq!(
        events,
        vec![
          Event::CycleCancelled {
            actor_id: id,
            cycle_nonce: 1,
            reason: CancellationReason::ContractReplaced,
          },
          Event::CycleSummary {
            actor_id: id,
            cycle_nonce: 1,
            result: CycleResult::Cancelled,
            outcomes: run.cumulative_outcomes,
          },
          Event::ContractUpdated { actor_id: id },
        ]
      );
      let after = root();
      assert_ok!(replace(Some(boundary)));
      assert_eq!(root(), after);
      #[cfg(feature = "try-runtime")]
      assert_ok!(Actors::do_try_state());
    });
  }
}

#[test]
fn system_immutable_creation_rejects_manual_but_allows_internal_window_close() {
  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    assert_noop!(
      Actors::create_system_actor(
        RuntimeOrigin::root(),
        ALICE,
        Mutability::Immutable,
        system_active_contract(manual_schedule(), None, inert_contract_steps()),
      ),
      Error::<Test>::InvalidTriggerConfiguration
    );
    assert_ok!(Actors::create_system_actor(
      RuntimeOrigin::root(),
      ALICE,
      Mutability::Immutable,
      system_active_contract(
        on_address_event_schedule(SourceFilter::Any, AssetFilter::Any),
        Some(ScheduleWindow { start: 1, end: 101 }),
        inert_contract_steps(),
      ),
    ));
    let actor_id = Actors::next_actor_id().saturating_sub(1);
    assert!(Actors::active_actor_view(actor_id).is_some());
    assert_noop!(
      Actors::close_actor(RuntimeOrigin::root(), actor_id),
      Error::<Test>::ImmutableActor
    );
    assert!(Actors::active_actor_view(actor_id).is_some());
    assert!(Actors::actor_control_cell(actor_id).is_none());
    assert!(ActorProcesses::<Test>::contains_key(actor_id));
    run_canonical_reentry_at(102, Weight::MAX);
    assert!(Actors::active_actor_view(actor_id).is_none());
    assert!(has_actor_event(|event| matches!(
      event,
      Event::ActorClosed { actor_id: id, reason: CloseReason::WindowExpired } if *id == actor_id
    )));
  });
}

#[test]
fn close_cleanup_admission_uses_measured_pure_close_weight() {
  new_test_ext().execute_with(|| {
    let measured = <TestWeightInfo as crate::WeightInfo>::close_actor();
    assert!(measured.ref_time() > 0);
    assert!(measured.proof_size() > 0);
    assert_eq!(Actors::close_cleanup_weight_upper(), measured);
    let policy = <TestWeightInfo as crate::WeightInfo>::close_actor_policy_bearing();
    assert_eq!(Actors::close_dispatch_weight_upper(), measured.max(policy));
  });
}

#[test]
fn eligibility_projection_reports_not_registered_and_dormant() {
  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    let fresh_id = Actors::next_actor_id();
    assert_eq!(eligibility(fresh_id), ActorEligibility::NotRegistered);

    assert_ok!(Actors::create_system_actor(
      RuntimeOrigin::root(),
      ALICE,
      Mutability::Mutable,
      None,
    ));
    assert_eq!(eligibility(fresh_id), ActorEligibility::Dormant);
  });
}

#[test]
fn classifier_projections_agree_on_breaker_terminal_and_paused_products() {
  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    let window = ScheduleWindow { start: 1, end: 101 };
    let contract_steps = inert_contract_steps();
    let expected_contract =
      system_active_contract(manual_schedule(), Some(window), contract_steps.clone())
        .expect("direct Actor Contract");
    let actor_id = create_system_with(ALICE, manual_schedule(), Some(window), contract_steps);
    frame_system::Pallet::<Test>::set_block_number(102);
    assert_ok!(Actors::set_global_circuit_breaker(
      RuntimeOrigin::root(),
      true
    ));
    let instance = Actors::active_actor_view(actor_id).expect("actor exists");
    let classification = Actors::classify_actor(actor_id, &instance).expect("classification");
    assert_eq!(
      classification.terminal_reason,
      Some(CloseReason::WindowExpired)
    );
    assert_eq!(
      classification.execution_phase,
      ActorExecutionPhase::GlobalCircuitBreaker
    );
    assert_eq!(active_eligibility(actor_id), classification);
    assert_eq!(
      Actors::simulate_current_contract(
        actor_id,
        ActorType::System,
        Mutability::Mutable,
        expected_contract.clone(),
        SimulationMode::FreshCurrentPlan,
        ample_simulation_budget(),
      ),
      Err(SimulationError::GlobalCircuitBreaker)
    );

    assert_ok!(Actors::set_global_circuit_breaker(
      RuntimeOrigin::root(),
      false
    ));
    assert_eq!(
      active_eligibility(actor_id).terminal_reason,
      Some(CloseReason::WindowExpired)
    );
    run_canonical_round_at(102, Weight::MAX);
    frame_system::Pallet::<Test>::set_block_number(103);
    assert_eq!(
      Actors::simulate_current_contract(
        actor_id,
        ActorType::System,
        Mutability::Mutable,
        expected_contract,
        SimulationMode::FreshCurrentPlan,
        ample_simulation_budget(),
      )
      .expect("terminal simulation projects")
      .status,
      AttemptDisposition::Closed(CloseReason::WindowExpired)
    );
    assert_ok!(Actors::permissionless_sweep(
      RuntimeOrigin::signed(BOB),
      actor_id
    ));
    assert!(has_actor_event(|event| matches!(
      event,
      Event::ActorClosed {
        actor_id: id,
        reason: CloseReason::WindowExpired,
      } if *id == actor_id
    )));
  });

  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    let contract_steps = inert_contract_steps();
    let expected_contract = system_active_contract(manual_schedule(), None, contract_steps.clone())
      .expect("direct Actor Contract");
    let actor_id = create_system_with(ALICE, manual_schedule(), None, contract_steps);
    assert_ok!(Actors::pause_actor(RuntimeOrigin::root(), actor_id));
    let instance = Actors::active_actor_view(actor_id).expect("actor exists");
    assert_eq!(
      Actors::classify_actor(actor_id, &instance)
        .expect("classification")
        .execution_phase,
      ActorExecutionPhase::Paused
    );
    assert_eq!(
      active_eligibility(actor_id).execution_phase,
      ActorExecutionPhase::Paused
    );
    assert_eq!(
      Actors::simulate_current_contract(
        actor_id,
        ActorType::System,
        Mutability::Mutable,
        expected_contract,
        SimulationMode::FreshCurrentPlan,
        ample_simulation_budget(),
      ),
      Err(SimulationError::Paused)
    );
  });
}

#[test]
fn eligibility_projection_ready_after_signal_and_waits_without_latch() {
  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    let actor_id = create_system_with(ALICE, manual_schedule(), None, inert_contract_steps());
    assert_eq!(
      active_eligibility(actor_id).execution_phase,
      ActorExecutionPhase::WaitingSignal
    );

    assert_ok!(Actors::manual_trigger(
      RuntimeOrigin::signed(ALICE),
      actor_id
    ));
    assert_eq!(
      active_eligibility(actor_id).execution_phase,
      ActorExecutionPhase::Ready
    );
  });
}

#[test]
fn eligibility_projection_waits_for_cooldown_and_reports_next_block() {
  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    let schedule = Schedule {
      trigger: Trigger::manual(),
      cooldown_blocks: 5,
    };
    let actor_id = create_user_with(
      ALICE,
      Mutability::Mutable,
      schedule,
      None,
      transfer_contract_steps(BOB, 10),
    );
    fund_native(actor_id, 2_000);
    assert_ok!(Actors::manual_trigger(
      RuntimeOrigin::signed(ALICE),
      actor_id
    ));
    run_idle(Weight::MAX);
    assert_eq!(
      Actors::active_actor_view(actor_id)
        .expect("Actors exists")
        .cycle_nonce,
      1
    );

    frame_system::Pallet::<Test>::set_block_number(2);
    assert_ok!(Actors::manual_trigger(
      RuntimeOrigin::signed(ALICE),
      actor_id
    ));
    assert_eq!(
      active_eligibility(actor_id).execution_phase,
      ActorExecutionPhase::WaitingBlock(7)
    );
  });
}

#[test]
fn eligibility_projection_waits_for_schedule_window_until_gate() {
  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    let actor_id = create_system_with(
      ALICE,
      manual_schedule(),
      Some(ScheduleWindow {
        start: 50,
        end: 150,
      }),
      inert_contract_steps(),
    );
    assert_eq!(
      active_eligibility(actor_id).execution_phase,
      ActorExecutionPhase::WaitingBlock(50)
    );

    frame_system::Pallet::<Test>::set_block_number(50);
    assert_ok!(Actors::manual_trigger(
      RuntimeOrigin::signed(ALICE),
      actor_id
    ));
    assert_eq!(
      active_eligibility(actor_id).execution_phase,
      ActorExecutionPhase::Ready
    );
  });
}

#[test]
fn eligibility_projection_reports_paused_breaker_and_window_expired() {
  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    let actor_id = create_system_with(
      ALICE,
      manual_schedule(),
      None,
      transfer_contract_steps(BOB, 10),
    );
    fund_native(actor_id, 1_000);
    assert_ok!(Actors::pause_actor(RuntimeOrigin::signed(ALICE), actor_id));
    assert_eq!(
      active_eligibility(actor_id).execution_phase,
      ActorExecutionPhase::Paused
    );
  });

  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    let actor_id = create_system_with(ALICE, manual_schedule(), None, inert_contract_steps());
    assert_ok!(Actors::set_global_circuit_breaker(
      RuntimeOrigin::root(),
      true
    ));
    assert_eq!(
      active_eligibility(actor_id).execution_phase,
      ActorExecutionPhase::GlobalCircuitBreaker
    );
  });

  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    let actor_id = create_system_with(
      ALICE,
      manual_schedule(),
      Some(ScheduleWindow {
        start: 50,
        end: 150,
      }),
      inert_contract_steps(),
    );
    frame_system::Pallet::<Test>::set_block_number(151);
    assert_eq!(
      active_eligibility(actor_id).terminal_reason,
      Some(CloseReason::WindowExpired)
    );
  });
}

#[test]
fn eligibility_projection_reports_failure_limit_auto_close_and_nonce_exhaustion() {
  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    let actor_id = create_system_with(ALICE, manual_schedule(), None, inert_contract_steps());
    mutate_actor_hot_coherent(actor_id, |hot| {
      hot.unsuccessful_attempt_streak = <Test as crate::Config>::MaxConsecutiveFailures::get();
    });
    assert_eq!(
      active_eligibility(actor_id).terminal_reason,
      Some(CloseReason::ConsecutiveFailures)
    );
  });

  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    let actor_id = create_system_with(ALICE, manual_schedule(), None, inert_contract_steps());
    assert_ok!(Actors::manual_trigger(
      RuntimeOrigin::signed(ALICE),
      actor_id
    ));
    run_idle(Weight::MAX);
    assert_eq!(
      Actors::active_actor_view(actor_id)
        .expect("actor")
        .cycle_nonce,
      1
    );
    // A failed terminal cycle leaves the incremented nonce at the target without
    // closing; the next admission closes before any further cycle.
    let mut contract = Actors::load_actor_contract(actor_id).expect("active Actor Contract");
    contract.auto_close_at_cycle_nonce = Some(1);
    // `store_actor_contract` is the transactional geometry-rotation owner; a direct test call
    // needs the storage layer an extrinsic dispatch would establish.
    assert_ok!(polkadot_sdk::frame_support::storage::with_transaction(
      || {
        let result = Actors::store_actor_contract(actor_id, contract.clone());
        if result.is_ok() {
          polkadot_sdk::frame_support::storage::TransactionOutcome::Commit(result)
        } else {
          polkadot_sdk::frame_support::storage::TransactionOutcome::Rollback(result)
        }
      }
    ));
    assert_eq!(
      active_eligibility(actor_id).terminal_reason,
      Some(CloseReason::AutoCloseNonceReached)
    );
  });

  new_test_ext().execute_with(|| {
    frame_system::Pallet::<Test>::set_block_number(1);
    let actor_id = create_system_with(ALICE, manual_schedule(), None, inert_contract_steps());
    set_actor_cycle_nonce_coherent(actor_id, u64::MAX);
    assert_eq!(
      active_eligibility(actor_id).terminal_reason,
      Some(CloseReason::CycleNonceExhausted)
    );
  });
}

#[test]
fn canonical_owner_close_releases_process_and_deadline_residence() {
  new_test_ext().execute_with(|| {
    let actor_id = create_canonical_suspended_system_retry(9);
    let process = ActorProcesses::<Test>::get(actor_id).expect("canonical process published");
    assert!(
      process.residence.is_some(),
      "the suspended Actor owns a canonical residence"
    );
    assert!(DeadlineHandles::<Test>::contains_key(actor_id));
    assert!(!ActorControlLocators::<Test>::contains_key(actor_id));

    assert_ok!(Actors::close_actor(RuntimeOrigin::root(), actor_id));

    assert!(ActorSemanticStates::<Test>::get(actor_id).is_none());
    assert!(ActorIdentities::<Test>::get(actor_id).is_none());
    assert!(
      ActorProcesses::<Test>::get(actor_id).is_none(),
      "a closed canonical Actor must not retain its process publication"
    );
    assert!(
      !DeadlineHandles::<Test>::contains_key(actor_id),
      "a closed canonical Actor must release its deadline residence"
    );
    assert!(!ActorControlLocators::<Test>::contains_key(actor_id));
    assert!(!ActorUnsignaledControlCells::<Test>::contains_key(actor_id));
  });
}

#[test]
fn canonical_owner_deactivation_releases_process_and_deadline_residence() {
  new_test_ext().execute_with(|| {
    let actor_id = create_canonical_suspended_system_retry(9);
    assert!(ActorProcesses::<Test>::get(actor_id).is_some());
    assert!(DeadlineHandles::<Test>::contains_key(actor_id));
    assert!(!ActorControlLocators::<Test>::contains_key(actor_id));

    assert_ok!(Actors::deactivate_actor(RuntimeOrigin::root(), actor_id));

    assert!(matches!(
      ActorSemanticStates::<Test>::get(actor_id),
      Some(ActorSemanticState::Dormant(_))
    ));
    assert!(ActorIdentities::<Test>::get(actor_id).is_some());
    assert!(
      ActorProcesses::<Test>::get(actor_id).is_none(),
      "a dormant canonical Actor must not retain its process publication"
    );
    assert!(
      !DeadlineHandles::<Test>::contains_key(actor_id),
      "a dormant canonical Actor must release its deadline residence"
    );
    assert!(!ActorControlLocators::<Test>::contains_key(actor_id));
    assert!(!ActorUnsignaledControlCells::<Test>::contains_key(actor_id));
  });
}
