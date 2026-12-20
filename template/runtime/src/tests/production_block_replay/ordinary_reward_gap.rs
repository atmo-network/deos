//! Execute an actual quiet interval with committed author/import tries and no clock projection.
use super::*;
use codec::{Decode, DecodeAll};
use polkadot_sdk::{
  cumulus_pallet_aura_ext::BlockExecutor,
  cumulus_pallet_parachain_system::ValidationData,
  frame_support::{dispatch::DispatchClass, storage::storage_prefix, traits::ExecuteBlock},
  sp_core::Blake2Hasher,
};
use std::{io::Write, path::Path};

fn assert_quiet_tip(parent: &Header, seal: &Header) {
  let number = *seal.number();
  assert_eq!(number, parent.number() + 1);
  assert_eq!(*seal.parent_hash(), parent.hash());
  assert_eq!(System::parent_hash(), parent.hash());
  assert_eq!(System::block_hash(number - 1), parent.hash());
  assert_eq!(
    ValidationData::<Runtime>::get().unwrap().parent_head.0,
    parent.encode()
  );
  assert_eq!(LastProcessedEpoch::<Runtime>::get(), number);
  assert_eq!(
    *System::block_weight().get(DispatchClass::Normal),
    Weight::zero()
  );
}

fn compare_governance_calendar(storage: &Storage) -> BTreeMap<Vec<u8>, Vec<u8>> {
  let namespace = polkadot_sdk::sp_io::hashing::twox_128(b"Governance");
  let cursor = storage_prefix(b"Governance", b"LastProcessedEpoch");
  storage
    .top
    .iter()
    .filter(|(key, _)| key.starts_with(&namespace) && key.as_slice() != cursor)
    .map(|(key, value)| (key.clone(), value.clone()))
    .collect()
}

// Local native fixture only. The caller must retain the verified sealed hash
// independently; byte decoding and the root check do not prove prior ancestry.
#[derive(Encode, Decode)]
struct QuietCheckpoint {
  parent: Header,
  top: BTreeMap<Vec<u8>, Vec<u8>>,
}

fn load_checkpoint(
  mut bytes: &[u8],
  expected_head: H256,
) -> Result<(TestExternalities, Header), &'static str> {
  let QuietCheckpoint { parent, top } =
    QuietCheckpoint::decode_all(&mut bytes).map_err(|_| "invalid checkpoint encoding")?;
  if parent.hash() != expected_head {
    return Err("checkpoint head differs from verified sealed head");
  }
  let mut ext = TestExternalities::new(Storage {
    top,
    children_default: Default::default(),
  });
  if *ext.backend.root() != *parent.state_root() {
    return Err("checkpoint TOP does not reproduce the sealed state root");
  }
  if ext.execute_with(System::block_number) != *parent.number() {
    return Err("checkpoint System number differs from sealed head");
  }
  Ok((ext, parent))
}

fn restart_importer(
  mut importer: TestExternalities,
  parent: &Header,
  path: Option<&Path>,
) -> (TestExternalities, CanonicalHashWindow) {
  assert!(importer.overlayed_changes().is_empty());
  assert_eq!(*importer.backend.root(), *parent.state_root());
  let top = importer.execute_with(current_top_storage).top;
  let snapshot = QuietCheckpoint {
    parent: parent.clone(),
    top,
  };
  let bytes = snapshot.encode();
  // Fail closed on format, wrong-head and wrong-state controls. Use the small
  // no-output profile to avoid extra large-state reconstruction on export.
  if path.is_none() {
    let mut trailing = bytes.clone();
    trailing.push(0);
    assert_eq!(
      load_checkpoint(&trailing, parent.hash()).err(),
      Some("invalid checkpoint encoding")
    );
    assert_eq!(
      load_checkpoint(&bytes, *parent.parent_hash()).err(),
      Some("checkpoint head differs from verified sealed head")
    );
    let mut altered = QuietCheckpoint::decode_all(&mut bytes.as_slice()).unwrap();
    altered
      .top
      .insert(b"quiet-checkpoint-negative-control".to_vec(), vec![1]);
    assert_eq!(
      load_checkpoint(&altered.encode(), parent.hash()).err(),
      Some("checkpoint TOP does not reproduce the sealed state root")
    );
  }

  drop(importer);
  let (mut restored, restored_parent) = match path {
    Some(path) => {
      let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .unwrap();
      file.write_all(&bytes).unwrap();
      file.sync_all().unwrap();
      drop(file);
      let on_disk = std::fs::read(path).unwrap();
      assert!(
        on_disk == bytes,
        "checkpoint file differs from exported bytes"
      );
      load_checkpoint(&on_disk, parent.hash()).unwrap()
    }
    None => load_checkpoint(&bytes, parent.hash()).unwrap(),
  };
  assert_eq!(&restored_parent, parent);
  assert!(
    restored.execute_with(current_top_storage).top == snapshot.top,
    "restored TOP differs from committed importer TOP"
  );
  let window = CanonicalHashWindow::from_committed(&mut restored, &restored_parent);
  println!(
    "ORDINARY_QUIET_CHECKPOINT block={} head={:?} root={:?} bytes={} persisted={}",
    parent.number(),
    parent.hash(),
    parent.state_root(),
    bytes.len(),
    path.is_some(),
  );
  (restored, window)
}

fn replay_quiet_interval(
  storage: Storage,
  mut parent: Header,
  checkpoint_at: u32,
  checkpoint_path: Option<&Path>,
  expected_first_root: Option<H256>,
) -> (Storage, Header) {
  let start = *parent.number();
  assert!(checkpoint_at >= start + 8);
  let end = checkpoint_at.checked_add(1).unwrap();
  let schedule = compare_governance_calendar(&storage);
  let signer = Sr25519Keyring::Alice.pair();
  let mut author = TestExternalities::new(storage.clone());
  let mut importer = TestExternalities::new(storage);
  let mut author_window = CanonicalHashWindow::from_committed(&mut author, &parent);
  let mut import_window = CanonicalHashWindow::from_committed(&mut importer, &parent);
  let started = std::time::Instant::now();
  for number in start + 1..=end {
    author_window.assert_parent(&mut author, &parent);
    import_window.assert_parent(&mut importer, &parent);
    let data = inherent_data_for(&parent, number);
    let reference = (number - start <= 8).then(|| {
      let input = author.execute_with(current_top_storage);
      author_complete_block_after(
        input,
        &[],
        &parent,
        number,
        UserDemand::ActorOnly,
        &signer,
        0,
        &BTreeMap::new(),
      )
    });
    let recorder = Recorder::<Blake2Hasher>::default();
    author.register_extension(ProofSizeExt::new(RecordingProofSizeProvider::new(
      recorder.clone(),
    )));
    let block = author.execute_with_recorder(recorder.clone(), || {
      let header = Header::new(
        number,
        Default::default(),
        Default::default(),
        parent.hash(),
        Digest {
          logs: vec![DigestItem::PreRuntime(
            polkadot_sdk::sp_consensus_aura::AURA_ENGINE_ID,
            u64::from(number).encode(),
          )],
        },
      );
      Executive::initialize_block(&header);
      let extrinsics = data.create_extrinsics();
      assert_eq!(extrinsics.len(), 3);
      for extrinsic in &extrinsics {
        Executive::apply_extrinsic(extrinsic.clone())
          .unwrap()
          .unwrap();
      }
      Block {
        header: Executive::finalize_block(),
        extrinsics,
      }
    });
    assert!(recorder.estimate_encoded_size() > 0);
    if number == start + 1 {
      if let Some(root) = expected_first_root {
        assert_eq!(
          *block.header.state_root(),
          root,
          "first successor must reproduce the root verified by the exporting run"
        );
      }
      println!(
        "ORDINARY_QUIET_FIRST_SUCCESSOR block={number} parent={:?} root={:?}",
        parent.hash(),
        block.header.state_root()
      );
    }
    if let Some(reference) = &reference {
      assert_eq!(block, reference.block);
    }
    author_window.commit_successor(&mut author, &block.header);

    let sealed = importer.execute_with(|| seal_complete_native_block(&block));
    let recorder = Recorder::<Blake2Hasher>::default();
    importer.register_extension(ProofSizeExt::new(RecordingProofSizeProvider::new(
      recorder.clone(),
    )));
    // Prechecks decide before recording starts; the recorder sees block execution only.
    importer.execute_with(|| {
      crate::apis::validate_context_inherent_geometry(&data).unwrap();
      assert!(data.check_extrinsics(&sealed.clone().into()).ok());
    });
    importer.execute_with_recorder(recorder.clone(), || {
      <BlockExecutor<Runtime, Executive> as ExecuteBlock<Block>>::execute_block(
        sealed.clone().into(),
      );
    });
    assert!(recorder.estimate_encoded_size() > 0);
    import_window.commit_successor(&mut importer, &sealed.header);
    importer.execute_with(|| assert_quiet_tip(&parent, &sealed.header));
    if let Some(reference) = reference {
      importer.execute_with(|| assert_eq!(current_top_storage().top, reference.post_state.top));
    }
    parent = sealed.header;
    if number == checkpoint_at {
      // Keep the author running, but replace the importer and its hash window
      // before importing the successor of this exact sealed head.
      (importer, import_window) = restart_importer(importer, &parent, checkpoint_path);
    }
  }
  let elapsed = started.elapsed();
  let storage = importer.execute_with(current_top_storage);
  assert_eq!(storage.top, author.execute_with(current_top_storage).top);
  assert_eq!(compare_governance_calendar(&storage), schedule);
  assert_construction_parent_matches_state(&mut importer, &parent);
  println!(
    "ORDINARY_QUIET_INTERVAL from={start} end={end} actualBlocks={} differentialBlocks=8 elapsedMs={} projections=0 head={:?} root={:?}",
    end - start,
    elapsed.as_millis(),
    parent.hash(),
    parent.state_root(),
  );
  (storage, parent)
}

#[test]
fn actual_quiet_blocks_match_complete_block_reference() {
  let owner = Sr25519Keyring::Alice.pair();
  let pair = Sr25519Keyring::numeric(0);
  let (storage, funded) = funding::signed_prefix(&owner, [&pair].into_iter());
  let (storage, head) = signed_admission_prefix(storage, funded, &owner);
  let checkpoint_at = *head.number() + 32;
  let (_, last) = replay_quiet_interval(storage, head, checkpoint_at, None, None);
  assert_eq!(*last.number(), checkpoint_at + 1);
}

#[test]
#[ignore = "thousands of exact native author/import blocks; run the explicit qualification profile"]
fn full_ordinary_electorate_quiet_blocks_cross_rotation_and_pruning() {
  let owner = Sr25519Keyring::Alice.pair();
  let pairs = vote_signers(COHORT);
  let (storage, funded) = funding::signed_prefix(&owner, pairs.iter().flatten());
  let (storage, head) = signed_admission_prefix(storage, funded, &owner);
  assert_eq!(*head.number(), 515);
  let count = <Runtime as polkadot_sdk::frame_system::Config>::BlockHashCount::get();
  let period = crate::configs::Period::get();
  let checkpoint_at = (count + 2).max(period + 1);
  let path = std::env::var_os("DEOS_QUIET_CHECKPOINT_OUT").map(std::path::PathBuf::from);
  let (storage, tip) = replay_quiet_interval(storage, head, checkpoint_at, path.as_deref(), None);
  let end = checkpoint_at + 1;
  assert_eq!(*tip.number(), end);
  TestExternalities::new(storage).execute_with(|| {
    assert_eq!(crate::Session::current_index(), end / period);
    assert!(crate::Session::current_index() > 0);
    assert!(System::block_hash(end - count - 1).is_zero());
    assert!(!System::block_hash(end - count).is_zero());
    assert_eq!(Governance::active_proposal_ids(DOMAIN).len(), 3);
    assert!(Governance::proposal_scheduled_maturity_epoch(DOMAIN, FIRST).unwrap() > end);
  });
}

// The caller verifies the artifact checksum and supplies the expected seal
// from the exporting run, not from the file itself.
pub(super) fn verified_checkpoint_input() -> (TestExternalities, Header) {
  let input = std::env::var_os("DEOS_QUIET_CHECKPOINT_IN").expect("checkpoint input path");
  let expected_head = std::env::var("DEOS_QUIET_EXPECTED_HEAD")
    .unwrap()
    .parse::<H256>()
    .unwrap();
  let bytes = std::fs::read(input).unwrap();
  let (original, head) = load_checkpoint(&bytes, expected_head).unwrap();
  println!(
    "ORDINARY_QUIET_RESUME block={} head={:?} root={:?} bytes={}",
    head.number(),
    head.hash(),
    head.state_root(),
    bytes.len()
  );
  (original, head)
}

#[test]
#[ignore = "requires a verified full-electorate checkpoint and explicit native continuation arguments"]
fn resume_full_ordinary_electorate_from_verified_checkpoint() {
  let out = std::env::var_os("DEOS_QUIET_CHECKPOINT_OUT").expect("new checkpoint output path");
  let first_root = std::env::var("DEOS_QUIET_FIRST_SUCCESSOR_ROOT")
    .unwrap()
    .parse::<H256>()
    .unwrap();
  let checkpoint_at = std::env::var("DEOS_QUIET_CHECKPOINT_AT")
    .unwrap()
    .parse::<u32>()
    .unwrap();
  assert!(
    !Path::new(&out).exists(),
    "checkpoint output path must be new"
  );
  let (mut original, head) = verified_checkpoint_input();
  let storage = original.execute_with(|| {
    assert_eq!(LastProcessedEpoch::<Runtime>::get(), *head.number());
    assert_eq!(Governance::active_proposal_ids(DOMAIN).len(), 3);
    for id in [FIRST, SECOND, REFRESH] {
      assert!(Governance::proposal_votes(DOMAIN, id).is_none());
      let due = Governance::proposal_scheduled_maturity_epoch(DOMAIN, id).unwrap();
      assert!(checkpoint_at.checked_add(1).unwrap() < due);
    }
    current_top_storage()
  });
  assert!(*head.number() >= 515);
  drop(original);
  let (storage, tip) = replay_quiet_interval(
    storage,
    head,
    checkpoint_at,
    Some(Path::new(&out)),
    Some(first_root),
  );
  let end = checkpoint_at + 1;
  assert_eq!(*tip.number(), end);
  TestExternalities::new(storage).execute_with(|| {
    let period = crate::configs::Period::get();
    assert_eq!(crate::Session::current_index(), end / period);
    assert_eq!(LastProcessedEpoch::<Runtime>::get(), end);
  });
}
