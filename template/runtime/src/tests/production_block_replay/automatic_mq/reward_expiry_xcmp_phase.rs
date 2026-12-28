//! Cumulative native authoring cuts. No intermediate storage-root calculation or observer reads.
use super::*;
use crate::tests::wasm_replay::reconstruct_committed_root_proof;
use polkadot_sdk::{frame_support::dispatch::DispatchClass, sp_state_machine::StorageChanges};

fn check_root_reconstruction(
  parent: H256,
  changes: &StorageChanges<Blake2Hasher>,
  before_finalize: &StorageProof,
  finalized: &StorageProof,
  label: &str,
) {
  let version = StateVersion::V1;
  let compact = finalized.to_compact_proof::<Blake2Hasher>(parent).unwrap();
  let (decoded, root) = compact.to_storage_proof::<Blake2Hasher>(&parent).unwrap();
  assert_eq!(root, parent);
  let required = reconstruct_committed_root_proof(parent, changes, &decoded, version).unwrap();
  // Verify that the root reconstruction subset suffices without the rest of the block proof.
  let required_compact = required.to_compact_proof::<Blake2Hasher>(parent).unwrap();
  let (required_decoded, root) = required_compact
    .to_storage_proof::<Blake2Hasher>(&parent)
    .unwrap();
  assert_eq!(root, parent);
  assert_eq!(
    reconstruct_committed_root_proof(parent, changes, &required_decoded, version).unwrap(),
    required
  );

  let before = before_finalize.iter_nodes().collect::<BTreeSet<_>>();
  let final_nodes = finalized.iter_nodes().collect::<BTreeSet<_>>();
  let root_nodes = required.iter_nodes().collect::<BTreeSet<_>>();
  assert!(root_nodes.is_subset(&final_nodes));
  assert!(before.is_subset(&final_nodes));
  let root_after_cut: BTreeSet<_> = root_nodes.difference(&before).copied().collect();
  if !root_after_cut.is_empty() {
    // Drop just the group required for reconstruction and absent before finalization.
    // Keep every other finalization node as well as the entire earlier proof.
    let reduced = StorageProof::new(
      final_nodes
        .difference(&root_after_cut)
        .map(|node| (*node).clone()),
    );
    let failure = reconstruct_committed_root_proof(parent, changes, &reduced, version).unwrap_err();
    assert_eq!(
      failure,
      "Committed delta proof did not reproduce the post-state root"
    );
  }
  println!(
    "REWARD_EXPIRY_REPAIR case={label} parent={parent:?} deltaKeys={} rootNodes={} rootCompact={} rootSeenBeforeFinalize={} rootNewAfterCut={} finalizeAdded={} negativeRemovalChecked={}",
    changes.main_storage_changes.len(),
    root_nodes.len(),
    required_compact.encoded_size(),
    root_nodes.intersection(&before).count(),
    root_after_cut.len(),
    final_nodes.difference(&before).count(),
    !root_after_cut.is_empty(),
  );
}

// Disposable replay of only the context extrinsic on a fresh state. No recorder,
// no root assertion, and no comparison against a derived price.
pub(super) fn context_weight_increment(
  authored: &AuthoredBlock,
  parent: &Header,
  label: &str,
) -> Weight {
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
  assert_eq!(*ext.as_backend().root(), *parent.state_root());
  ext.execute_with(|| {
    Executive::initialize_block(&input_header);
    let before = *System::block_weight().get(DispatchClass::Mandatory);
    Executive::apply_extrinsic(authored.block.extrinsics[0].clone())
      .unwrap()
      .unwrap();
    let after = *System::block_weight().get(DispatchClass::Mandatory);
    let increment = after
      .checked_sub(&before)
      .expect("context extrinsic must not decrease Mandatory block weight");
    println!(
      "REWARD_EXPIRY_CONTEXT_INCREMENT label={label} block={} actualRef={} actualProof={}",
      authored.block.header.number(),
      increment.ref_time(),
      increment.proof_size(),
    );
    increment
  })
}

pub(super) fn capture(
  authored: &AuthoredBlock,
  parent: &Header,
  warm: AggregateMessageOrigin,
  label: &str,
  populated_status: bool,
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
  let status =
    polkadot_sdk::frame_support::storage::storage_prefix(b"XcmpQueue", b"OutboundXcmpStatus");
  let advertised = ext
    .overlayed_changes()
    .changes()
    .find_map(|(k, change)| {
      (k.as_slice() == status).then(|| change.clone().value().unwrap().clone())
    })
    .expect("opaque packets update support flags");
  assert_eq!(advertised.len(), 37);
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
  if populated_status {
    let original = &authored.pre_state.top[status.as_slice()];
    assert_eq!(original.len(), 37);
    assert_ne!(original, &advertised);
    assert!(!init.iter_nodes().any(|node| node == original));
    for proof in [&context, &pre_finalize, &finalized] {
      assert_eq!(proof.iter_nodes().filter(|n| *n == original).count(), 1);
      assert!(!proof.iter_nodes().any(|node| node == &advertised));
    }
    let db = context.to_memory_db::<Blake2Hasher>();
    let trie = TrieDBBuilder::<LayoutV1<Blake2Hasher>>::new(&db, &original_root).build();
    assert_eq!(trie.get(&status).unwrap().as_ref(), Some(original));
  }
  assert_no_auxiliary_block_overlay(&ext);
  // Drain a detached copy after observing the finalization proof. It keeps exact SDK
  // mutations (including same-value puts); no TOP diff or partial delta stands in for it.
  let changes = crate::tests::common::detached_top_overlay(&ext)
    .drain_storage_changes(&ext.backend, version)
    .unwrap();
  assert!(changes.child_storage_changes.is_empty());
  assert_eq!(&changes.transaction_storage_root, header.state_root());
  check_root_reconstruction(original_root, &changes, &pre_finalize, &finalized, label);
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
