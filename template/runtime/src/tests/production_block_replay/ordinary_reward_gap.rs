//! Execute an actual quiet interval with committed author/import tries and no clock projection.
use super::*;
use polkadot_sdk::{
  cumulus_pallet_aura_ext::BlockExecutor,
  cumulus_pallet_parachain_system::ValidationData,
  frame_support::{dispatch::DispatchClass, storage::storage_prefix, traits::ExecuteBlock},
  sp_core::Blake2Hasher,
};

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

fn replay_quiet_interval(storage: Storage, mut parent: Header, end: u32) -> (Storage, Header) {
  let start = *parent.number();
  assert!(end >= start + 8);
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
    if let Some(reference) = &reference {
      assert_eq!(block, reference.block);
    }
    author_window.commit_successor(&mut author, &block.header);

    let sealed = importer.execute_with(|| seal_complete_native_block(&block));
    let recorder = Recorder::<Blake2Hasher>::default();
    importer.register_extension(ProofSizeExt::new(RecordingProofSizeProvider::new(
      recorder.clone(),
    )));
    importer.execute_with_recorder(recorder.clone(), || {
      crate::apis::validate_context_inherent_geometry(&data).unwrap();
      assert!(data.check_extrinsics(&sealed.clone().into()).ok());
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
  let end = *head.number() + 32;
  let (_, last) = replay_quiet_interval(storage, head, end);
  assert_eq!(*last.number(), end);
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
  let end = (count + 2).max(period + 1);
  let (storage, _) = replay_quiet_interval(storage, head, end);
  TestExternalities::new(storage).execute_with(|| {
    assert_eq!(crate::Session::current_index(), end / period);
    assert!(crate::Session::current_index() > 0);
    assert!(System::block_hash(end - count - 1).is_zero());
    assert!(!System::block_hash(end - count).is_zero());
    assert_eq!(Governance::active_proposal_ids(DOMAIN).len(), 3);
    assert!(Governance::proposal_scheduled_maturity_epoch(DOMAIN, FIRST).unwrap() > end);
  });
}
