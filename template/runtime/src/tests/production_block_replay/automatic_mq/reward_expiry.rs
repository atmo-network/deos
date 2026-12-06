//! Composite native import witness for a prepared Governance calendar and old MQ custody.
use super::*;
use crate::{
  Governance,
  tests::governance_reward_expiry_witness::{MIXED_EXPIRY_DUE, cohorts, seed_mixed_expiry_epoch},
};
use pallet_governance::WinningVoteWindows;
use polkadot_sdk::{
  cumulus_pallet_aura_ext::BlockExecutor,
  frame_support::traits::ExecuteBlock,
  pallet_message_queue::Event as MqEvent,
  sp_core::Blake2Hasher,
  sp_externalities::{Extensions, set_and_run_with_externalities},
  sp_io::{hashing::blake2_256, storage},
  sp_runtime::StateVersion,
  sp_state_machine::{Ext, OverlayedChanges, TrieBackendBuilder, create_proof_check_backend},
  sp_trie::{LayoutV1, Trie, TrieDBBuilder},
};

fn assert_import_from_serialized_witness(
  authored: &AuthoredBlock,
  parent: &Header,
  keys: &[Vec<u8>],
  ready: bool,
) {
  let parent_root = *parent.state_root();
  let version = crate::VERSION.state_version();
  assert_eq!(version, StateVersion::V1);
  let mut full =
    TestExternalities::new_with_code_and_state(&[], authored.pre_state.clone(), version);
  assert_eq!(*full.as_backend().root(), parent_root);
  let sealed = full.execute_with(|| seal_complete_native_block(&authored.block));
  let execute = || {
    crate::apis::validate_context_inherent_geometry(&authored.inherent_data).unwrap();
    assert!(
      authored
        .inherent_data
        .check_extrinsics(&sealed.clone().into())
        .ok()
    );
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
  let mut ext = Ext::new(&mut overlay, &recording_backend, Some(&mut extensions));
  set_and_run_with_externalities(&mut ext, execute);
  assert_eq!(overlay.transaction_depth(), 0);
  println!(
    "REWARD_EXPIRY_NATIVE_IMPORT ready={ready} originals={} nodes={} raw={} compact={} block={} proofOnlyReplay=true",
    keys.len(),
    proof.len(),
    proof.encoded_size(),
    compact.encoded_size(),
    sealed.encoded_size(),
  );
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
  let mut base = reference_genesis_storage(&[]);
  let mut warm_parent = parent_header_for(base.clone(), &[], 0);
  for epoch in 1..due {
    let warm = author_complete_block_after(
      base,
      &[],
      &warm_parent,
      epoch,
      UserDemand::ActorOnly,
      &signer,
      0,
      &BTreeMap::new(),
    );
    warm_parent = warm.block.header;
    base = TestExternalities::new(warm.post_state).execute_with(|| {
      seed_mixed_expiry_epoch(&cohorts, epoch);
      current_top_storage()
    });
    warm_parent.set_state_root(*parent_header_for(base.clone(), &[], epoch).state_root());
  }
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
  for ready in [false, true] {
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
    parent.set_state_root(*parent_header_for(pre_state.clone(), &[], due - 1).state_root());
    let authored = author_complete_block_after(
      pre_state,
      &[],
      &parent,
      due,
      UserDemand::ActorOnly,
      &signer,
      0,
      &BTreeMap::new(),
    );
    let context = authored
      .inherent_data
      .get_data::<ParachainInherentData>(&INHERENT_IDENTIFIER)
      .unwrap()
      .unwrap();
    assert!(context.downward_messages.is_empty() && context.horizontal_messages.is_empty());
    assert_eq!(authored.block.extrinsics.len(), 3, "inherents only");
    TestExternalities::new(authored.post_state.clone()).execute_with(|| {
      assert_eq!(Governance::last_processed_epoch(), due);
      assert!(Governance::expiry_bucket(due).is_empty());
      assert_eq!([due + 1, due + 2].map(Governance::expiry_bucket), future);
      for key in &keys {
        let expected = match authored.pre_state.top[key].len() {
          60 => Some(44),
          44 => Some(28),
          28 => None,
          width => panic!("unexpected original width: {width}"),
        };
        assert_eq!(storage::get(key).map(|value| value.len()), expected);
      }
      let mut done = Vec::new();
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
            ..
          }) => {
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
      let expected = [
        (blake2_256(&parent_message), AggregateMessageOrigin::Parent),
        (topic, sibling.clone()),
      ];
      assert_eq!(done.len(), if ready { expected.len() } else { 0 });
      for (id, origin) in expected {
        assert_eq!(
          crate::MessageQueue::footprint(origin.clone()).storage.count,
          0
        );
        assert_eq!(done.contains(&(id, origin)), ready);
      }
      let after = Balances::free_balance(&bob);
      if ready {
        assert!(after > before);
      } else {
        assert_eq!(after, before);
      }
    });
    assert_import_from_serialized_witness(&authored, &parent, &keys, ready);
  }
}
