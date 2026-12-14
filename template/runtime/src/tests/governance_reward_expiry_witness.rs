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

const COHORT: u32 = 256;

pub(super) fn cohorts() -> [(u32, Vec<AccountId>); 2] {
  [0, 1].map(|group| {
    let accounts = (0..COHORT)
      .map(|index| {
        let mut raw = [0; 32];
        raw[..4].copy_from_slice(&(group * COHORT + index).to_le_bytes());
        raw[31] = 1;
        AccountId::new(raw)
      })
      .collect();
    (7 + group, accounts)
  })
}

fn keys_for(inputs: &[(u32, Vec<AccountId>)]) -> Vec<Vec<u8>> {
  inputs
    .iter()
    .flat_map(|(domain, accounts)| {
      accounts
        .iter()
        .map(move |account| WinningVoteWindows::<Runtime>::hashed_key_for(domain, account))
    })
    .collect()
}

fn enter_block(block: u32) {
  System::set_block_number(block);
  System::reset_events();
}

fn initialize(block: u32) {
  enter_block(block);
  Governance::on_initialize(block);
}

fn seed(domain: u32, item: u32, accounts: Vec<AccountId>) {
  assert_ok!(Governance::record_winning_vote_batch(
    RuntimeOrigin::root(),
    domain,
    item,
    BoundedVec::try_from(accounts).unwrap(),
  ));
}

fn record_expiry(
  mut source: TestExternalities,
  due: u32,
  keys: &[Vec<u8>],
  originals: &[Vec<u8>],
  label: &str,
) -> TestExternalities {
  use pallet_governance::WeightInfo;
  type W = crate::weights::pallet_governance::SubstrateWeight<Runtime>;
  let root = || H256::decode_all(&mut storage::root(StateVersion::V1).as_slice()).unwrap();
  let service = || Governance::on_initialize(due);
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
  for (key, original) in keys.iter().zip(originals) {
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
  let mut ext = Ext::new(
    &mut overlay,
    &proof_backend,
    None,
    crate::VERSION.state_version(),
  );
  set_and_run_with_externalities(&mut ext, || {
    assert_eq!(service(), charged);
    assert_eq!(root(), plain_root);
  });

  let classes = originals.iter().collect::<BTreeSet<_>>();
  let external: Vec<_> = classes
    .iter()
    .filter(|value| value.len() >= TRIE_VALUE_NODE_THRESHOLD as usize)
    .collect();
  let external_classes = external.len();
  for (index, &value) in external.iter().enumerate() {
    assert!(body_nodes.contains(value));
    // Prove all value membership above; use the two edge classes for removal controls.
    if index != 0 && index + 1 != external_classes {
      continue;
    }
    // Removing one detached original must affect precisely the keys sharing it.
    let missing = polkadot_sdk::sp_trie::StorageProof::new(
      body.iter_nodes().filter(|node| node != value).cloned(),
    )
    .into_memory_db::<Blake2Hasher>();
    let trie = TrieDBBuilder::<LayoutV1<Blake2Hasher>>::new(&missing, &parent_root).build();
    for (key, original) in keys.iter().zip(originals) {
      if original == *value {
        assert!(trie.get(key).is_err());
      } else {
        assert_eq!(trie.get(key).unwrap().as_ref(), Some(original));
      }
    }
  }
  let widths: BTreeSet<_> = originals.iter().map(Vec::len).collect();
  println!(
    "REWARD_EXPIRY_WITNESS case={label} epoch={due} originalKeys={} valueWidths={widths:?} valueClasses={} externalValueClasses={external_classes} bodyRaw={} bodyCompact={} bodyNodes={} addedRootNodes={new_root_inputs} inclusiveRaw={} inclusiveCompact={} charge={charged:?} proofOnlyReplay=true",
    keys.len(),
    classes.len(),
    body.encoded_size(),
    body_compact.encoded_size(),
    body_nodes.len(),
    repaired.encoded_size(),
    compact.encoded_size(),
  );
  observed
}

#[test]
fn reward_expiry_original_windows_and_root_repair_replay_independently() {
  use crate::configs::governance_config::WinningVoteLookbackEpochs;
  let due = 2 + WinningVoteLookbackEpochs::get();
  let inputs = cohorts();
  let sentinel = AccountId::new([0xab; 32]);
  let sentinel_key = WinningVoteWindows::<Runtime>::hashed_key_for(7, &sentinel);
  let keys = keys_for(&inputs);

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
    let label = if older_cohort {
      "inline-two"
    } else {
      "inline-one"
    };
    let mut observed = record_expiry(source, due, &keys, &originals, label);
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
  }
}

fn seed_unique_windows(domain: u32, epoch: u32, accounts: &[AccountId]) {
  // Four base-4 digits distinguish all 256 accounts. Each item takes one quarter of a cohort.
  assert_eq!(accounts.len(), COHORT as usize);
  for digit in 0..4 {
    for value in 0..4 {
      let winners = accounts
        .iter()
        .enumerate()
        .filter(|(index, _)| ((*index >> (2 * digit)) & 3) == value as usize)
        .map(|(_, account)| account.clone())
        .collect::<Vec<_>>();
      assert_eq!(winners.len(), COHORT as usize / 4);
      seed(
        domain,
        domain * 1000 + epoch * 100 + 4 * digit + value,
        winners,
      );
    }
  }
}

pub(super) const MIXED_EXPIRY_DUE: u32 = 4;
const EVICT: usize = COHORT as usize / 4;
const RETAIN_WIDE: usize = COHORT as usize / 2;

/// Prepare mixed widths through the Root batch API; this is not admitted block history.
pub(super) fn seed_mixed_expiry_epoch(inputs: &[(u32, Vec<AccountId>); 2], epoch: u32) {
  use pallet_governance::ExpiryArrivalReservations;
  assert_eq!(System::block_number(), epoch);
  let start = [0, EVICT, RETAIN_WIDE][(epoch - 1) as usize];
  for (domain, accounts) in inputs {
    if epoch == 1 {
      seed_unique_windows(*domain, epoch, accounts);
    } else {
      for slot in 0..4 {
        seed(
          *domain,
          domain * 1000 + epoch * 100 + slot,
          accounts[start..].to_vec(),
        );
      }
    }
  }
  let touches = 2 * (COHORT as usize - start);
  assert_eq!(
    ExpiryArrivalReservations::<Runtime>::get(),
    (epoch, touches as u32)
  );
  assert_eq!(
    Governance::expiry_bucket(epoch + (MIXED_EXPIRY_DUE - 1)).len(),
    touches
  );
}

#[test]
fn mixed_retention_and_deletion_share_one_expiry_witness() {
  use crate::RuntimeEvent;
  const DUE: u32 = MIXED_EXPIRY_DUE;
  let mut source = new_test_ext();
  source.state_version = StateVersion::V1;
  let inputs = cohorts();
  let keys = keys_for(&inputs);
  let (originals, future, expected_evictions) = source.execute_with(|| {
    for epoch in 1..DUE {
      initialize(epoch);
      seed_mixed_expiry_epoch(&inputs, epoch);
    }
    enter_block(DUE);
    assert_eq!(Governance::last_processed_epoch(), DUE - 1);
    let due = Governance::expiry_bucket(DUE);
    assert_eq!(due.len(), keys.len());
    let evict: BTreeSet<_> = inputs
      .iter()
      .flat_map(|(domain, accounts)| {
        accounts[..EVICT]
          .iter()
          .map(move |account| (*domain, account.clone()))
      })
      .collect();
    let expected_evictions = due
      .iter()
      .filter_map(|touch| {
        let key = (touch.domain, touch.account.clone());
        evict.contains(&key).then_some((key, DUE))
      })
      .collect::<Vec<_>>();
    assert_eq!(expected_evictions.len(), evict.len());
    #[cfg(feature = "try-runtime")]
    assert_ok!(<Governance as Hooks<crate::BlockNumber>>::try_state(DUE));
    (
      keys
        .iter()
        .map(|key| storage::get(key).unwrap().to_vec())
        .collect::<Vec<_>>(),
      [DUE + 1, DUE + 2].map(Governance::expiry_bucket),
      expected_evictions,
    )
  });
  assert_eq!(originals.iter().collect::<BTreeSet<_>>().len(), keys.len());
  for (index, original) in originals.iter().enumerate() {
    let offset = index % COHORT as usize;
    let width = if offset < EVICT {
      28
    } else if offset < RETAIN_WIDE {
      44
    } else {
      60
    };
    assert_eq!(original.len(), width);
  }
  let mut observed = record_expiry(source, DUE, &keys, &originals, "mixed-retention");
  observed.execute_with(|| {
    assert_eq!(Governance::last_processed_epoch(), DUE);
    assert!(Governance::expiry_bucket(DUE).is_empty());
    assert_eq!([DUE + 1, DUE + 2].map(Governance::expiry_bucket), future);
    let evictions = System::events()
      .into_iter()
      .filter_map(|record| match record.event {
        RuntimeEvent::Governance(pallet_governance::Event::WinningVoteWindowEvicted {
          domain,
          account,
          epoch,
        }) => Some(((domain, account), epoch)),
        _ => None,
      })
      .collect::<Vec<_>>();
    assert_eq!(evictions, expected_evictions);
    for ((domain, accounts), cohort_keys) in inputs.iter().zip(keys.chunks_exact(COHORT as usize)) {
      for (offset, (account, key)) in accounts.iter().zip(cohort_keys).enumerate() {
        let retained = WinningVoteWindows::<Runtime>::get(domain, account);
        if offset < EVICT {
          assert!(retained.is_none());
          assert!(!storage::exists(key));
        } else {
          let (wins, width) = if offset < RETAIN_WIDE {
            (4, 28)
          } else {
            (8, 44)
          };
          assert_eq!(retained.unwrap().rolling_sum, wins);
          assert_eq!(storage::get(key).unwrap().len(), width);
        }
      }
    }
    #[cfg(feature = "try-runtime")]
    assert_ok!(<Governance as Hooks<crate::BlockNumber>>::try_state(DUE));
  });
}

#[test]
fn full_reward_windows_replay_each_retention_transition() {
  use crate::configs::governance_config::{
    MaxWinningVoteItemsPerEpoch, MaxWinningVotesPerEpoch, WinningVoteLookbackEpochs,
  };
  use pallet_governance::ExpiryArrivalReservations;
  assert_eq!(WinningVoteLookbackEpochs::get(), 3);
  assert_eq!(MaxWinningVoteItemsPerEpoch::get(), 4);
  assert_eq!(MaxWinningVotesPerEpoch::get(), 4);
  let inputs = cohorts();
  let keys = keys_for(&inputs);
  for (label, classes) in [
    ("wide-shared", 1),
    ("wide-distinct", 2),
    ("wide-unique", keys.len()),
  ] {
    let mut source = new_test_ext();
    source.state_version = StateVersion::V1;
    source.execute_with(|| {
      for epoch in 1..=3 {
        initialize(epoch);
        for (domain, accounts) in &inputs {
          // Repeated winners fill the slot but reserve only one touch per account and epoch.
          if classes == keys.len() {
            seed_unique_windows(*domain, epoch, accounts);
          } else {
            let class = if classes == 2 { *domain * 1000 } else { 0 };
            for slot in 0..4 {
              seed(*domain, class + epoch * 100 + slot, accounts.clone());
            }
          }
        }
        assert_eq!(
          ExpiryArrivalReservations::<Runtime>::get(),
          (epoch, 2 * COHORT)
        );
        assert_eq!(Governance::expiry_bucket(epoch + 3).len(), keys.len());
      }
    });
    for (due, width, retained) in [(4, 60, 8), (5, 44, 4), (6, 28, 0)] {
      let originals = source.execute_with(|| {
        enter_block(due);
        assert_eq!(Governance::last_processed_epoch(), due - 1);
        assert_eq!(Governance::expiry_bucket(due).len(), keys.len());
        #[cfg(feature = "try-runtime")]
        assert_ok!(<Governance as Hooks<crate::BlockNumber>>::try_state(due));
        keys
          .iter()
          .map(|key| storage::get(key).unwrap().to_vec())
          .collect::<Vec<_>>()
      });
      assert!(originals.iter().all(|value| value.len() == width));
      assert_eq!(originals.iter().collect::<BTreeSet<_>>().len(), classes);
      source = record_expiry(source, due, &keys, &originals, label);
      source.execute_with(|| {
        assert_eq!(Governance::last_processed_epoch(), due);
        assert!(Governance::expiry_bucket(due).is_empty());
        for (domain, accounts) in &inputs {
          for account in accounts {
            let window = WinningVoteWindows::<Runtime>::get(domain, account);
            if retained == 0 {
              assert!(window.is_none());
            } else {
              assert_eq!(window.unwrap().rolling_sum, retained);
            }
          }
        }
        #[cfg(feature = "try-runtime")]
        assert_ok!(<Governance as Hooks<crate::BlockNumber>>::try_state(due));
      });
    }
  }
}
