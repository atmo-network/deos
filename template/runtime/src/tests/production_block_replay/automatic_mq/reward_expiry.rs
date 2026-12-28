//! Composite native import witness for a prepared Governance calendar and old MQ custody.
use super::*;
use crate::{
  Governance,
  tests::governance_reward_expiry_witness::{MIXED_EXPIRY_DUE, cohorts, seed_mixed_expiry_epoch},
};
use pallet_governance::WinningVoteWindows;
use polkadot_sdk::{
  cumulus_pallet_aura_ext::BlockExecutor,
  cumulus_pallet_parachain_system as parachain_system,
  frame_support::traits::ExecuteBlock,
  pallet_message_queue::Event as MqEvent,
  sp_core::Blake2Hasher,
  sp_externalities::{Extensions, set_and_run_with_externalities},
  sp_io::{hashing::blake2_256, storage},
  sp_runtime::StateVersion,
  sp_state_machine::{Ext, OverlayedChanges, TrieBackendBuilder, create_proof_check_backend},
  sp_trie::{LayoutV1, Trie, TrieDBBuilder},
};

#[path = "reward_expiry_xcmp.rs"]
mod xcmp;

fn assert_import_from_serialized_witness(
  authored: &AuthoredBlock,
  parent: &Header,
  keys: &[Vec<u8>],
  label: &str,
) {
  let parent_root = *parent.state_root();
  let version = crate::VERSION.state_version();
  assert_eq!(version, StateVersion::V1);
  let mut full =
    TestExternalities::new_with_code_and_state(&[], authored.pre_state.clone(), version);
  assert_eq!(*full.as_backend().root(), parent_root);
  let sealed = full.execute_with(|| seal_complete_native_block(&authored.block));
  // Decide the auxiliary prechecks before execution recording starts, so they cannot move the
  // first proof baseline; only block execution is recorded.
  full.execute_with(|| {
    crate::apis::validate_context_inherent_geometry(&authored.inherent_data).unwrap();
    assert!(
      authored
        .inherent_data
        .check_extrinsics(&sealed.clone().into())
        .ok()
    );
  });
  let execute = || {
    <BlockExecutor<Runtime, Executive> as ExecuteBlock<Block>>::execute_block(
      sealed.clone().into(),
    );
    assert_eq!(
      storage::root(version).as_slice(),
      sealed.header.state_root().as_bytes()
    );
  };
  let recorder = Recorder::<Blake2Hasher>::default();
  full.register_extension(ProofSizeExt::new(RecordingProofSizeProvider::new(
    recorder.clone(),
  )));
  full.execute_with_recorder(recorder.clone(), execute);
  let proof = recorder.to_storage_proof();
  assert_no_auxiliary_block_overlay(&full);
  full.commit_all().unwrap();
  assert_eq!(full.backend.root(), sealed.header.state_root());
  full.execute_with(|| assert_eq!(current_top_storage().top, authored.post_state.top));

  let compact = proof.to_compact_proof::<Blake2Hasher>(parent_root).unwrap();
  let (decoded, decoded_root) = compact
    .to_storage_proof::<Blake2Hasher>(&parent_root)
    .unwrap();
  assert_eq!(decoded_root, parent_root);
  let backend = create_proof_check_backend::<Blake2Hasher>(parent_root, decoded).unwrap();
  let trie =
    TrieDBBuilder::<LayoutV1<Blake2Hasher>>::new(backend.backend_storage(), &parent_root).build();
  for key in keys {
    assert_eq!(
      trie.get(key).unwrap().as_ref(),
      Some(&authored.pre_state.top[key])
    );
  }
  let replay_recorder = Recorder::<Blake2Hasher>::default();
  let recording_backend = TrieBackendBuilder::wrap(&backend)
    .with_recorder(replay_recorder.clone())
    .build();
  let mut extensions = Extensions::default();
  extensions.register(ProofSizeExt::new(RecordingProofSizeProvider::new(
    replay_recorder,
  )));
  let mut overlay = OverlayedChanges::default();
  let mut ext = Ext::new(
    &mut overlay,
    &recording_backend,
    Some(&mut extensions),
    crate::VERSION.state_version(),
  );
  set_and_run_with_externalities(&mut ext, execute);
  assert_eq!(overlay.transaction_depth(), 0);
  println!(
    "REWARD_EXPIRY_NATIVE_IMPORT case={label} number={} originals={} nodes={} raw={} compact={} block={} proofOnlyReplay=true",
    sealed.header.number(),
    keys.len(),
    proof.len(),
    proof.encoded_size(),
    compact.encoded_size(),
    sealed.encoded_size(),
  );
}

pub(super) fn parent_context(
  parent: &Header,
  number: u32,
  arrivals: &[InboundDownwardMessage],
  head: &MessageQueueChain,
) -> InherentData {
  let mut data = inherent_data_for(parent, number);
  let mut context = data
    .get_data::<ParachainInherentData>(&INHERENT_IDENTIFIER)
    .unwrap()
    .unwrap();
  context.downward_messages = arrivals.to_vec();
  let builder = RelayStateSproofBuilder {
    para_id: crate::PARACHAIN_ID.into(),
    current_slot: u64::from(number).into(),
    included_para_head: Some(context.validation_data.parent_head.clone()),
    dmq_mqc_head: Some(head.head()),
    ..Default::default()
  };
  (
    context.validation_data.relay_parent_storage_root,
    context.relay_chain_state,
  ) = builder.into_state_root_and_proof();
  data.replace_data(INHERENT_IDENTIFIER, &context);
  data
}

fn assert_dmp_fifo_drains(
  mut block: AuthoredBlock,
  head: &MessageQueueChain,
  pending: impl IntoIterator<Item = ([u8; 32], u64)>,
  signer: &sr25519::Pair,
  bob: &crate::AccountId,
  label: &str,
) {
  let mut pending = std::collections::VecDeque::from_iter(pending);
  let (balance, mut original_pages) = TestExternalities::new(block.post_state.clone())
    .execute_with(|| {
      // On a detached fixture, locate the actual page rather than assuming an index
      // after prior Parent service. Only single-body cases guarantee one page here.
      let mut keys = Vec::new();
      if pending.len() == 1 {
        type Pages = polkadot_sdk::pallet_message_queue::Pages<Runtime>;
        let origin = AggregateMessageOrigin::Parent;
        let mut pages = Pages::iter_key_prefix(origin.clone());
        let index = pages.next().expect("pending Parent body has a page");
        assert!(pages.next().is_none());
        let key = Pages::hashed_key_for(origin, index);
        assert!(block.post_state.top[&key].len() as u64 >= pending[0].1);
        keys.push(key);
      }
      (Balances::free_balance(bob), keys)
    });
  let first = *block.block.header.number() + 1;
  // Three successor turns are a finite test criterion, not a sustained-ingress guarantee.
  for number in first..first + 3 {
    let parent = &block.block.header;
    let data = parent_context(parent, number, &[], head);
    let next = author_complete_block_after_with_context(
      block.post_state,
      &[],
      parent,
      number,
      UserDemand::ActorOnly,
      signer,
      0,
      &BTreeMap::new(),
      &[],
      data,
    );
    let before = pending.len();
    TestExternalities::new(next.post_state.clone()).execute_with(|| {
      for record in System::events() {
        match record.event {
          RuntimeEvent::MessageQueue(MqEvent::Processed {
            id,
            origin,
            success,
            ..
          }) => {
            assert!(success);
            assert_eq!(origin, AggregateMessageOrigin::Parent);
            assert_eq!(
              id.0,
              pending.pop_front().expect("unexpected or repeated DMP").0
            );
          }
          RuntimeEvent::MessageQueue(
            MqEvent::OverweightEnqueued { .. } | MqEvent::ProcessingFailed { .. },
          ) => panic!("admitted DMP must remain normally serviceable"),
          _ => (),
        }
      }
      let footprint = crate::MessageQueue::footprint(AggregateMessageOrigin::Parent);
      assert_eq!(footprint.storage.count, pending.len() as u64);
      assert_eq!(
        footprint.storage.size,
        pending.iter().map(|(_, size)| *size).sum::<u64>()
      );
      assert_eq!(
        parachain_system::LastDmqMqcHead::<Runtime>::get().head(),
        head.head()
      );
      assert_eq!(
        parachain_system::ProcessedDownwardMessages::<Runtime>::get(),
        0
      );
      assert_eq!(
        Balances::free_balance(bob),
        balance,
        "old sibling did not execute again"
      );
    });
    if before > 0 {
      assert!(
        pending.len() < before,
        "the admitted DMP suffix must progress"
      );
    }
    assert_eq!(next.metrics.user_dispatch, Weight::zero());
    check_drain_headroom(
      &next.metrics,
      next.metrics.pre_idle_remaining,
      Weight::zero(),
    );
    for key in &original_pages {
      assert!(!next.post_state.top.contains_key(key));
    }
    assert_import_from_serialized_witness(&next, parent, &original_pages, label);
    original_pages.clear();
    println!(
      "REWARD_EXPIRY_DMP_DRAIN case={label} block={number} completed={} pending={}",
      before - pending.len(),
      pending.len()
    );
    block = next;
  }
  assert!(pending.is_empty());
}

fn warm_mixed_calendar(
  signer: &sr25519::Pair,
  cohorts: &[(u32, Vec<crate::AccountId>); 2],
) -> (Storage, Header) {
  let preset = polkadot_sdk::sp_genesis_builder::DEV_RUNTIME_PRESET.into();
  warm_mixed_calendar_for(&preset, signer, cohorts)
}

fn warm_mixed_calendar_for(
  preset: &polkadot_sdk::sp_genesis_builder::PresetId,
  signer: &sr25519::Pair,
  cohorts: &[(u32, Vec<crate::AccountId>); 2],
) -> (Storage, Header) {
  let mut base = preset_genesis_storage(&[], preset);
  let mut warm_parent = parent_header_for(base.clone(), &[], 0);
  for epoch in 1..MIXED_EXPIRY_DUE {
    let warm = author_complete_block_after(
      base,
      &[],
      &warm_parent,
      epoch,
      UserDemand::ActorOnly,
      signer,
      0,
      &BTreeMap::new(),
    );
    warm_parent = warm.block.header;
    base = TestExternalities::new(warm.post_state).execute_with(|| {
      seed_mixed_expiry_epoch(cohorts, epoch);
      current_top_storage()
    });
    warm_parent.set_state_root(*parent_header_for(base.clone(), &[], epoch).state_root());
  }
  (base, warm_parent)
}

#[test]
fn mixed_reward_expiry_and_ready_mq_replay_from_one_block_witness() {
  let signer = polkadot_sdk::sp_keyring::Sr25519Keyring::Alice.pair();
  let bob = polkadot_sdk::sp_keyring::Sr25519Keyring::Bob.to_account_id();
  let para = ParaId::from(1000u32);
  let sibling = AggregateMessageOrigin::Sibling(para);
  let amount = 10_000 * crate::EXISTENTIAL_DEPOSIT;
  let due = MIXED_EXPIRY_DUE;
  let parent_message = VersionedXcm::from(subscription(1)).encode();
  let (topic, paid) = paid_transfer(amount, &bob);
  let paid_message = VersionedXcm::from(paid).encode();
  let cohorts = cohorts();
  let (base, warm_parent) = warm_mixed_calendar(&signer, &cohorts);
  let (base, keys, eviction_order, future, before) =
    TestExternalities::new(base).execute_with(|| {
      // Parent version subscription may send UMP during initialization, before the next context.
      assert!(
        polkadot_sdk::cumulus_pallet_parachain_system::HostConfiguration::<Runtime>::exists()
      );
      let sovereign: crate::AccountId = Sibling::from(para).into_account_truncating();
      assert_ok!(Balances::transfer_keep_alive(
        RuntimeOrigin::signed(crate::AccountId::from(signer.public())),
        MultiAddress::Id(sovereign),
        2 * amount,
      ));
      System::reset_events();
      assert_eq!(Governance::last_processed_epoch(), due - 1);
      let bucket = Governance::expiry_bucket(due);
      assert_eq!(bucket.len(), 512);
      let mut keys = Vec::new();
      let mut eviction_order = Vec::new();
      for touch in &bucket {
        let key = WinningVoteWindows::<Runtime>::hashed_key_for(touch.domain, &touch.account);
        assert!(
          cohorts
            .iter()
            .any(|(domain, accounts)| *domain == touch.domain && accounts.contains(&touch.account))
        );
        if storage::get(&key).unwrap().len() == 28 {
          eviction_order.push((touch.domain, touch.account.clone(), due));
        }
        keys.push(key);
      }
      assert_eq!(keys.iter().collect::<BTreeSet<_>>().len(), 512);
      assert_eq!(eviction_order.len(), 128);
      (
        current_top_storage(),
        keys,
        eviction_order,
        [due + 1, due + 2].map(Governance::expiry_bucket),
        Balances::free_balance(&bob),
      )
    });

  assert_eq!(
    crate::configs::MessageQueueServiceWeight::get(),
    Weight::from_parts(350_000_000_000, 875_000)
  );
  let max_body = polkadot_sdk::pallet_message_queue::MaxMessageLenOf::<Runtime>::get() as usize;
  assert_eq!(max_body, 105_467);
  let mut ready_parent_root = None;
  let mut empty_room = None;
  let mut ready_processing = None;
  for (label, ready, burst, width) in [
    ("empty", false, 0u32, None),
    ("ready", true, 0, None),
    ("ready-dmp", true, 33, None),
    ("dmp-width-small", true, 0, Some(256)),
    ("dmp-width-max", true, 0, Some(max_body)),
  ] {
    let arrivals: Vec<_> = if let Some(width) = width {
      let mut message = sized_message(100, width);
      message.sent_at = due;
      vec![message]
    } else {
      (0..burst)
        .map(|index| InboundDownwardMessage {
          sent_at: due,
          msg: VersionedXcm::from(subscription(100 + u64::from(index))).encode(),
        })
        .collect()
    };
    let dmp_count = u32::try_from(arrivals.len()).unwrap();
    let mut head = MessageQueueChain::default();
    for message in &arrivals {
      head.extend_downward(message);
    }
    let pre_state = TestExternalities::new(base.clone()).execute_with(|| {
      if ready {
        crate::MessageQueue::enqueue_message(
          parent_message.as_slice().try_into().unwrap(),
          AggregateMessageOrigin::Parent,
        );
        crate::MessageQueue::enqueue_message(
          paid_message.as_slice().try_into().unwrap(),
          sibling.clone(),
        );
      }
      for origin in [AggregateMessageOrigin::Parent, sibling.clone()] {
        assert_eq!(
          crate::MessageQueue::footprint(origin).storage.count,
          u64::from(ready)
        );
      }
      current_top_storage()
    });
    let mut parent = warm_parent.clone();
    let parent_root = *parent_header_for(pre_state.clone(), &[], due - 1).state_root();
    if ready {
      assert_eq!(*ready_parent_root.get_or_insert(parent_root), parent_root);
    }
    parent.set_state_root(parent_root);
    let data = if arrivals.is_empty() {
      inherent_data_for(&parent, due)
    } else {
      parent_context(&parent, due, &arrivals, &head)
    };
    let authored = author_complete_block_after_with_context(
      pre_state,
      &[],
      &parent,
      due,
      UserDemand::ActorOnly,
      &signer,
      0,
      &BTreeMap::new(),
      &[],
      data,
    );
    let context = authored
      .inherent_data
      .get_data::<ParachainInherentData>(&INHERENT_IDENTIFIER)
      .unwrap()
      .unwrap();
    assert_eq!(context.downward_messages, arrivals);
    assert!(context.horizontal_messages.is_empty());
    assert_eq!(authored.block.extrinsics.len(), 3, "inherents only");
    let metrics = &authored.metrics;
    assert_eq!(metrics.user_dispatch, Weight::zero());
    println!("Expiry and queue profile: {label}");
    check_drain_headroom(metrics, metrics.pre_idle_remaining, Weight::zero());
    // Remove Prepass work before comparing fixed charges. Only the two
    // no-arrival cases isolate the change in starting queue occupancy.
    let room = metrics
      .pre_idle_remaining
      .checked_add(&metrics.prepass_actor_control)
      .unwrap()
      .checked_add(&metrics.prepass_actor_effect)
      .unwrap();
    if !ready {
      assert_eq!(dmp_count, 0);
      empty_room = Some(room);
    }
    let RuntimeCall::ParachainSystem(parachain_system::Call::set_validation_data {
      inbound_messages_data,
      ..
    }) = &authored.block.extrinsics[0].function
    else {
      panic!("expected context first");
    };
    let (bodies, hashes) = inbound_messages_data.downward_messages.messages();
    assert_eq!(bodies, arrivals.as_slice());
    assert!(hashes.is_empty());
    let mut verify_outcomes = |candidate: &AuthoredBlock| {
      TestExternalities::new(candidate.post_state.clone()).execute_with(|| {
        assert_eq!(Governance::last_processed_epoch(), due);
        assert!(Governance::expiry_bucket(due).is_empty());
        assert_eq!([due + 1, due + 2].map(Governance::expiry_bucket), future);
        for key in &keys {
          let expected = match candidate.pre_state.top[key].len() {
            60 => Some(44),
            44 => Some(28),
            28 => None,
            width => panic!("unexpected original width: {width}"),
          };
          assert_eq!(storage::get(key).map(|value| value.len()), expected);
        }
        let mut done = Vec::new();
        let mut processing = Weight::zero();
        let mut evictions = Vec::new();
        for record in System::events() {
          match record.event {
            RuntimeEvent::Governance(pallet_governance::Event::WinningVoteWindowEvicted {
              domain,
              account,
              epoch,
            }) => evictions.push((domain, account, epoch)),
            RuntimeEvent::MessageQueue(MqEvent::Processed {
              id,
              origin,
              success,
              weight_used,
            }) => {
              processing = processing.checked_add(&weight_used).unwrap();
              assert!(success, "ready message failed: id={id:?} origin={origin:?}");
              done.push((id.0, origin));
            }
            RuntimeEvent::MessageQueue(
              MqEvent::OverweightEnqueued { .. } | MqEvent::ProcessingFailed { .. },
            ) => panic!("expected ordinary ready service"),
            _ => (),
          }
        }
        assert_eq!(evictions, eviction_order);
        // Processed reports message work, not the queue's complete hook charge.
        let cap = crate::configs::MessageQueueServiceWeight::get();
        assert!(processing.all_lte(cap));
        if ready {
          assert_ne!(processing, Weight::zero());
          assert_eq!(*ready_processing.get_or_insert(processing), processing);
          if dmp_count == 0 {
            let delta = empty_room.unwrap().checked_sub(&room).unwrap();
            assert!(processing.all_lte(delta));
            println!("Ready MQ: processed={processing:?} fixed_delta={delta:?} cap={cap:?}");
          }
        } else {
          assert_eq!(processing, Weight::zero());
        }
        let expected = [
          (blake2_256(&parent_message), AggregateMessageOrigin::Parent),
          (topic, sibling.clone()),
        ];
        assert_eq!(done.len(), if ready { expected.len() } else { 0 });
        for (id, origin) in expected {
          assert_eq!(done.contains(&(id, origin)), ready);
        }
        assert_eq!(
          crate::MessageQueue::footprint(sibling.clone())
            .storage
            .count,
          0
        );
        let parent = crate::MessageQueue::footprint(AggregateMessageOrigin::Parent);
        assert_eq!(parent.storage.count, u64::from(dmp_count));
        assert_eq!(
          parent.storage.size,
          arrivals.iter().map(|m| m.msg.len() as u64).sum::<u64>()
        );
        assert_eq!(
          parachain_system::ProcessedDownwardMessages::<Runtime>::get(),
          dmp_count
        );
        assert_eq!(
          parachain_system::LastDmqMqcHead::<Runtime>::get().head(),
          head.head()
        );
        let after = Balances::free_balance(&bob);
        if ready {
          assert!(after > before);
        } else {
          assert_eq!(after, before);
        }
        after
      })
    };
    let received = verify_outcomes(&authored);
    assert_import_from_serialized_witness(&authored, &parent, &keys, label);
    // Sized bodies share a trailing topic; subscriptions use the MQ body hash.
    let expected = arrivals.iter().map(|message| {
      let id = if width.is_some() {
        [100; 32]
      } else {
        blake2_256(&message.msg)
      };
      (id, message.msg.len() as u64)
    });
    if ready && (dmp_count == 0 || width == Some(max_body)) {
      let signed = author_complete_block_after_with_context(
        authored.pre_state.clone(),
        &[],
        &parent,
        due,
        UserDemand::ContinuousShared,
        &signer,
        0,
        &BTreeMap::new(),
        &[],
        authored.inherent_data.clone(),
      );
      let m = &signed.metrics;
      assert!(m.user_calls > 0);
      assert_eq!(
        m.user_admission_refusal,
        Some(InvalidTransaction::ExhaustsResources.into())
      );
      let split = signed.block.extrinsics.len() - m.user_calls as usize;
      assert_eq!(
        signed.block.extrinsics[..split].encode(),
        authored.block.extrinsics.encode()
      );
      assert_eq!(m.prepass_actor_control, metrics.prepass_actor_control);
      assert_eq!(m.prepass_actor_effect, metrics.prepass_actor_effect);
      let charged = metrics
        .pre_idle_remaining
        .checked_sub(&m.pre_idle_remaining)
        .unwrap();
      assert_eq!(charged.ref_time(), m.user_dispatch.ref_time());
      check_drain_headroom(m, metrics.pre_idle_remaining, charged);
      check_signed_proof_corrections(&signed, split, charged);
      assert_eq!(verify_outcomes(&signed), received);
      let signed_label = format!("{label}-signed");
      assert_import_from_serialized_witness(&signed, &parent, &keys, &signed_label);
      if !arrivals.is_empty() {
        assert_dmp_fifo_drains(
          signed,
          &head,
          expected.clone(),
          &signer,
          &bob,
          &signed_label,
        );
      }
    }
    if !arrivals.is_empty() {
      assert_dmp_fifo_drains(authored, &head, expected, &signer, &bob, label);
    }
  }
}
