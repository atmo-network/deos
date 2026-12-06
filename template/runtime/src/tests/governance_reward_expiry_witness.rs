//! Native Governance hook witness, isolated from other prefix owners and declared Weight.
use super::common::new_test_ext;
use crate::{AccountId, Governance, Runtime, RuntimeOrigin, System};
use codec::{DecodeAll, Encode};
use pallet_governance::WinningVoteWindows;
use polkadot_sdk::{
  frame_support::{BoundedVec, assert_ok, traits::Hooks},
  sp_core::{
    Blake2Hasher, H256,
    storage::{StateVersion, TRIE_VALUE_NODE_THRESHOLD},
  },
  sp_externalities::set_and_run_with_externalities,
  sp_io::{TestExternalities, storage},
  sp_state_machine::{Ext, OverlayedChanges, create_proof_check_backend},
  sp_trie::{LayoutV1, Trie, TrieDBBuilder, recorder::Recorder},
};
use std::collections::BTreeSet;

#[test]
fn reward_expiry_original_windows_and_root_repair_replay_independently() {
  use crate::configs::governance_config::WinningVoteLookbackEpochs;
  use pallet_governance::WeightInfo;
  type W = crate::weights::pallet_governance::SubstrateWeight<Runtime>;
  const COHORT: u32 = 256;
  let due = 2 + WinningVoteLookbackEpochs::get();
  let inputs: Vec<_> = (0..2u32)
    .map(|group| {
      let accounts = (0..COHORT)
        .map(|index| {
          let mut raw = [0; 32];
          raw[..4].copy_from_slice(&(group * COHORT + index).to_le_bytes());
          raw[31] = 1;
          AccountId::new(raw)
        })
        .collect::<Vec<_>>();
      (7 + group, accounts)
    })
    .collect();
  let sentinel = AccountId::new([0xab; 32]);
  let sentinel_key = WinningVoteWindows::<Runtime>::hashed_key_for(7, &sentinel);
  let keys: Vec<_> = inputs
    .iter()
    .flat_map(|(domain, accounts)| {
      accounts
        .iter()
        .map(move |account| WinningVoteWindows::<Runtime>::hashed_key_for(domain, account))
    })
    .collect();
  let initialize = |block| {
    System::set_block_number(block);
    System::reset_events();
    Governance::on_initialize(block);
  };
  let seed = |domain, item, accounts: Vec<AccountId>| {
    assert_ok!(Governance::record_winning_vote_batch(
      RuntimeOrigin::root(),
      domain,
      item,
      BoundedVec::try_from(accounts).unwrap(),
    ));
  };
  let root = || H256::decode_all(&mut storage::root(StateVersion::V1).as_slice()).unwrap();
  let service = || Governance::on_initialize(due);

  for older_cohort in [false, true] {
    let mut source = new_test_ext();
    source.state_version = StateVersion::V1;
    let (originals, saved_sentinel) = source.execute_with(|| {
      initialize(1);
      if older_cohort {
        seed(inputs[0].0, 90, inputs[0].1.clone());
      }
      initialize(2);
      for (domain, accounts) in &inputs {
        seed(*domain, 100, accounts.clone());
      }
      initialize(3);
      seed(7, 101, vec![sentinel.clone()]);
      for block in 4..due {
        initialize(block);
      }
      System::set_block_number(due);
      System::reset_events();
      assert_eq!(Governance::last_processed_epoch(), due - 1);
      assert_eq!(Governance::expiry_bucket(due).len(), (2 * COHORT) as usize);
      #[cfg(feature = "try-runtime")]
      assert_ok!(<Governance as Hooks<crate::BlockNumber>>::try_state(due));
      (
        keys
          .iter()
          .map(|key| storage::get(key).unwrap().to_vec())
          .collect::<Vec<_>>(),
        storage::get(&sentinel_key).unwrap().to_vec(),
      )
    });
    assert!(
      originals
        .iter()
        .all(|value| value.len() < TRIE_VALUE_NODE_THRESHOLD as usize)
    );
    let distinct = originals.iter().collect::<BTreeSet<_>>().len();
    assert_eq!(distinct, 1 + usize::from(older_cohort));
    source.commit_all().unwrap();
    let (parent, parent_root) = source.into_raw_snapshot();
    let mut plain =
      TestExternalities::from_raw_snapshot(parent.clone(), parent_root, StateVersion::V1);
    let plain_charge = plain.execute_with(service);
    plain.commit_all().unwrap();
    let plain_root = plain.execute_with(root);
    assert_ne!(plain_root, parent_root);

    let recorder = Recorder::<Blake2Hasher>::default();
    let mut observed = TestExternalities::from_raw_snapshot(parent, parent_root, StateVersion::V1);
    let (charged, body, repaired, repaired_root) =
      observed.execute_with_recorder(recorder.clone(), || {
        let charged = service();
        let body = recorder.to_storage_proof();
        let repaired_root = root();
        (charged, body, recorder.to_storage_proof(), repaired_root)
      });
    assert_eq!(charged, plain_charge);
    assert_eq!(repaired_root, plain_root);
    assert_eq!(
      charged,
      W::service_pending_enactments(0)
        + W::service_epoch_catch_up()
        + W::service_expiring_accounts(2 * COHORT)
    );
    let body_nodes = body.iter_nodes().collect::<BTreeSet<_>>();
    let repaired_nodes = repaired.iter_nodes().collect::<BTreeSet<_>>();
    assert!(body_nodes.is_subset(&repaired_nodes));
    let new_root_inputs = repaired_nodes.difference(&body_nodes).count();
    let body_compact = body.to_compact_proof::<Blake2Hasher>(parent_root).unwrap();
    let (body_db, body_root) = body_compact
      .to_memory_db::<Blake2Hasher>(&parent_root)
      .unwrap();
    assert_eq!(body_root, parent_root);
    let trie = TrieDBBuilder::<LayoutV1<Blake2Hasher>>::new(&body_db, &body_root).build();
    for (key, original) in keys.iter().zip(&originals) {
      assert_eq!(trie.get(key).unwrap().as_ref(), Some(original));
    }

    // Replay the actual hook and root through the serialized witness with no parent storage fallback.
    let compact = repaired
      .to_compact_proof::<Blake2Hasher>(parent_root)
      .unwrap();
    let (decoded, decoded_root) = compact
      .to_storage_proof::<Blake2Hasher>(&parent_root)
      .unwrap();
    assert_eq!(decoded_root, parent_root);
    let proof_backend = create_proof_check_backend::<Blake2Hasher>(parent_root, decoded).unwrap();
    let mut overlay = OverlayedChanges::default();
    let mut ext = Ext::new(&mut overlay, &proof_backend, None);
    set_and_run_with_externalities(&mut ext, || {
      assert_eq!(service(), charged);
      assert_eq!(root(), plain_root);
    });
    observed.execute_with(|| {
      assert!(keys.iter().all(|key| !storage::exists(key)));
      assert_eq!(
        storage::get(&sentinel_key).unwrap().as_ref(),
        saved_sentinel.as_slice()
      );
      assert_eq!(Governance::last_processed_epoch(), due);
      assert!(Governance::expiry_bucket(due).is_empty());
      assert_eq!(Governance::expiry_bucket(due + 1).len(), 1);
      #[cfg(feature = "try-runtime")]
      assert_ok!(<Governance as Hooks<crate::BlockNumber>>::try_state(due));
    });
    println!(
      "REWARD_EXPIRY_WITNESS olderCohort={older_cohort} originalKeys={} distinctInlineValues={distinct} inlinePreimageBytes={} bodyRaw={} bodyCompact={} bodyNodes={} addedRootNodes={new_root_inputs} inclusiveRaw={} inclusiveCompact={} charge={charged:?} proofOnlyReplay=true",
      keys.len(),
      originals.iter().map(Vec::len).sum::<usize>(),
      body.encoded_size(),
      body_compact.encoded_size(),
      body_nodes.len(),
      repaired.encoded_size(),
      compact.encoded_size(),
    );
  }
}
