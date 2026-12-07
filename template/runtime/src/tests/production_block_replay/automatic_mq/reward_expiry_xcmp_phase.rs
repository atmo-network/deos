//! Cumulative native authoring cuts. No intermediate storage-root calculation or observer reads.
use super::*;

pub(super) fn capture(
  authored: &AuthoredBlock,
  parent: &Header,
  warm: AggregateMessageOrigin,
  label: &str,
) -> StorageProof {
  let original_root = *parent.state_root();
  let version = crate::VERSION.state_version();
  assert_eq!(version, StateVersion::V1);
  assert_eq!(authored.block.header.parent_hash(), &parent.hash());
  assert_eq!(authored.block.extrinsics.len(), 3);
  assert!(matches!(
    authored.block.extrinsics[0].function,
    RuntimeCall::ParachainSystem(parachain_system::Call::set_validation_data { .. })
  ));
  let input_header = Header::new(
    *authored.block.header.number(),
    Default::default(),
    Default::default(),
    parent.hash(),
    Digest {
      logs: vec![authored.block.header.digest().logs[0].clone()],
    },
  );
  let mut ext =
    TestExternalities::new_with_code_and_state(&[], authored.pre_state.clone(), version);
  assert_eq!(*ext.as_backend().root(), original_root);
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.register_extension(ProofSizeExt::new(RecordingProofSizeProvider::new(
    recorder.clone(),
  )));
  assert!(recorder.to_storage_proof().is_empty());
  // The fixture only staged two messages on the first MQ page of this origin.
  let key = polkadot_sdk::pallet_message_queue::Pages::<Runtime>::hashed_key_for(warm, 0u32);
  let original_page = &authored.pre_state.top[&key];
  let overlay_page = |ext: &TestExternalities| {
    ext
      .overlayed_changes()
      .changes()
      .find_map(|(k, change)| {
        // SDK's value accessor may materialize an append. Inspect only a detached copy.
        (k == &key).then(|| change.clone().value().expect("ready tail survives").clone())
      })
      .expect("already rewritten page must reside in the overlay")
  };
  ext.execute_with_recorder(recorder.clone(), || {
    Executive::initialize_block(&input_header);
  });
  let init = recorder.to_storage_proof();
  let after_old_mq = overlay_page(&ext);
  assert_ne!(&after_old_mq, original_page);
  let apply = |xt: &crate::UncheckedExtrinsic| {
    Executive::apply_extrinsic(xt.clone()).unwrap().unwrap();
  };
  ext.execute_with_recorder(recorder.clone(), || apply(&authored.block.extrinsics[0]));
  let context = recorder.to_storage_proof();
  let after_append = overlay_page(&ext);
  assert_ne!(after_append, after_old_mq);
  assert!(after_append.len() > after_old_mq.len());
  ext.execute_with_recorder(recorder.clone(), || {
    for xt in &authored.block.extrinsics[1..] {
      apply(xt);
    }
  });
  let pre_finalize = recorder.to_storage_proof();
  let header = ext.execute_with_recorder(recorder.clone(), Executive::finalize_block);
  let finalized = recorder.to_storage_proof();
  assert_eq!(header, authored.block.header);
  assert_no_auxiliary_block_overlay(&ext);
  ext.commit_all().unwrap();
  assert_eq!(ext.backend.root(), header.state_root());
  ext.execute_with(|| assert_eq!(current_top_storage().top, authored.post_state.top));

  // Original V1 payload is present already at initialization. Rewritten versions belong to
  // the in-block overlay only; neither may be relabelled as additional original proof input.
  assert_eq!(
    init
      .iter_nodes()
      .filter(|node| *node == original_page)
      .count(),
    1
  );
  let init_compact = init
    .to_compact_proof::<Blake2Hasher>(original_root)
    .unwrap();
  let (db, root) = init_compact
    .to_memory_db::<Blake2Hasher>(&original_root)
    .unwrap();
  assert_eq!(root, original_root);
  let trie = TrieDBBuilder::<LayoutV1<Blake2Hasher>>::new(&db, &root).build();
  assert_eq!(trie.get(&key).unwrap().as_ref(), Some(original_page));
  assert!(
    finalized
      .iter_nodes()
      .all(|node| node != &after_old_mq && node != &after_append)
  );

  let mut prior = BTreeSet::new();
  let mut prior_compact = 0;
  for (phase, proof) in [
    ("initialize", &init),
    ("context", &context),
    ("before-finalize", &pre_finalize),
    ("finalize-inclusive", &finalized),
  ] {
    let nodes = proof.iter_nodes().collect::<BTreeSet<_>>();
    assert!(prior.is_subset(&nodes));
    let compact = proof
      .to_compact_proof::<Blake2Hasher>(original_root)
      .unwrap()
      .encoded_size();
    println!(
      "REWARD_EXPIRY_PHASE case={label} stage={phase} parent={original_root:?} nodes={} newNodes={} raw={} compact={compact} compactDelta={} originalPage={} mqOverlayPage={} contextOverlayPage={}",
      nodes.len(),
      nodes.difference(&prior).count(),
      proof.encoded_size(),
      compact as i64 - prior_compact,
      original_page.len(),
      after_old_mq.len(),
      after_append.len(),
    );
    prior = nodes;
    prior_compact = compact as i64;
  }
  init
}
