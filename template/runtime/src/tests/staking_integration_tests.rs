use super::common::*;
use crate::{Assets, Governance, RuntimeEvent, RuntimeOrigin, Staking, System};
use codec::Encode;
#[cfg(not(feature = "runtime-benchmarks"))]
use polkadot_sdk::frame_support::traits::fungibles::Mutate as FungiblesMutate;
use polkadot_sdk::frame_support::{
  PalletId, assert_noop, assert_ok,
  traits::{
    Hooks,
    fungibles::{Inspect, metadata::Inspect as MetadataInspect},
  },
  weights::Weight,
};
use polkadot_sdk::sp_runtime::FixedU128;

fn approved_governance_outcome(
  approved_epoch: u32,
  winner_count: u32,
) -> pallet_governance::FinalizedProposalOutcome<u32> {
  pallet_governance::FinalizedProposalOutcome::Approved {
    approval: pallet_governance::ProposalApproval {
      approved_epoch,
      winner_count,
    },
    enactment: pallet_governance::ProposalEnactmentOutcome::NotAttempted,
  }
}

fn rejected_governance_outcome(
  finalized_epoch: u32,
  reason: pallet_governance::ProposalRejectionReason,
) -> pallet_governance::FinalizedProposalOutcome<u32> {
  pallet_governance::FinalizedProposalOutcome::Rejected {
    finalized_epoch,
    reason,
  }
}

#[cfg(not(feature = "runtime-benchmarks"))]
fn veto_cancelled_governance_outcome(
  finalized_epoch: u32,
  veto_weight: u128,
) -> pallet_governance::FinalizedProposalOutcome<u32> {
  pallet_governance::FinalizedProposalOutcome::VetoCancelled {
    finalized_epoch,
    veto_weight: veto_weight.into(),
  }
}

fn advance_to_block(target: crate::BlockNumber) {
  while System::block_number() < target {
    let current = System::block_number();
    Staking::on_finalize(current);
    System::reset_events();
    let next = current.saturating_add(1);
    System::set_block_number(next);
    let _ = Staking::on_initialize(next);
    let _ = Governance::on_initialize(next);
  }
}

#[test]
#[cfg(not(feature = "runtime-benchmarks"))]
fn native_governance_asset_withdraw_proves_original_pending_unlock_domain() {
  use codec::Encode;
  use pallet_staking::PendingNativeGovernanceAssetUnlocks;
  use polkadot_sdk::{
    frame_support::traits::StorageInfoTrait,
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let mut ext = new_test_ext();
  let old_pending = ext.execute_with(|| {
    assert_ok!(create_test_asset(0, &ALICE));
    assert_ok!(mint_tokens(0, &ALICE, &BOB, 100));
    assert_ok!(Staking::lock_native_asset_for_governance(
      RuntimeOrigin::signed(BOB),
      0,
      20,
    ));
    assert_ok!(Staking::request_unlock_native_asset_for_governance(
      RuntimeOrigin::signed(BOB),
      0,
      5,
    ));
    let pending = PendingNativeGovernanceAssetUnlocks::<crate::Runtime>::get(&BOB, 0)
      .expect("pending governance asset unlock");
    System::set_block_number(pending.unlock_block);
    pending.encode()
  });
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let pending_key = PendingNativeGovernanceAssetUnlocks::<crate::Runtime>::hashed_key_for(&BOB, 0);
  assert_eq!(pending_key.len(), 100);
  let info = <crate::AllPalletsWithSystem as StorageInfoTrait>::storage_info();
  let pending_info = info
    .iter()
    .find(|info| {
      info.pallet_name == b"Staking" && info.storage_name == b"PendingNativeGovernanceAssetUnlocks"
    })
    .expect("Staking.PendingNativeGovernanceAssetUnlocks storage info is declared");
  assert_eq!(pending_info.max_size, Some(92));
  let bob_asset_before = ext.execute_with(|| <Assets as Inspect<_>>::balance(0, &BOB));
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    assert_ok!(Staking::withdraw_unlocked_native_asset_for_governance(
      RuntimeOrigin::signed(BOB),
      0,
    ));
  });
  ext.execute_with(|| {
    assert!(PendingNativeGovernanceAssetUnlocks::<crate::Runtime>::get(&BOB, 0).is_none());
    assert_eq!(
      <Assets as Inspect<_>>::balance(0, &BOB),
      bob_asset_before + 5
    );
  });
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  assert_eq!(
    read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &pending_key, None, None).unwrap(),
    Some(old_pending)
  );
}

#[test]
#[cfg(not(feature = "runtime-benchmarks"))]
fn native_governance_asset_unlock_request_proves_original_lock_and_total_domains() {
  use codec::Encode;
  use pallet_staking::{
    NativeGovernanceAssetLocked, PendingNativeGovernanceAssetUnlocks,
    TotalNativeGovernanceAssetLocked,
  };
  use polkadot_sdk::{
    frame_support::traits::StorageInfoTrait,
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let mut ext = new_test_ext();
  let (old_lock, old_total) = ext.execute_with(|| {
    assert_ok!(create_test_asset(0, &ALICE));
    assert_ok!(mint_tokens(0, &ALICE, &BOB, 100));
    assert_ok!(Staking::lock_native_asset_for_governance(
      RuntimeOrigin::signed(BOB),
      0,
      20,
    ));
    (
      NativeGovernanceAssetLocked::<crate::Runtime>::get(&BOB, 0).encode(),
      TotalNativeGovernanceAssetLocked::<crate::Runtime>::get(0).encode(),
    )
  });
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let lock_key = NativeGovernanceAssetLocked::<crate::Runtime>::hashed_key_for(&BOB, 0);
  let total_key = TotalNativeGovernanceAssetLocked::<crate::Runtime>::hashed_key_for(0);
  assert_eq!((lock_key.len(), total_key.len()), (100, 52));
  let info = <crate::AllPalletsWithSystem as StorageInfoTrait>::storage_info();
  let max_size = |name: &[u8]| {
    info
      .iter()
      .find(|info| info.pallet_name == b"Staking" && info.storage_name == name)
      .and_then(|info| info.max_size)
  };
  assert_eq!(max_size(b"NativeGovernanceAssetLocked"), Some(84));
  assert_eq!(max_size(b"TotalNativeGovernanceAssetLocked"), Some(36));
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    assert_ok!(Staking::request_unlock_native_asset_for_governance(
      RuntimeOrigin::signed(BOB),
      0,
      5,
    ));
  });
  ext.execute_with(|| {
    assert_eq!(
      NativeGovernanceAssetLocked::<crate::Runtime>::get(&BOB, 0),
      15
    );
    assert_eq!(
      TotalNativeGovernanceAssetLocked::<crate::Runtime>::get(0),
      15
    );
    assert_eq!(
      PendingNativeGovernanceAssetUnlocks::<crate::Runtime>::get(&BOB, 0)
        .expect("pending governance asset unlock")
        .amount,
      5
    );
  });
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  let read =
    |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None).unwrap();
  assert_eq!(read(&lock_key), Some(old_lock));
  assert_eq!(read(&total_key), Some(old_total));
}

#[test]
#[cfg(not(feature = "runtime-benchmarks"))]
fn native_governance_asset_second_unlock_request_proves_original_pending_domain() {
  use codec::Encode;
  use pallet_staking::{
    NativeGovernanceAssetLocked, PendingNativeGovernanceAssetUnlocks,
    TotalNativeGovernanceAssetLocked,
  };
  use polkadot_sdk::{
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let mut ext = new_test_ext();
  let (old_lock, old_pending, old_total) = ext.execute_with(|| {
    assert_ok!(create_test_asset(0, &ALICE));
    assert_ok!(mint_tokens(0, &ALICE, &BOB, 100));
    assert_ok!(Staking::lock_native_asset_for_governance(
      RuntimeOrigin::signed(BOB),
      0,
      20,
    ));
    assert_ok!(Staking::request_unlock_native_asset_for_governance(
      RuntimeOrigin::signed(BOB),
      0,
      5,
    ));
    (
      NativeGovernanceAssetLocked::<crate::Runtime>::get(&BOB, 0).encode(),
      PendingNativeGovernanceAssetUnlocks::<crate::Runtime>::get(&BOB, 0)
        .expect("pending governance asset unlock")
        .encode(),
      TotalNativeGovernanceAssetLocked::<crate::Runtime>::get(0).encode(),
    )
  });
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let lock_key = NativeGovernanceAssetLocked::<crate::Runtime>::hashed_key_for(&BOB, 0);
  let pending_key = PendingNativeGovernanceAssetUnlocks::<crate::Runtime>::hashed_key_for(&BOB, 0);
  let total_key = TotalNativeGovernanceAssetLocked::<crate::Runtime>::hashed_key_for(0);
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    assert_ok!(Staking::request_unlock_native_asset_for_governance(
      RuntimeOrigin::signed(BOB),
      0,
      2,
    ));
  });
  ext.execute_with(|| {
    assert_eq!(
      NativeGovernanceAssetLocked::<crate::Runtime>::get(&BOB, 0),
      13
    );
    assert_eq!(
      PendingNativeGovernanceAssetUnlocks::<crate::Runtime>::get(&BOB, 0)
        .expect("pending unlock")
        .amount,
      7
    );
    assert_eq!(
      TotalNativeGovernanceAssetLocked::<crate::Runtime>::get(0),
      13
    );
  });
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  let read =
    |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None).unwrap();
  assert_eq!(read(&lock_key), Some(old_lock));
  assert_eq!(read(&pending_key), Some(old_pending));
  assert_eq!(read(&total_key), Some(old_total));
}

#[test]
#[cfg(not(feature = "runtime-benchmarks"))]
fn native_governance_asset_full_unlock_proves_original_lock_and_total_domains() {
  use codec::Encode;
  use pallet_staking::{
    NativeGovernanceAssetLocked, PendingNativeGovernanceAssetUnlocks,
    TotalNativeGovernanceAssetLocked,
  };
  use polkadot_sdk::{
    frame_support::traits::StorageInfoTrait,
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let mut ext = new_test_ext();
  let (old_lock, old_total) = ext.execute_with(|| {
    assert_ok!(create_test_asset(0, &ALICE));
    assert_ok!(mint_tokens(0, &ALICE, &BOB, 100));
    assert_ok!(Staking::lock_native_asset_for_governance(
      RuntimeOrigin::signed(BOB),
      0,
      20,
    ));
    (
      NativeGovernanceAssetLocked::<crate::Runtime>::get(&BOB, 0).encode(),
      TotalNativeGovernanceAssetLocked::<crate::Runtime>::get(0).encode(),
    )
  });
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let lock_key = NativeGovernanceAssetLocked::<crate::Runtime>::hashed_key_for(&BOB, 0);
  let total_key = TotalNativeGovernanceAssetLocked::<crate::Runtime>::hashed_key_for(0);
  assert_eq!((lock_key.len(), total_key.len()), (100, 52));
  let info = <crate::AllPalletsWithSystem as StorageInfoTrait>::storage_info();
  let max_size = |name: &[u8]| {
    info
      .iter()
      .find(|info| info.pallet_name == b"Staking" && info.storage_name == name)
      .and_then(|info| info.max_size)
  };
  assert_eq!(max_size(b"NativeGovernanceAssetLocked"), Some(84));
  assert_eq!(max_size(b"TotalNativeGovernanceAssetLocked"), Some(36));
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    assert_ok!(Staking::request_unlock_native_asset_for_governance(
      RuntimeOrigin::signed(BOB),
      0,
      20,
    ));
  });
  ext.execute_with(|| {
    assert!(!NativeGovernanceAssetLocked::<crate::Runtime>::contains_key(&BOB, 0));
    assert_eq!(
      NativeGovernanceAssetLocked::<crate::Runtime>::get(&BOB, 0),
      0
    );
    assert!(!TotalNativeGovernanceAssetLocked::<crate::Runtime>::contains_key(0));
    assert_eq!(
      PendingNativeGovernanceAssetUnlocks::<crate::Runtime>::get(&BOB, 0)
        .expect("pending governance asset unlock")
        .amount,
      20
    );
  });
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  let read =
    |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None).unwrap();
  assert_eq!(read(&lock_key), Some(old_lock));
  assert_eq!(read(&total_key), Some(old_total));
}

#[test]
#[cfg(not(feature = "runtime-benchmarks"))]
fn native_governance_asset_initial_lock_authenticates_prior_absence() {
  use pallet_staking::{NativeGovernanceAssetLocked, TotalNativeGovernanceAssetLocked};
  use polkadot_sdk::{
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let mut ext = new_test_ext();
  ext.execute_with(|| {
    assert_ok!(create_test_asset(0, &ALICE));
    assert_ok!(mint_tokens(0, &ALICE, &BOB, 100));
  });
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let lock_key = NativeGovernanceAssetLocked::<crate::Runtime>::hashed_key_for(&BOB, 0);
  let total_key = TotalNativeGovernanceAssetLocked::<crate::Runtime>::hashed_key_for(0);
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    assert_ok!(Staking::lock_native_asset_for_governance(
      RuntimeOrigin::signed(BOB),
      0,
      20,
    ));
  });
  ext.execute_with(|| {
    assert_eq!(
      NativeGovernanceAssetLocked::<crate::Runtime>::get(&BOB, 0),
      20
    );
    assert_eq!(
      TotalNativeGovernanceAssetLocked::<crate::Runtime>::get(0),
      20
    );
  });
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  let read = |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
  assert_eq!(read(&lock_key).unwrap(), None);
  assert_eq!(read(&total_key).unwrap(), None);
}

#[test]
#[cfg(not(feature = "runtime-benchmarks"))]
fn native_governance_asset_lock_topup_proves_original_lock_and_total_domains() {
  use codec::Encode;
  use pallet_staking::{NativeGovernanceAssetLocked, TotalNativeGovernanceAssetLocked};
  use polkadot_sdk::{
    frame_support::traits::StorageInfoTrait,
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let mut ext = new_test_ext();
  let (old_lock, old_total) = ext.execute_with(|| {
    assert_ok!(create_test_asset(0, &ALICE));
    assert_ok!(mint_tokens(0, &ALICE, &BOB, 100));
    assert_ok!(Staking::lock_native_asset_for_governance(
      RuntimeOrigin::signed(BOB),
      0,
      20,
    ));
    (
      NativeGovernanceAssetLocked::<crate::Runtime>::get(&BOB, 0).encode(),
      TotalNativeGovernanceAssetLocked::<crate::Runtime>::get(0).encode(),
    )
  });
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let lock_key = NativeGovernanceAssetLocked::<crate::Runtime>::hashed_key_for(&BOB, 0);
  let total_key = TotalNativeGovernanceAssetLocked::<crate::Runtime>::hashed_key_for(0);
  assert_eq!((lock_key.len(), total_key.len()), (100, 52));
  let info = <crate::AllPalletsWithSystem as StorageInfoTrait>::storage_info();
  let max_size = |name: &[u8]| {
    info
      .iter()
      .find(|info| info.pallet_name == b"Staking" && info.storage_name == name)
      .and_then(|info| info.max_size)
  };
  assert_eq!(max_size(b"NativeGovernanceAssetLocked"), Some(84));
  assert_eq!(max_size(b"TotalNativeGovernanceAssetLocked"), Some(36));
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    assert_ok!(Staking::lock_native_asset_for_governance(
      RuntimeOrigin::signed(BOB),
      0,
      10,
    ));
  });
  ext.execute_with(|| {
    assert_eq!(
      NativeGovernanceAssetLocked::<crate::Runtime>::get(&BOB, 0),
      30
    );
    assert_eq!(
      TotalNativeGovernanceAssetLocked::<crate::Runtime>::get(0),
      30
    );
  });
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  let read =
    |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None).unwrap();
  assert_eq!(read(&lock_key), Some(old_lock));
  assert_eq!(read(&total_key), Some(old_total));
}

#[test]
#[cfg(not(feature = "runtime-benchmarks"))]
fn native_governance_lp_second_unlock_request_proves_original_pending_domain() {
  use codec::Encode;
  use pallet_staking::{
    AccountNativeLpLocked, NativeGovernanceLpLocks, PendingNativeGovernanceLpUnlocks,
    TotalNativeLpLocked,
  };
  use polkadot_sdk::{
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let mut ext = new_test_ext();
  let (old_lock, old_pending, old_account, old_total) = ext.execute_with(|| {
    assert_ok!(create_test_asset(0, &ALICE));
    assert_ok!(Staking::register_staking_asset(RuntimeOrigin::root(), 0));
    setup_native_staking_lp_nomination(BOB, ALICE, 20);
    let pool = Staking::native_staking_liquidity_pool().expect("native staking pool");
    assert_ok!(Staking::lock_native_lp_for_governance(
      RuntimeOrigin::signed(BOB),
      pool.lp_asset_id,
      10,
    ));
    assert_ok!(Staking::request_unlock_native_lp_for_governance(
      RuntimeOrigin::signed(BOB),
      5,
    ));
    (
      NativeGovernanceLpLocks::<crate::Runtime>::get(&BOB)
        .expect("governance lock")
        .encode(),
      PendingNativeGovernanceLpUnlocks::<crate::Runtime>::get(&BOB)
        .expect("pending governance unlock")
        .encode(),
      AccountNativeLpLocked::<crate::Runtime>::get(&BOB).encode(),
      TotalNativeLpLocked::<crate::Runtime>::get().encode(),
    )
  });
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let lock_key = NativeGovernanceLpLocks::<crate::Runtime>::hashed_key_for(&BOB);
  let pending_key = PendingNativeGovernanceLpUnlocks::<crate::Runtime>::hashed_key_for(&BOB);
  let account_key = AccountNativeLpLocked::<crate::Runtime>::hashed_key_for(&BOB);
  let total_key = TotalNativeLpLocked::<crate::Runtime>::hashed_key();
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    assert_ok!(Staking::request_unlock_native_lp_for_governance(
      RuntimeOrigin::signed(BOB),
      2,
    ));
  });
  ext.execute_with(|| {
    assert_eq!(
      NativeGovernanceLpLocks::<crate::Runtime>::get(&BOB)
        .expect("governance lock")
        .amount,
      3
    );
    assert_eq!(
      PendingNativeGovernanceLpUnlocks::<crate::Runtime>::get(&BOB)
        .expect("pending unlock")
        .amount,
      7
    );
    assert_eq!(AccountNativeLpLocked::<crate::Runtime>::get(&BOB), 23);
    assert_eq!(TotalNativeLpLocked::<crate::Runtime>::get(), 23);
  });
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  let read =
    |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None).unwrap();
  assert_eq!(read(&lock_key), Some(old_lock));
  assert_eq!(read(&pending_key), Some(old_pending));
  assert_eq!(read(&account_key), Some(old_account));
  assert_eq!(read(&total_key), Some(old_total));
}

#[test]
#[cfg(not(feature = "runtime-benchmarks"))]
fn native_governance_lp_withdraw_proves_original_pending_unlock_domain() {
  use codec::Encode;
  use pallet_staking::PendingNativeGovernanceLpUnlocks;
  use polkadot_sdk::{
    frame_support::traits::StorageInfoTrait,
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let mut ext = new_test_ext();
  let (lp_asset_id, old_pending) = ext.execute_with(|| {
    assert_ok!(create_test_asset(0, &ALICE));
    assert_ok!(Staking::register_staking_asset(RuntimeOrigin::root(), 0));
    setup_native_staking_lp_nomination(BOB, ALICE, 20);
    let pool = Staking::native_staking_liquidity_pool().expect("native staking pool");
    assert_ok!(Staking::lock_native_lp_for_governance(
      RuntimeOrigin::signed(BOB),
      pool.lp_asset_id,
      10,
    ));
    assert_ok!(Staking::request_unlock_native_lp_for_governance(
      RuntimeOrigin::signed(BOB),
      5,
    ));
    let pending = PendingNativeGovernanceLpUnlocks::<crate::Runtime>::get(&BOB)
      .expect("pending governance unlock");
    System::set_block_number(pending.unlock_block);
    (pool.lp_asset_id, pending.encode())
  });
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let pending_key = PendingNativeGovernanceLpUnlocks::<crate::Runtime>::hashed_key_for(&BOB);
  assert_eq!(pending_key.len(), 80);
  let info = <crate::AllPalletsWithSystem as StorageInfoTrait>::storage_info();
  let pending_info = info
    .iter()
    .find(|info| {
      info.pallet_name == b"Staking" && info.storage_name == b"PendingNativeGovernanceLpUnlocks"
    })
    .expect("Staking.PendingNativeGovernanceLpUnlocks storage info is declared");
  assert_eq!(pending_info.max_size, Some(72));
  let bob_lp_before = ext.execute_with(|| <Assets as Inspect<_>>::balance(lp_asset_id, &BOB));
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    assert_ok!(Staking::withdraw_unlocked_native_lp_for_governance(
      RuntimeOrigin::signed(BOB),
    ));
  });
  ext.execute_with(|| {
    assert!(PendingNativeGovernanceLpUnlocks::<crate::Runtime>::get(&BOB).is_none());
    assert_eq!(
      <Assets as Inspect<_>>::balance(lp_asset_id, &BOB),
      bob_lp_before + 5
    );
  });
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  assert_eq!(
    read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &pending_key, None, None).unwrap(),
    Some(old_pending)
  );
}

#[test]
#[cfg(not(feature = "runtime-benchmarks"))]
fn native_governance_lp_unlock_request_proves_original_lock_and_total_domains() {
  use codec::Encode;
  use pallet_staking::{
    AccountNativeLpLocked, NativeGovernanceLpLocks, PendingNativeGovernanceLpUnlocks,
    TotalNativeLpLocked,
  };
  use polkadot_sdk::{
    frame_support::traits::StorageInfoTrait,
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let mut ext = new_test_ext();
  let (old_lock, old_total, old_account) = ext.execute_with(|| {
    assert_ok!(create_test_asset(0, &ALICE));
    assert_ok!(Staking::register_staking_asset(RuntimeOrigin::root(), 0));
    setup_native_staking_lp_nomination(BOB, ALICE, 20);
    let pool = Staking::native_staking_liquidity_pool().expect("native staking pool");
    assert_ok!(Staking::lock_native_lp_for_governance(
      RuntimeOrigin::signed(BOB),
      pool.lp_asset_id,
      10,
    ));
    (
      NativeGovernanceLpLocks::<crate::Runtime>::get(&BOB)
        .expect("governance lock")
        .encode(),
      TotalNativeLpLocked::<crate::Runtime>::get().encode(),
      AccountNativeLpLocked::<crate::Runtime>::get(&BOB).encode(),
    )
  });
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let lock_key = NativeGovernanceLpLocks::<crate::Runtime>::hashed_key_for(&BOB);
  let total_key = TotalNativeLpLocked::<crate::Runtime>::hashed_key();
  let account_key = AccountNativeLpLocked::<crate::Runtime>::hashed_key_for(&BOB);
  assert_eq!(
    (lock_key.len(), total_key.len(), account_key.len()),
    (80, 32, 80)
  );
  let info = <crate::AllPalletsWithSystem as StorageInfoTrait>::storage_info();
  let max_size = |name: &[u8]| {
    info
      .iter()
      .find(|info| info.pallet_name == b"Staking" && info.storage_name == name)
      .and_then(|info| info.max_size)
  };
  assert_eq!(max_size(b"NativeGovernanceLpLocks"), Some(68));
  assert_eq!(max_size(b"TotalNativeLpLocked"), Some(16));
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    assert_ok!(Staking::request_unlock_native_lp_for_governance(
      RuntimeOrigin::signed(BOB),
      5,
    ));
  });
  ext.execute_with(|| {
    assert_eq!(
      NativeGovernanceLpLocks::<crate::Runtime>::get(&BOB)
        .expect("remaining governance lock")
        .amount,
      5
    );
    assert_eq!(TotalNativeLpLocked::<crate::Runtime>::get(), 25);
    assert_eq!(AccountNativeLpLocked::<crate::Runtime>::get(&BOB), 25);
    assert_eq!(
      PendingNativeGovernanceLpUnlocks::<crate::Runtime>::get(&BOB)
        .expect("pending governance unlock")
        .amount,
      5
    );
  });
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  let read =
    |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None).unwrap();
  assert_eq!(read(&lock_key), Some(old_lock));
  assert_eq!(read(&total_key), Some(old_total));
  assert_eq!(read(&account_key), Some(old_account));
}

#[test]
#[cfg(not(feature = "runtime-benchmarks"))]
fn native_governance_lp_full_unlock_proves_original_lock_and_total_domains() {
  use codec::Encode;
  use pallet_staking::{
    AccountNativeLpLocked, NativeGovernanceLpLocks, PendingNativeGovernanceLpUnlocks,
    TotalNativeLpLocked,
  };
  use polkadot_sdk::{
    frame_support::traits::StorageInfoTrait,
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let mut ext = new_test_ext();
  let (old_lock, old_total, old_account) = ext.execute_with(|| {
    assert_ok!(create_test_asset(0, &ALICE));
    assert_ok!(Staking::register_staking_asset(RuntimeOrigin::root(), 0));
    setup_native_staking_lp_nomination(BOB, ALICE, 20);
    let pool = Staking::native_staking_liquidity_pool().expect("native staking pool");
    assert_ok!(Staking::lock_native_lp_for_governance(
      RuntimeOrigin::signed(BOB),
      pool.lp_asset_id,
      10,
    ));
    (
      NativeGovernanceLpLocks::<crate::Runtime>::get(&BOB)
        .expect("governance lock")
        .encode(),
      TotalNativeLpLocked::<crate::Runtime>::get().encode(),
      AccountNativeLpLocked::<crate::Runtime>::get(&BOB).encode(),
    )
  });
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let lock_key = NativeGovernanceLpLocks::<crate::Runtime>::hashed_key_for(&BOB);
  let total_key = TotalNativeLpLocked::<crate::Runtime>::hashed_key();
  let account_key = AccountNativeLpLocked::<crate::Runtime>::hashed_key_for(&BOB);
  assert_eq!(
    (lock_key.len(), total_key.len(), account_key.len()),
    (80, 32, 80)
  );
  let info = <crate::AllPalletsWithSystem as StorageInfoTrait>::storage_info();
  let max_size = |name: &[u8]| {
    info
      .iter()
      .find(|info| info.pallet_name == b"Staking" && info.storage_name == name)
      .and_then(|info| info.max_size)
  };
  assert_eq!(max_size(b"NativeGovernanceLpLocks"), Some(68));
  assert_eq!(max_size(b"TotalNativeLpLocked"), Some(16));
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    assert_ok!(Staking::request_unlock_native_lp_for_governance(
      RuntimeOrigin::signed(BOB),
      10,
    ));
  });
  ext.execute_with(|| {
    assert!(NativeGovernanceLpLocks::<crate::Runtime>::get(&BOB).is_none());
    assert_eq!(TotalNativeLpLocked::<crate::Runtime>::get(), 20);
    assert_eq!(AccountNativeLpLocked::<crate::Runtime>::get(&BOB), 20);
    assert_eq!(
      PendingNativeGovernanceLpUnlocks::<crate::Runtime>::get(&BOB)
        .expect("pending governance unlock")
        .amount,
      10
    );
  });
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  let read =
    |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None).unwrap();
  assert_eq!(read(&lock_key), Some(old_lock));
  assert_eq!(read(&total_key), Some(old_total));
  assert_eq!(read(&account_key), Some(old_account));
}

#[test]
#[cfg(not(feature = "runtime-benchmarks"))]
fn native_governance_lp_initial_lock_authenticates_prior_lock_absence() {
  use codec::Encode;
  use pallet_staking::{AccountNativeLpLocked, NativeGovernanceLpLocks, TotalNativeLpLocked};
  use polkadot_sdk::{
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let mut ext = new_test_ext();
  let (lp_asset_id, old_total, old_account) = ext.execute_with(|| {
    assert_ok!(create_test_asset(0, &ALICE));
    assert_ok!(Staking::register_staking_asset(RuntimeOrigin::root(), 0));
    setup_native_staking_lp_nomination(BOB, ALICE, 20);
    let pool = Staking::native_staking_liquidity_pool().expect("native staking pool");
    (
      pool.lp_asset_id,
      TotalNativeLpLocked::<crate::Runtime>::get().encode(),
      AccountNativeLpLocked::<crate::Runtime>::get(&BOB).encode(),
    )
  });
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let lock_key = NativeGovernanceLpLocks::<crate::Runtime>::hashed_key_for(&BOB);
  let total_key = TotalNativeLpLocked::<crate::Runtime>::hashed_key();
  let account_key = AccountNativeLpLocked::<crate::Runtime>::hashed_key_for(&BOB);
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    assert_ok!(Staking::lock_native_lp_for_governance(
      RuntimeOrigin::signed(BOB),
      lp_asset_id,
      10,
    ));
  });
  ext.execute_with(|| {
    assert_eq!(
      NativeGovernanceLpLocks::<crate::Runtime>::get(&BOB)
        .unwrap()
        .amount,
      10
    );
    assert_eq!(TotalNativeLpLocked::<crate::Runtime>::get(), 30);
    assert_eq!(AccountNativeLpLocked::<crate::Runtime>::get(&BOB), 30);
  });
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  let read = |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
  assert_eq!(read(&lock_key).unwrap(), None);
  assert_eq!(read(&total_key).unwrap(), Some(old_total));
  assert_eq!(read(&account_key).unwrap(), Some(old_account));
}

#[test]
#[cfg(not(feature = "runtime-benchmarks"))]
fn native_governance_lp_lock_topup_proves_original_lock_and_total_domains() {
  use codec::Encode;
  use pallet_staking::{NativeGovernanceLpLocks, TotalNativeLpLocked};
  use polkadot_sdk::{
    frame_support::traits::StorageInfoTrait,
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let mut ext = new_test_ext();
  let (lp_asset_id, old_lock, old_total) = ext.execute_with(|| {
    assert_ok!(create_test_asset(0, &ALICE));
    assert_ok!(Staking::register_staking_asset(RuntimeOrigin::root(), 0));
    setup_native_staking_lp_nomination(BOB, ALICE, 20);
    let pool = Staking::native_staking_liquidity_pool().expect("native staking pool");
    assert_ok!(Staking::lock_native_lp_for_governance(
      RuntimeOrigin::signed(BOB),
      pool.lp_asset_id,
      10,
    ));
    let lock = NativeGovernanceLpLocks::<crate::Runtime>::get(&BOB)
      .expect("governance lock")
      .encode();
    let total = TotalNativeLpLocked::<crate::Runtime>::get().encode();
    (pool.lp_asset_id, lock, total)
  });
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let lock_key = NativeGovernanceLpLocks::<crate::Runtime>::hashed_key_for(&BOB);
  let total_key = TotalNativeLpLocked::<crate::Runtime>::hashed_key();
  assert_eq!((lock_key.len(), total_key.len()), (80, 32));
  let info = <crate::AllPalletsWithSystem as StorageInfoTrait>::storage_info();
  let max_size = |name: &[u8]| {
    info
      .iter()
      .find(|info| info.pallet_name == b"Staking" && info.storage_name == name)
      .and_then(|info| info.max_size)
  };
  assert_eq!(max_size(b"NativeGovernanceLpLocks"), Some(68));
  assert_eq!(max_size(b"TotalNativeLpLocked"), Some(16));
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    assert_ok!(Staking::lock_native_lp_for_governance(
      RuntimeOrigin::signed(BOB),
      lp_asset_id,
      5,
    ));
  });
  ext.execute_with(|| {
    assert_eq!(
      NativeGovernanceLpLocks::<crate::Runtime>::get(&BOB)
        .expect("governance lock")
        .amount,
      15
    );
    assert_eq!(TotalNativeLpLocked::<crate::Runtime>::get(), 35);
  });
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  let read =
    |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None).unwrap();
  assert_eq!(read(&lock_key), Some(old_lock));
  assert_eq!(read(&total_key), Some(old_total));
}

#[test]
#[cfg(not(feature = "runtime-benchmarks"))]
fn native_collator_lp_withdraw_proves_original_pending_unlock_domain() {
  use codec::Encode;
  use pallet_staking::{NativeLpLocks, PendingNativeLpUnlocks};
  use polkadot_sdk::{
    frame_support::traits::StorageInfoTrait,
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let mut ext = new_test_ext();
  let (lp_asset_id, unlock_block, old_pending) = ext.execute_with(|| {
    assert_ok!(create_test_asset(0, &ALICE));
    assert_ok!(Staking::register_staking_asset(RuntimeOrigin::root(), 0));
    setup_native_staking_lp_nomination(BOB, ALICE, 20);
    assert_ok!(Staking::request_unlock_native_lp(
      RuntimeOrigin::signed(BOB),
      ALICE,
      5,
    ));
    let pending =
      PendingNativeLpUnlocks::<crate::Runtime>::get(&BOB, &ALICE).expect("pending unlock");
    System::set_block_number(pending.unlock_block);
    (
      NativeLpLocks::<crate::Runtime>::get(&BOB, &ALICE)
        .expect("remaining lock")
        .lp_asset_id,
      pending.unlock_block,
      pending.encode(),
    )
  });
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let pending_key = PendingNativeLpUnlocks::<crate::Runtime>::hashed_key_for(&BOB, &ALICE);
  assert_eq!(pending_key.len(), 128);
  assert!(unlock_block >= crate::configs::staking_config::NativeLpUnlockDelay::get());
  let info = <crate::AllPalletsWithSystem as StorageInfoTrait>::storage_info();
  let pending_info = info
    .iter()
    .find(|info| info.pallet_name == b"Staking" && info.storage_name == b"PendingNativeLpUnlocks")
    .expect("Staking.PendingNativeLpUnlocks storage info is declared");
  assert_eq!(pending_info.max_size, Some(120));
  let bob_lp_before = ext.execute_with(|| <Assets as Inspect<_>>::balance(lp_asset_id, &BOB));
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    assert_ok!(Staking::withdraw_unlocked_native_lp(
      RuntimeOrigin::signed(BOB),
      ALICE,
    ));
  });
  ext.execute_with(|| {
    assert!(PendingNativeLpUnlocks::<crate::Runtime>::get(&BOB, &ALICE).is_none());
    assert_eq!(
      <Assets as Inspect<_>>::balance(lp_asset_id, &BOB),
      bob_lp_before + 5
    );
  });
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  assert_eq!(
    read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &pending_key, None, None).unwrap(),
    Some(old_pending)
  );
}

#[test]
#[cfg(not(feature = "runtime-benchmarks"))]
fn native_security_reward_expire_proves_original_pot_and_liability_domains() {
  use codec::Encode;
  use pallet_staking::{
    NativeSecurityRewardClaims, NativeSecurityRewardLiability, NativeSecurityRewardPot,
    NativeSecurityRewardPotStatus, NativeSecurityRewardPots,
  };
  use polkadot_sdk::{
    frame_support::traits::Currency,
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let reward = 1_000u128;
  let horizon = crate::configs::staking_config::SecurityRewardClaimHorizon::get();
  let mut ext = new_test_ext();
  let (old_pot, old_liability, old_reward_account) = ext.execute_with(|| {
    polkadot_sdk::pallet_session::CurrentIndex::<crate::Runtime>::put(horizon.saturating_add(1));
    NativeSecurityRewardPots::<crate::Runtime>::insert(
      0,
      NativeSecurityRewardPot {
        total_reward_weight: 1,
        credited: reward,
        claimed: 0,
        status: NativeSecurityRewardPotStatus::Finalized,
      },
    );
    NativeSecurityRewardLiability::<crate::Runtime>::put(reward);
    NativeSecurityRewardClaims::<crate::Runtime>::insert(0, &BOB, ());
    let reward_account = Staking::native_security_reward_account();
    let _ = crate::Balances::deposit_creating(&reward_account, reward + crate::EXISTENTIAL_DEPOSIT);
    (
      NativeSecurityRewardPots::<crate::Runtime>::get(0)
        .expect("finalized pot")
        .encode(),
      NativeSecurityRewardLiability::<crate::Runtime>::get().encode(),
      crate::System::account(&reward_account).encode(),
    )
  });
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let pot_key = NativeSecurityRewardPots::<crate::Runtime>::hashed_key_for(0);
  let liability_key = NativeSecurityRewardLiability::<crate::Runtime>::hashed_key();
  let claim_key = NativeSecurityRewardClaims::<crate::Runtime>::hashed_key_for(0, &BOB);
  let reward_account = Staking::native_security_reward_account();
  let reward_account_key =
    polkadot_sdk::frame_system::Account::<crate::Runtime>::hashed_key_for(&reward_account);
  assert_eq!(
    (pot_key.len(), liability_key.len(), claim_key.len()),
    (52, 32, 100)
  );
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    assert_ok!(Staking::expire_native_security_reward(
      RuntimeOrigin::signed(BOB),
      0,
    ));
  });
  ext.execute_with(|| {
    assert!(NativeSecurityRewardPots::<crate::Runtime>::get(0).is_none());
    assert_eq!(NativeSecurityRewardLiability::<crate::Runtime>::get(), 0);
    assert!(NativeSecurityRewardClaims::<crate::Runtime>::get(0, &BOB).is_none());
    let reward_account = Staking::native_security_reward_account();
    assert_eq!(
      crate::Balances::free_balance(&reward_account),
      crate::EXISTENTIAL_DEPOSIT
    );
    assert_ne!(
      crate::System::account(&reward_account).encode(),
      old_reward_account
    );
  });
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  let read =
    |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None).unwrap();
  assert_eq!(read(&pot_key), Some(old_pot));
  assert_eq!(read(&liability_key), Some(old_liability));
  assert_eq!(read(&claim_key), Some(Vec::new()));
  assert_eq!(read(&reward_account_key), Some(old_reward_account));
}

#[test]
#[cfg(not(feature = "runtime-benchmarks"))]
fn native_security_reward_batch_claim_proves_original_two_pots_and_liability() {
  use codec::Encode;
  use pallet_staking::{
    NativeSecurityAccountSnapshot, NativeSecurityEpochSnapshot, NativeSecurityRewardClaims,
    NativeSecurityRewardLiability, NativeSecurityRewardPot, NativeSecurityRewardPotStatus,
    NativeSecurityRewardPots,
  };
  use polkadot_sdk::{
    frame_support::{BoundedVec, traits::Currency},
    sp_core::{Blake2Hasher, H256},
    sp_runtime::FixedU128,
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let reward = 1_000u128;
  let mut ext = new_test_ext();
  let (old_pot0, old_pot1, old_liability, old_bob_account, old_reward_account) =
    ext.execute_with(|| {
      polkadot_sdk::pallet_session::CurrentIndex::<crate::Runtime>::put(1);
      let participant = NativeSecurityAccountSnapshot {
        account: BOB,
        conservative_native_value: 1,
        governance_coefficient: FixedU128::from_u32(1),
        reward_weight: 1,
      };
      for epoch in 0..2u32 {
        let snapshot = NativeSecurityEpochSnapshot {
          epoch,
          participants: BoundedVec::try_from(alloc::vec![participant.clone()])
            .expect("single participant fits"),
          eligible_operators: Default::default(),
          total_reward_weight: 1,
        };
        pallet_staking::NativeSecurityEpochSnapshots::<crate::Runtime>::insert(epoch, snapshot);
        NativeSecurityRewardPots::<crate::Runtime>::insert(
          epoch,
          NativeSecurityRewardPot {
            total_reward_weight: 1,
            credited: reward,
            claimed: 0,
            status: NativeSecurityRewardPotStatus::Finalized,
          },
        );
      }
      NativeSecurityRewardLiability::<crate::Runtime>::put(2 * reward);
      let reward_account = Staking::native_security_reward_account();
      let _ =
        crate::Balances::deposit_creating(&reward_account, 2 * reward + crate::EXISTENTIAL_DEPOSIT);
      (
        NativeSecurityRewardPots::<crate::Runtime>::get(0)
          .expect("pot0")
          .encode(),
        NativeSecurityRewardPots::<crate::Runtime>::get(1)
          .expect("pot1")
          .encode(),
        NativeSecurityRewardLiability::<crate::Runtime>::get().encode(),
        crate::System::account(&BOB).encode(),
        crate::System::account(&reward_account).encode(),
      )
    });
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let pot0_key = NativeSecurityRewardPots::<crate::Runtime>::hashed_key_for(0);
  let pot1_key = NativeSecurityRewardPots::<crate::Runtime>::hashed_key_for(1);
  let liability_key = NativeSecurityRewardLiability::<crate::Runtime>::hashed_key();
  let claim0_key = NativeSecurityRewardClaims::<crate::Runtime>::hashed_key_for(0, &BOB);
  let claim1_key = NativeSecurityRewardClaims::<crate::Runtime>::hashed_key_for(1, &BOB);
  let bob_account_key = polkadot_sdk::frame_system::Account::<crate::Runtime>::hashed_key_for(&BOB);
  let reward_account = Staking::native_security_reward_account();
  let reward_account_key =
    polkadot_sdk::frame_system::Account::<crate::Runtime>::hashed_key_for(&reward_account);
  let bob_before = ext.execute_with(|| crate::Balances::free_balance(&BOB));
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    let epochs = BoundedVec::try_from(vec![0u32, 1u32]).expect("batch fits");
    assert_ok!(Staking::claim_native_security_reward_batch(
      RuntimeOrigin::signed(BOB),
      epochs,
    ));
  });
  ext.execute_with(|| {
    for epoch in 0..2u32 {
      assert_eq!(
        NativeSecurityRewardPots::<crate::Runtime>::get(epoch)
          .expect("pot")
          .claimed,
        reward
      );
      assert!(NativeSecurityRewardClaims::<crate::Runtime>::get(epoch, &BOB).is_some());
    }
    assert_eq!(NativeSecurityRewardLiability::<crate::Runtime>::get(), 0);
    assert_eq!(crate::Balances::free_balance(&BOB), bob_before + 2 * reward);
    assert_ne!(crate::System::account(&BOB).encode(), old_bob_account);
    assert_ne!(
      crate::System::account(&reward_account).encode(),
      old_reward_account
    );
  });
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  let read = |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
  assert_eq!(read(&pot0_key).unwrap(), Some(old_pot0));
  assert_eq!(read(&pot1_key).unwrap(), Some(old_pot1));
  assert_eq!(read(&liability_key).unwrap(), Some(old_liability));
  assert_eq!(read(&claim0_key).unwrap(), None);
  assert_eq!(read(&claim1_key).unwrap(), None);
  assert_eq!(read(&bob_account_key).unwrap(), Some(old_bob_account));
  assert_eq!(read(&reward_account_key).unwrap(), Some(old_reward_account));
}

#[test]
#[cfg(not(feature = "runtime-benchmarks"))]
fn staking_first_native_security_boundary_diagnostic_blindly_inserts() {
  use crate::Runtime;
  use pallet_staking::{LastNativeSecurityBoundaryDiagnostic, NativeSecurityBoundaryOutcome};
  use polkadot_sdk::{
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let mut ext = seeded_test_ext();
  ext.execute_with(|| {
    assert!(LastNativeSecurityBoundaryDiagnostic::<Runtime>::get().is_none());
  });
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let key = LastNativeSecurityBoundaryDiagnostic::<Runtime>::hashed_key();
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    Staking::note_native_security_boundary(7, NativeSecurityBoundaryOutcome::SnapshotOpened);
  });
  ext.execute_with(|| {
    let diagnostic =
      LastNativeSecurityBoundaryDiagnostic::<Runtime>::get().expect("first boundary diagnostic");
    assert_eq!(diagnostic.planned_epoch, 7);
    assert_eq!(
      diagnostic.outcome,
      NativeSecurityBoundaryOutcome::SnapshotOpened
    );
  });
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  assert!(
    read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &key, None, None).is_err(),
    "first note_native_security_boundary blind-put lacked prior absence proof"
  );
}

#[test]
#[cfg(not(feature = "runtime-benchmarks"))]
fn staking_native_security_boundary_diagnostic_blindly_overwrites() {
  use crate::Runtime;
  use codec::Encode;
  use pallet_staking::{LastNativeSecurityBoundaryDiagnostic, NativeSecurityBoundaryOutcome};
  use polkadot_sdk::{
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let mut ext = seeded_test_ext();
  ext.execute_with(|| {
    Staking::note_native_security_boundary(7, NativeSecurityBoundaryOutcome::SnapshotOpened);
  });
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let key = LastNativeSecurityBoundaryDiagnostic::<Runtime>::hashed_key();
  let old_diagnostic = ext.execute_with(|| {
    LastNativeSecurityBoundaryDiagnostic::<Runtime>::get()
      .expect("first diagnostic")
      .encode()
  });
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    Staking::note_native_security_boundary(8, NativeSecurityBoundaryOutcome::SnapshotOpenFailed);
  });
  ext.execute_with(|| {
    let diagnostic =
      LastNativeSecurityBoundaryDiagnostic::<Runtime>::get().expect("replacement diagnostic");
    assert_eq!(diagnostic.planned_epoch, 8);
    assert_eq!(
      diagnostic.outcome,
      NativeSecurityBoundaryOutcome::SnapshotOpenFailed
    );
    assert_ne!(diagnostic.encode(), old_diagnostic);
  });
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  assert!(
    read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &key, None, None).is_err(),
    "note_native_security_boundary blind-puts without reading the prior diagnostic"
  );
}

#[test]
#[cfg(not(feature = "runtime-benchmarks"))]
fn native_security_reward_claim_proves_original_pot_and_liability_domains() {
  use codec::Encode;
  use pallet_staking::{
    NativeSecurityAccountSnapshot, NativeSecurityEpochSnapshot, NativeSecurityRewardClaims,
    NativeSecurityRewardLiability, NativeSecurityRewardPot, NativeSecurityRewardPotStatus,
    NativeSecurityRewardPots,
  };
  use polkadot_sdk::{
    frame_support::traits::{Currency, StorageInfoTrait},
    sp_core::{Blake2Hasher, H256},
    sp_runtime::FixedU128,
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let reward = 1_000u128;
  let mut ext = new_test_ext();
  let (old_pot, old_liability, old_bob_account, old_reward_account) = ext.execute_with(|| {
    let participant = NativeSecurityAccountSnapshot {
      account: BOB,
      conservative_native_value: 1,
      governance_coefficient: FixedU128::from_u32(1),
      reward_weight: 1,
    };
    let snapshot = NativeSecurityEpochSnapshot {
      epoch: 0,
      participants: polkadot_sdk::frame_support::BoundedVec::try_from(alloc::vec![participant])
        .expect("single participant fits"),
      eligible_operators: Default::default(),
      total_reward_weight: 1,
    };
    pallet_staking::NativeSecurityEpochSnapshots::<crate::Runtime>::insert(0, snapshot);
    NativeSecurityRewardPots::<crate::Runtime>::insert(
      0,
      NativeSecurityRewardPot {
        total_reward_weight: 1,
        credited: reward,
        claimed: 0,
        status: NativeSecurityRewardPotStatus::Finalized,
      },
    );
    NativeSecurityRewardLiability::<crate::Runtime>::put(reward);
    let reward_account = Staking::native_security_reward_account();
    let _ = crate::Balances::deposit_creating(&reward_account, reward + crate::EXISTENTIAL_DEPOSIT);
    (
      NativeSecurityRewardPots::<crate::Runtime>::get(0)
        .expect("finalized pot")
        .encode(),
      NativeSecurityRewardLiability::<crate::Runtime>::get().encode(),
      crate::System::account(&BOB).encode(),
      crate::System::account(&reward_account).encode(),
    )
  });
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let pot_key = NativeSecurityRewardPots::<crate::Runtime>::hashed_key_for(0);
  let liability_key = NativeSecurityRewardLiability::<crate::Runtime>::hashed_key();
  let claim_key = NativeSecurityRewardClaims::<crate::Runtime>::hashed_key_for(0, &BOB);
  let bob_account_key = polkadot_sdk::frame_system::Account::<crate::Runtime>::hashed_key_for(&BOB);
  let reward_account = Staking::native_security_reward_account();
  let reward_account_key =
    polkadot_sdk::frame_system::Account::<crate::Runtime>::hashed_key_for(&reward_account);
  assert_eq!((pot_key.len(), liability_key.len()), (52, 32));
  let info = <crate::AllPalletsWithSystem as StorageInfoTrait>::storage_info();
  let max_size = |name: &[u8]| {
    info
      .iter()
      .find(|info| info.pallet_name == b"Staking" && info.storage_name == name)
      .and_then(|info| info.max_size)
  };
  assert_eq!(max_size(b"NativeSecurityRewardPots"), Some(69));
  assert_eq!(max_size(b"NativeSecurityRewardLiability"), Some(16));
  let bob_before = ext.execute_with(|| crate::Balances::free_balance(&BOB));
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    assert_ok!(Staking::claim_native_security_reward(
      RuntimeOrigin::signed(BOB),
      0,
    ));
  });
  ext.execute_with(|| {
    let pot = NativeSecurityRewardPots::<crate::Runtime>::get(0).expect("pot");
    assert_eq!(pot.claimed, reward);
    assert_eq!(NativeSecurityRewardLiability::<crate::Runtime>::get(), 0);
    assert!(Staking::native_security_reward_claimed(0, BOB).is_some());
    assert_eq!(crate::Balances::free_balance(&BOB), bob_before + reward);
    assert_ne!(crate::System::account(&BOB).encode(), old_bob_account);
    assert_ne!(
      crate::System::account(&reward_account).encode(),
      old_reward_account
    );
  });
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  let read =
    |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None).unwrap();
  assert_eq!(read(&pot_key), Some(old_pot));
  assert_eq!(read(&liability_key), Some(old_liability));
  assert_eq!(read(&claim_key), None);
  assert_eq!(read(&bob_account_key), Some(old_bob_account));
  assert_eq!(read(&reward_account_key), Some(old_reward_account));
}

#[test]
#[cfg(not(feature = "runtime-benchmarks"))]
fn native_collator_lp_second_unlock_request_proves_original_pending_domain() {
  use codec::Encode;
  use pallet_staking::{
    AccountNativeLpLocked, NativeLpLocks, OperatorNativeLpLocked, PendingNativeLpUnlocks,
    TotalNativeLpLocked,
  };
  use polkadot_sdk::{
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let mut ext = new_test_ext();
  let (old_lock, old_pending, old_total, old_operator, old_account) = ext.execute_with(|| {
    assert_ok!(create_test_asset(0, &ALICE));
    assert_ok!(Staking::register_staking_asset(RuntimeOrigin::root(), 0));
    setup_native_staking_lp_nomination(BOB, ALICE, 20);
    assert_ok!(Staking::request_unlock_native_lp(
      RuntimeOrigin::signed(BOB),
      ALICE,
      5,
    ));
    (
      NativeLpLocks::<crate::Runtime>::get(&BOB, &ALICE)
        .expect("remaining collator lock")
        .encode(),
      PendingNativeLpUnlocks::<crate::Runtime>::get(&BOB, &ALICE)
        .expect("pending unlock")
        .encode(),
      TotalNativeLpLocked::<crate::Runtime>::get().encode(),
      OperatorNativeLpLocked::<crate::Runtime>::get(&ALICE).encode(),
      AccountNativeLpLocked::<crate::Runtime>::get(&BOB).encode(),
    )
  });
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let lock_key = NativeLpLocks::<crate::Runtime>::hashed_key_for(&BOB, &ALICE);
  let pending_key = PendingNativeLpUnlocks::<crate::Runtime>::hashed_key_for(&BOB, &ALICE);
  let total_key = TotalNativeLpLocked::<crate::Runtime>::hashed_key();
  let operator_key = OperatorNativeLpLocked::<crate::Runtime>::hashed_key_for(&ALICE);
  let account_key = AccountNativeLpLocked::<crate::Runtime>::hashed_key_for(&BOB);
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    assert_ok!(Staking::request_unlock_native_lp(
      RuntimeOrigin::signed(BOB),
      ALICE,
      2,
    ));
  });
  ext.execute_with(|| {
    assert_eq!(
      NativeLpLocks::<crate::Runtime>::get(&BOB, &ALICE)
        .expect("remaining lock")
        .amount,
      13
    );
    assert_eq!(
      PendingNativeLpUnlocks::<crate::Runtime>::get(&BOB, &ALICE)
        .expect("pending unlock")
        .amount,
      7
    );
    assert_eq!(TotalNativeLpLocked::<crate::Runtime>::get(), 13);
    assert_eq!(OperatorNativeLpLocked::<crate::Runtime>::get(&ALICE), 13);
    assert_eq!(AccountNativeLpLocked::<crate::Runtime>::get(&BOB), 13);
  });
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  let read =
    |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None).unwrap();
  assert_eq!(read(&lock_key), Some(old_lock));
  assert_eq!(read(&pending_key), Some(old_pending));
  assert_eq!(read(&total_key), Some(old_total));
  assert_eq!(read(&operator_key), Some(old_operator));
  assert_eq!(read(&account_key), Some(old_account));
}

#[test]
#[cfg(not(feature = "runtime-benchmarks"))]
fn native_collator_lp_full_unlock_proves_original_lock_and_nomination_indexes() {
  use codec::Encode;
  use pallet_staking::{
    AccountNativeLpLocked, NativeLpLocks, NativeNominationOperators, NativeSecurityParticipants,
    OperatorNativeLpLocked, PendingNativeLpUnlocks, TotalNativeLpLocked,
  };
  use polkadot_sdk::{
    frame_support::traits::StorageInfoTrait,
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let mut ext = new_test_ext();
  let (old_lock, old_operators, old_participants, old_operator, old_account, old_total) = ext
    .execute_with(|| {
      assert_ok!(create_test_asset(0, &ALICE));
      assert_ok!(Staking::register_staking_asset(RuntimeOrigin::root(), 0));
      setup_native_staking_lp_nomination(BOB, ALICE, 20);
      (
        NativeLpLocks::<crate::Runtime>::get(&BOB, &ALICE)
          .expect("prior collator lock")
          .encode(),
        NativeNominationOperators::<crate::Runtime>::get(&BOB).encode(),
        NativeSecurityParticipants::<crate::Runtime>::get().encode(),
        OperatorNativeLpLocked::<crate::Runtime>::get(&ALICE).encode(),
        AccountNativeLpLocked::<crate::Runtime>::get(&BOB).encode(),
        TotalNativeLpLocked::<crate::Runtime>::get().encode(),
      )
    });
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let lock_key = NativeLpLocks::<crate::Runtime>::hashed_key_for(&BOB, &ALICE);
  let operators_key = NativeNominationOperators::<crate::Runtime>::hashed_key_for(&BOB);
  let participants_key = NativeSecurityParticipants::<crate::Runtime>::hashed_key();
  let operator_key = OperatorNativeLpLocked::<crate::Runtime>::hashed_key_for(&ALICE);
  let account_key = AccountNativeLpLocked::<crate::Runtime>::hashed_key_for(&BOB);
  let total_key = TotalNativeLpLocked::<crate::Runtime>::hashed_key();
  assert_eq!(
    (
      lock_key.len(),
      operators_key.len(),
      participants_key.len(),
      operator_key.len(),
      account_key.len(),
      total_key.len()
    ),
    (128, 80, 32, 80, 80, 32)
  );
  let info = <crate::AllPalletsWithSystem as StorageInfoTrait>::storage_info();
  let max_size = |name: &[u8]| {
    info
      .iter()
      .find(|info| info.pallet_name == b"Staking" && info.storage_name == name)
      .and_then(|info| info.max_size)
  };
  assert_eq!(max_size(b"NativeNominationOperators"), Some(561));
  assert_eq!(max_size(b"NativeSecurityParticipants"), Some(3202));
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    assert_ok!(Staking::request_unlock_native_lp(
      RuntimeOrigin::signed(BOB),
      ALICE,
      20,
    ));
  });
  ext.execute_with(|| {
    assert!(NativeLpLocks::<crate::Runtime>::get(&BOB, &ALICE).is_none());
    assert!(NativeNominationOperators::<crate::Runtime>::get(&BOB).is_empty());
    assert!(!NativeNominationOperators::<crate::Runtime>::contains_key(
      &BOB
    ));
    assert!(NativeSecurityParticipants::<crate::Runtime>::get().is_empty());
    assert!(!OperatorNativeLpLocked::<crate::Runtime>::contains_key(
      &ALICE
    ));
    assert!(!AccountNativeLpLocked::<crate::Runtime>::contains_key(&BOB));
    assert_eq!(TotalNativeLpLocked::<crate::Runtime>::get(), 0);
    assert_eq!(
      PendingNativeLpUnlocks::<crate::Runtime>::get(&BOB, &ALICE)
        .expect("pending unlock")
        .amount,
      20
    );
  });
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  let read =
    |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None).unwrap();
  assert_eq!(read(&lock_key), Some(old_lock));
  assert_eq!(read(&operators_key), Some(old_operators));
  assert_eq!(read(&participants_key), Some(old_participants));
  assert_eq!(read(&operator_key), Some(old_operator));
  assert_eq!(read(&account_key), Some(old_account));
  assert_eq!(read(&total_key), Some(old_total));
}

#[test]
#[cfg(not(feature = "runtime-benchmarks"))]
fn native_collator_lp_unlock_request_proves_original_lock_and_total_domains() {
  use codec::Encode;
  use pallet_staking::{
    AccountNativeLpLocked, NativeLpLocks, OperatorNativeLpLocked, PendingNativeLpUnlocks,
    TotalNativeLpLocked,
  };
  use polkadot_sdk::{
    frame_support::traits::StorageInfoTrait,
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let mut ext = new_test_ext();
  let (old_lock, old_total, old_operator, old_account) = ext.execute_with(|| {
    assert_ok!(create_test_asset(0, &ALICE));
    assert_ok!(Staking::register_staking_asset(RuntimeOrigin::root(), 0));
    setup_native_staking_lp_nomination(BOB, ALICE, 20);
    (
      NativeLpLocks::<crate::Runtime>::get(&BOB, &ALICE)
        .expect("prior collator lock")
        .encode(),
      TotalNativeLpLocked::<crate::Runtime>::get().encode(),
      OperatorNativeLpLocked::<crate::Runtime>::get(&ALICE).encode(),
      AccountNativeLpLocked::<crate::Runtime>::get(&BOB).encode(),
    )
  });
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let lock_key = NativeLpLocks::<crate::Runtime>::hashed_key_for(&BOB, &ALICE);
  let total_key = TotalNativeLpLocked::<crate::Runtime>::hashed_key();
  let pending_key = PendingNativeLpUnlocks::<crate::Runtime>::hashed_key_for(&BOB, &ALICE);
  let operator_key = OperatorNativeLpLocked::<crate::Runtime>::hashed_key_for(&ALICE);
  let account_key = AccountNativeLpLocked::<crate::Runtime>::hashed_key_for(&BOB);
  assert_eq!(
    (
      lock_key.len(),
      total_key.len(),
      pending_key.len(),
      operator_key.len(),
      account_key.len()
    ),
    (128, 32, 128, 80, 80)
  );
  let info = <crate::AllPalletsWithSystem as StorageInfoTrait>::storage_info();
  let max_size = |name: &[u8]| {
    info
      .iter()
      .find(|info| info.pallet_name == b"Staking" && info.storage_name == name)
      .and_then(|info| info.max_size)
  };
  assert_eq!(max_size(b"NativeLpLocks"), Some(116));
  assert_eq!(max_size(b"TotalNativeLpLocked"), Some(16));
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    assert_ok!(Staking::request_unlock_native_lp(
      RuntimeOrigin::signed(BOB),
      ALICE,
      5,
    ));
  });
  ext.execute_with(|| {
    assert_eq!(
      NativeLpLocks::<crate::Runtime>::get(&BOB, &ALICE)
        .expect("remaining collator lock")
        .amount,
      15
    );
    assert_eq!(TotalNativeLpLocked::<crate::Runtime>::get(), 15);
    assert_eq!(OperatorNativeLpLocked::<crate::Runtime>::get(&ALICE), 15);
    assert_eq!(AccountNativeLpLocked::<crate::Runtime>::get(&BOB), 15);
    assert_eq!(
      PendingNativeLpUnlocks::<crate::Runtime>::get(&BOB, &ALICE)
        .expect("pending unlock")
        .amount,
      5
    );
  });
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  let read =
    |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None).unwrap();
  assert_eq!(read(&lock_key), Some(old_lock));
  assert_eq!(read(&total_key), Some(old_total));
  assert_eq!(read(&operator_key), Some(old_operator));
  assert_eq!(read(&account_key), Some(old_account));
}

#[cfg(feature = "runtime-benchmarks")]
#[test]
fn native_collator_lp_redelegation_to_existing_operator_adds_to_lock() {
  use codec::Encode;
  use pallet_staking::{
    AccountNativeLpLocked, NativeLpLocks, NativeNominationOperators, NativeSecurityModeProvider,
    OperatorNativeLpLocked, TotalNativeLpLocked,
  };
  use polkadot_sdk::{
    frame_support::BoundedVec,
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let mut ext = new_test_ext();
  let (old_source, old_target, old_source_operator, old_target_operator) =
    ext.execute_with(|| {
      assert_ok!(create_test_asset(0, &ALICE));
      assert_ok!(Staking::register_staking_asset(RuntimeOrigin::root(), 0));
      setup_native_staking_lp_nomination(BOB, ALICE, 20);
      crate::configs::staking_config::RuntimeNativeSecurityModeProvider::benchmark_prepare_lp_backed_selection();
      polkadot_sdk::pallet_collator_selection::Invulnerables::<crate::Runtime>::put(
        BoundedVec::try_from(alloc::vec![ALICE, CHARLIE]).expect("invulnerables fit"),
      );
      let pool = Staking::native_staking_liquidity_pool().expect("native staking pool");
      NativeLpLocks::<crate::Runtime>::insert(
        &BOB,
        &CHARLIE,
        pallet_staking::NativeLpLock {
          lp_asset_id: pool.lp_asset_id,
          amount: 7,
        },
      );
      NativeNominationOperators::<crate::Runtime>::mutate(&BOB, |operators| {
        operators.try_push(CHARLIE).expect("operator fits");
      });
      OperatorNativeLpLocked::<crate::Runtime>::mutate(&CHARLIE, |total| *total += 7);
      AccountNativeLpLocked::<crate::Runtime>::mutate(&BOB, |total| *total += 7);
      TotalNativeLpLocked::<crate::Runtime>::mutate(|total| *total += 7);
      (
        NativeLpLocks::<crate::Runtime>::get(&BOB, &ALICE)
          .expect("source lock")
          .encode(),
        NativeLpLocks::<crate::Runtime>::get(&BOB, &CHARLIE)
          .expect("target lock")
          .encode(),
        OperatorNativeLpLocked::<crate::Runtime>::get(&ALICE).encode(),
        OperatorNativeLpLocked::<crate::Runtime>::get(&CHARLIE).encode(),
      )
    });
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let source_key = NativeLpLocks::<crate::Runtime>::hashed_key_for(&BOB, &ALICE);
  let target_key = NativeLpLocks::<crate::Runtime>::hashed_key_for(&BOB, &CHARLIE);
  let source_operator_key = OperatorNativeLpLocked::<crate::Runtime>::hashed_key_for(&ALICE);
  let target_operator_key = OperatorNativeLpLocked::<crate::Runtime>::hashed_key_for(&CHARLIE);
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    assert_ok!(Staking::redelegate_native_lp(
      RuntimeOrigin::signed(BOB),
      ALICE,
      CHARLIE,
      5,
    ));
  });
  ext.execute_with(|| {
    assert_eq!(
      NativeLpLocks::<crate::Runtime>::get(&BOB, &ALICE)
        .expect("source lock")
        .amount,
      15
    );
    assert_eq!(
      NativeLpLocks::<crate::Runtime>::get(&BOB, &CHARLIE)
        .expect("target lock")
        .amount,
      12
    );
    assert_eq!(
      NativeNominationOperators::<crate::Runtime>::get(&BOB).as_slice(),
      &[ALICE, CHARLIE]
    );
    assert_eq!(OperatorNativeLpLocked::<crate::Runtime>::get(&ALICE), 15);
    assert_eq!(OperatorNativeLpLocked::<crate::Runtime>::get(&CHARLIE), 12);
    assert_eq!(TotalNativeLpLocked::<crate::Runtime>::get(), 27);
    assert_eq!(AccountNativeLpLocked::<crate::Runtime>::get(&BOB), 27);
  });
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  let read = |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
  assert_eq!(read(&source_key).unwrap(), Some(old_source));
  assert_eq!(read(&target_key).unwrap(), Some(old_target));
  assert_eq!(
    read(&source_operator_key).unwrap(),
    Some(old_source_operator)
  );
  assert_eq!(
    read(&target_operator_key).unwrap(),
    Some(old_target_operator)
  );
}

#[cfg(feature = "runtime-benchmarks")]
#[test]
fn native_collator_lp_full_redelegation_replaces_operator_index() {
  use codec::Encode;
  use pallet_staking::{
    NativeLpLocks, NativeNominationOperators, NativeSecurityModeProvider, OperatorNativeLpLocked,
  };
  use polkadot_sdk::{
    frame_support::BoundedVec,
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let mut ext = new_test_ext();
  let (old_lock, old_operators, old_from_operator) = ext.execute_with(|| {
    assert_ok!(create_test_asset(0, &ALICE));
    assert_ok!(Staking::register_staking_asset(RuntimeOrigin::root(), 0));
    setup_native_staking_lp_nomination(BOB, ALICE, 20);
    crate::configs::staking_config::RuntimeNativeSecurityModeProvider::benchmark_prepare_lp_backed_selection();
    polkadot_sdk::pallet_collator_selection::Invulnerables::<crate::Runtime>::put(
      BoundedVec::try_from(alloc::vec![ALICE, CHARLIE]).expect("invulnerables fit"),
    );
    (
      NativeLpLocks::<crate::Runtime>::get(&BOB, &ALICE)
        .expect("collator lock")
        .encode(),
      NativeNominationOperators::<crate::Runtime>::get(&BOB).encode(),
      OperatorNativeLpLocked::<crate::Runtime>::get(&ALICE).encode(),
    )
  });
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let lock_key = NativeLpLocks::<crate::Runtime>::hashed_key_for(&BOB, &ALICE);
  let operators_key = NativeNominationOperators::<crate::Runtime>::hashed_key_for(&BOB);
  let from_operator_key = OperatorNativeLpLocked::<crate::Runtime>::hashed_key_for(&ALICE);
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    assert_ok!(Staking::redelegate_native_lp(
      RuntimeOrigin::signed(BOB),
      ALICE,
      CHARLIE,
      20,
    ));
  });
  ext.execute_with(|| {
    assert!(NativeLpLocks::<crate::Runtime>::get(&BOB, &ALICE).is_none());
    assert_eq!(
      NativeLpLocks::<crate::Runtime>::get(&BOB, &CHARLIE)
        .expect("target lock")
        .amount,
      20
    );
    assert_eq!(
      NativeNominationOperators::<crate::Runtime>::get(&BOB).as_slice(),
      &[CHARLIE]
    );
    assert_eq!(OperatorNativeLpLocked::<crate::Runtime>::get(&ALICE), 0);
    assert_eq!(OperatorNativeLpLocked::<crate::Runtime>::get(&CHARLIE), 20);
  });
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  let read = |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
  assert_eq!(read(&lock_key).unwrap(), Some(old_lock));
  assert_eq!(read(&operators_key).unwrap(), Some(old_operators));
  assert_eq!(read(&from_operator_key).unwrap(), Some(old_from_operator));
}

#[cfg(feature = "runtime-benchmarks")]
#[test]
fn native_collator_lp_redelegation_proves_original_lock_and_operator_domains() {
  use codec::Encode;
  use pallet_staking::{
    NativeLpLocks, NativeNominationOperators, NativeSecurityModeProvider, OperatorNativeLpLocked,
  };
  use polkadot_sdk::{
    frame_support::BoundedVec,
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let mut ext = new_test_ext();
  let (lp_asset_id, old_lock, old_operators, old_from_operator) = ext.execute_with(|| {
    assert_ok!(create_test_asset(0, &ALICE));
    assert_ok!(Staking::register_staking_asset(RuntimeOrigin::root(), 0));
    setup_native_staking_lp_nomination(BOB, ALICE, 20);
    crate::configs::staking_config::RuntimeNativeSecurityModeProvider::benchmark_prepare_lp_backed_selection();
    polkadot_sdk::pallet_collator_selection::Invulnerables::<crate::Runtime>::put(
      BoundedVec::try_from(alloc::vec![ALICE, CHARLIE]).expect("invulnerables fit"),
    );
    let pool = Staking::native_staking_liquidity_pool().expect("native staking pool");
    (
      pool.lp_asset_id,
      NativeLpLocks::<crate::Runtime>::get(&BOB, &ALICE)
        .expect("collator lock")
        .encode(),
      NativeNominationOperators::<crate::Runtime>::get(&BOB).encode(),
      OperatorNativeLpLocked::<crate::Runtime>::get(&ALICE).encode(),
    )
  });
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let lock_key = NativeLpLocks::<crate::Runtime>::hashed_key_for(&BOB, &ALICE);
  let operators_key = NativeNominationOperators::<crate::Runtime>::hashed_key_for(&BOB);
  let from_operator_key = OperatorNativeLpLocked::<crate::Runtime>::hashed_key_for(&ALICE);
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    assert_ok!(Staking::redelegate_native_lp(
      RuntimeOrigin::signed(BOB),
      ALICE,
      CHARLIE,
      5,
    ));
  });
  ext.execute_with(|| {
    assert_eq!(
      NativeLpLocks::<crate::Runtime>::get(&BOB, &ALICE)
        .expect("source lock")
        .amount,
      15
    );
    assert_eq!(
      NativeLpLocks::<crate::Runtime>::get(&BOB, &CHARLIE)
        .expect("target lock")
        .amount,
      5
    );
    assert_eq!(
      NativeNominationOperators::<crate::Runtime>::get(&BOB).as_slice(),
      &[ALICE, CHARLIE]
    );
    assert_eq!(OperatorNativeLpLocked::<crate::Runtime>::get(&ALICE), 15);
    assert_eq!(OperatorNativeLpLocked::<crate::Runtime>::get(&CHARLIE), 5);
    let _ = lp_asset_id;
  });
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  let read = |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
  assert_eq!(read(&lock_key).unwrap(), Some(old_lock));
  assert_eq!(read(&operators_key).unwrap(), Some(old_operators));
  assert_eq!(read(&from_operator_key).unwrap(), Some(old_from_operator));
}

#[cfg(feature = "runtime-benchmarks")]
#[test]
fn native_collator_lp_initial_lock_authenticates_prior_absence() {
  use pallet_staking::{
    AccountNativeLpLocked, NativeLpLocks, NativeNominationOperators, NativeSecurityModeProvider,
    NativeSecurityParticipants, OperatorNativeLpLocked, TotalNativeLpLocked,
  };
  use polkadot_sdk::{
    frame_support::BoundedVec,
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let mut ext = new_test_ext();
  let lp_asset_id = ext.execute_with(|| {
    assert_ok!(create_test_asset(0, &ALICE));
    assert_ok!(Staking::register_staking_asset(RuntimeOrigin::root(), 0));
    setup_native_staking_lp_nomination(BOB, ALICE, 20);
    crate::configs::staking_config::RuntimeNativeSecurityModeProvider::benchmark_prepare_lp_backed_selection();
    polkadot_sdk::pallet_collator_selection::Invulnerables::<crate::Runtime>::put(
      BoundedVec::try_from(alloc::vec![ALICE]).expect("invulnerable fits"),
    );
    let pool = Staking::native_staking_liquidity_pool().expect("native staking pool");
    NativeLpLocks::<crate::Runtime>::remove(&BOB, &ALICE);
    NativeNominationOperators::<crate::Runtime>::remove(&BOB);
    NativeSecurityParticipants::<crate::Runtime>::kill();
    OperatorNativeLpLocked::<crate::Runtime>::remove(&ALICE);
    AccountNativeLpLocked::<crate::Runtime>::remove(&BOB);
    TotalNativeLpLocked::<crate::Runtime>::kill();
    pool.lp_asset_id
  });
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let lock_key = NativeLpLocks::<crate::Runtime>::hashed_key_for(&BOB, &ALICE);
  let operators_key = NativeNominationOperators::<crate::Runtime>::hashed_key_for(&BOB);
  let participants_key = NativeSecurityParticipants::<crate::Runtime>::hashed_key();
  let operator_key = OperatorNativeLpLocked::<crate::Runtime>::hashed_key_for(&ALICE);
  let account_key = AccountNativeLpLocked::<crate::Runtime>::hashed_key_for(&BOB);
  let total_key = TotalNativeLpLocked::<crate::Runtime>::hashed_key();
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    assert_ok!(Staking::lock_native_lp_for_collator(
      RuntimeOrigin::signed(BOB),
      lp_asset_id,
      10,
      ALICE,
    ));
  });
  ext.execute_with(|| {
    assert_eq!(
      NativeLpLocks::<crate::Runtime>::get(&BOB, &ALICE)
        .expect("collator lock")
        .amount,
      10
    );
    assert_eq!(
      NativeNominationOperators::<crate::Runtime>::get(&BOB).as_slice(),
      &[ALICE]
    );
    assert!(NativeSecurityParticipants::<crate::Runtime>::get().contains(&BOB));
    assert_eq!(OperatorNativeLpLocked::<crate::Runtime>::get(&ALICE), 10);
    assert_eq!(AccountNativeLpLocked::<crate::Runtime>::get(&BOB), 10);
    assert_eq!(TotalNativeLpLocked::<crate::Runtime>::get(), 10);
  });
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  let read = |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
  for key in [
    lock_key.to_vec(),
    operators_key.to_vec(),
    participants_key.to_vec(),
    operator_key.to_vec(),
    account_key.to_vec(),
    total_key.to_vec(),
  ] {
    assert_eq!(read(&key).unwrap(), None);
  }
}

#[cfg(feature = "runtime-benchmarks")]
#[test]
fn native_collator_lp_lock_topup_proves_original_lock_and_total_domains() {
  use codec::Encode;
  use pallet_staking::{
    AccountNativeLpLocked, NativeLpLocks, NativeSecurityModeProvider, OperatorNativeLpLocked,
    TotalNativeLpLocked,
  };
  use polkadot_sdk::{
    frame_support::{BoundedVec, traits::StorageInfoTrait},
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let mut ext = new_test_ext();
  let (lp_asset_id, old_lock, old_total, old_operator, old_account) = ext.execute_with(|| {
    assert_ok!(create_test_asset(0, &ALICE));
    assert_ok!(Staking::register_staking_asset(RuntimeOrigin::root(), 0));
    setup_native_staking_lp_nomination(BOB, ALICE, 20);
    crate::configs::staking_config::RuntimeNativeSecurityModeProvider::benchmark_prepare_lp_backed_selection();
    polkadot_sdk::pallet_collator_selection::Invulnerables::<crate::Runtime>::put(
      BoundedVec::try_from(alloc::vec![ALICE]).expect("single invulnerable fits"),
    );
    let pool = Staking::native_staking_liquidity_pool().expect("native staking pool");
    let lock = NativeLpLocks::<crate::Runtime>::get(&BOB, &ALICE)
      .expect("prior collator lock")
      .encode();
    let total = TotalNativeLpLocked::<crate::Runtime>::get().encode();
    let operator = OperatorNativeLpLocked::<crate::Runtime>::get(&ALICE).encode();
    let account = AccountNativeLpLocked::<crate::Runtime>::get(&BOB).encode();
    (pool.lp_asset_id, lock, total, operator, account)
  });
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let lock_key = NativeLpLocks::<crate::Runtime>::hashed_key_for(&BOB, &ALICE);
  let total_key = TotalNativeLpLocked::<crate::Runtime>::hashed_key();
  let operator_key = OperatorNativeLpLocked::<crate::Runtime>::hashed_key_for(&ALICE);
  let account_key = AccountNativeLpLocked::<crate::Runtime>::hashed_key_for(&BOB);
  assert_eq!(
    (
      lock_key.len(),
      total_key.len(),
      operator_key.len(),
      account_key.len()
    ),
    (128, 32, 80, 80)
  );
  let info = <crate::AllPalletsWithSystem as StorageInfoTrait>::storage_info();
  let max_size = |name: &[u8]| {
    info
      .iter()
      .find(|info| info.pallet_name == b"Staking" && info.storage_name == name)
      .and_then(|info| info.max_size)
  };
  assert_eq!(max_size(b"NativeLpLocks"), Some(116));
  assert_eq!(max_size(b"TotalNativeLpLocked"), Some(16));
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    assert_ok!(Staking::lock_native_lp_for_collator(
      RuntimeOrigin::signed(BOB),
      lp_asset_id,
      5,
      ALICE,
    ));
  });
  ext.execute_with(|| {
    assert_eq!(
      NativeLpLocks::<crate::Runtime>::get(&BOB, &ALICE)
        .expect("collator lock")
        .amount,
      25
    );
    assert_eq!(TotalNativeLpLocked::<crate::Runtime>::get(), 25);
    assert_eq!(OperatorNativeLpLocked::<crate::Runtime>::get(&ALICE), 25);
    assert_eq!(AccountNativeLpLocked::<crate::Runtime>::get(&BOB), 25);
  });
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  let read =
    |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None).unwrap();
  assert_eq!(read(&lock_key), Some(old_lock));
  assert_eq!(read(&total_key), Some(old_total));
  assert_eq!(read(&operator_key), Some(old_operator));
  assert_eq!(read(&account_key), Some(old_account));
}

#[cfg(feature = "runtime-benchmarks")]
#[test]
fn native_security_first_epoch_open_authenticates_prior_snapshot_and_pot_absence() {
  use pallet_staking::{
    NativeSecurityEpochSnapshots, NativeSecurityModeProvider, NativeSecurityRewardPotStatus,
    NativeSecurityRewardPots,
  };
  use polkadot_sdk::{
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let mut ext = new_test_ext();
  ext.execute_with(|| {
    crate::configs::staking_config::RuntimeNativeSecurityModeProvider::benchmark_prepare_lp_backed_selection();
    assert!(!NativeSecurityEpochSnapshots::<crate::Runtime>::contains_key(0));
    assert!(!NativeSecurityRewardPots::<crate::Runtime>::contains_key(0));
  });
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let snapshot_key = NativeSecurityEpochSnapshots::<crate::Runtime>::hashed_key_for(0);
  let pot_key = NativeSecurityRewardPots::<crate::Runtime>::hashed_key_for(0);
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    assert_ok!(Staking::open_native_security_epoch(0, &[]));
  });
  ext.execute_with(|| {
    assert!(NativeSecurityEpochSnapshots::<crate::Runtime>::contains_key(0));
    assert_eq!(
      NativeSecurityRewardPots::<crate::Runtime>::get(0)
        .expect("planned pot")
        .status,
      NativeSecurityRewardPotStatus::Planned
    );
  });
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  let read = |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
  assert_eq!(read(&snapshot_key).unwrap(), None);
  assert_eq!(read(&pot_key).unwrap(), None);
}

#[cfg(feature = "runtime-benchmarks")]
#[test]
fn native_security_epoch_activation_proves_original_pot_and_absent_active_snapshot() {
  use codec::Encode;
  use pallet_staking::{
    ActiveNativeSecurityEpochSnapshot, NativeSecurityModeProvider, NativeSecurityRewardPotStatus,
    NativeSecurityRewardPots,
  };
  use polkadot_sdk::{
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let mut ext = new_test_ext();
  let old_pot = ext.execute_with(|| {
    crate::configs::staking_config::RuntimeNativeSecurityModeProvider::benchmark_prepare_lp_backed_selection();
    assert_ok!(Staking::open_native_security_epoch(0, &[]));
    assert!(ActiveNativeSecurityEpochSnapshot::<crate::Runtime>::get().is_none());
    NativeSecurityRewardPots::<crate::Runtime>::get(0)
      .expect("planned pot")
      .encode()
  });
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let pot_key = NativeSecurityRewardPots::<crate::Runtime>::hashed_key_for(0);
  let active_key = ActiveNativeSecurityEpochSnapshot::<crate::Runtime>::hashed_key();
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    assert_ok!(Staking::activate_native_security_epoch(0));
  });
  ext.execute_with(|| {
    assert_eq!(
      NativeSecurityRewardPots::<crate::Runtime>::get(0)
        .expect("open pot")
        .status,
      NativeSecurityRewardPotStatus::Open
    );
    assert_eq!(
      ActiveNativeSecurityEpochSnapshot::<crate::Runtime>::get()
        .expect("active snapshot")
        .epoch,
      0
    );
    assert_ne!(
      NativeSecurityRewardPots::<crate::Runtime>::get(0)
        .expect("open pot")
        .encode(),
      old_pot
    );
  });
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  let read = |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
  assert_eq!(read(&pot_key).unwrap(), Some(old_pot));
  assert_eq!(read(&active_key).unwrap(), None);
}

#[cfg(feature = "runtime-benchmarks")]
#[test]
fn native_security_cancel_planned_epoch_removes_pot_and_snapshot_with_snapshot_gap() {
  use codec::Encode;
  use pallet_staking::{
    NativeSecurityEpochSnapshots, NativeSecurityModeProvider, NativeSecurityRewardPots,
  };
  use polkadot_sdk::{
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let mut ext = new_test_ext();
  let old_pot = ext.execute_with(|| {
    crate::configs::staking_config::RuntimeNativeSecurityModeProvider::benchmark_prepare_lp_backed_selection();
    assert_ok!(Staking::open_native_security_epoch(0, &[]));
    assert!(NativeSecurityEpochSnapshots::<crate::Runtime>::contains_key(0));
    NativeSecurityRewardPots::<crate::Runtime>::get(0)
      .expect("planned pot")
      .encode()
  });
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let pot_key = NativeSecurityRewardPots::<crate::Runtime>::hashed_key_for(0);
  let snapshot_key = NativeSecurityEpochSnapshots::<crate::Runtime>::hashed_key_for(0);
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    assert_ok!(Staking::cancel_native_security_epoch_plan(0));
  });
  ext.execute_with(|| {
    assert!(!NativeSecurityRewardPots::<crate::Runtime>::contains_key(0));
    assert!(!NativeSecurityEpochSnapshots::<crate::Runtime>::contains_key(0));
  });
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  let read = |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
  assert_eq!(read(&pot_key).unwrap(), Some(old_pot));
  assert!(
    read(&snapshot_key).is_err(),
    "snapshot remove lacked prior-value proof coverage"
  );
}

#[cfg(feature = "runtime-benchmarks")]
#[test]
fn native_security_trusted_contract_obligations_finalize_pot_and_recover_active_snapshot() {
  use codec::Encode;
  use pallet_staking::{
    ActiveNativeSecurityEpochSnapshot, NativeSecurityModeProvider, NativeSecurityRewardPotStatus,
    NativeSecurityRewardPots,
  };
  use polkadot_sdk::{
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let mut ext = new_test_ext();
  let (old_pot, old_active) = ext.execute_with(|| {
    crate::configs::staking_config::RuntimeNativeSecurityModeProvider::benchmark_prepare_lp_backed_selection();
    assert_ok!(Staking::open_native_security_epoch(0, &[]));
    assert_ok!(Staking::activate_native_security_epoch(0));
    let active = ActiveNativeSecurityEpochSnapshot::<crate::Runtime>::get()
      .expect("active snapshot");
    polkadot_sdk::sp_io::storage::clear(
      crate::configs::staking_config::BENCHMARK_NATIVE_SECURITY_MODE_KEY,
    );
    (
      NativeSecurityRewardPots::<crate::Runtime>::get(0)
        .expect("active pot")
        .encode(),
      active.encode(),
    )
  });
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let pot_key = NativeSecurityRewardPots::<crate::Runtime>::hashed_key_for(0);
  let active_key = ActiveNativeSecurityEpochSnapshot::<crate::Runtime>::hashed_key();
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    assert_ok!(Staking::contract_native_security_obligations_for_trusted_mode());
  });
  ext.execute_with(|| {
    assert_eq!(
      NativeSecurityRewardPots::<crate::Runtime>::get(0)
        .expect("finalized pot")
        .status,
      NativeSecurityRewardPotStatus::Finalized
    );
    assert!(ActiveNativeSecurityEpochSnapshot::<crate::Runtime>::get().is_none());
  });
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  let read = |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
  assert_eq!(read(&pot_key).unwrap(), Some(old_pot));
  assert_eq!(read(&active_key).unwrap(), Some(old_active));
}

#[cfg(feature = "runtime-benchmarks")]
#[test]
fn native_security_first_reward_funding_recovers_planned_pot_and_liability_absence() {
  use codec::Encode;
  use pallet_staking::{
    NativeSecurityModeProvider, NativeSecurityRewardLiability, NativeSecurityRewardPots,
  };
  use polkadot_sdk::{
    frame_support::traits::Currency,
    pallet_collator_selection::CandidateInfo,
    pallet_session::SessionManager,
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let mut ext = new_test_ext();
  let (old_pot, old_source_account, old_reward_account, source, reward_account) =
    ext.execute_with(|| {
    assert_ok!(create_test_asset(0, &ALICE));
    assert_ok!(Staking::register_staking_asset(RuntimeOrigin::root(), 0));
    setup_native_staking_lp_nomination(BOB, ALICE, 20);
    crate::configs::staking_config::RuntimeNativeSecurityModeProvider::benchmark_prepare_lp_backed_selection();
    assert_ok!(Governance::record_winning_vote(
      RuntimeOrigin::root(),
      0,
      900,
      BOB,
    ));
    polkadot_sdk::pallet_collator_selection::CandidateList::<crate::Runtime>::put(
      polkadot_sdk::frame_support::BoundedVec::try_from(alloc::vec![CandidateInfo {
        who: ALICE,
        deposit: 1,
      }])
      .expect("candidate fits"),
    );
    polkadot_sdk::pallet_collator_selection::DesiredCandidates::<crate::Runtime>::put(1);
    assert!(<crate::configs::DelegationWeightedCollatorSessionManager as SessionManager<
      crate::AccountId,
    >>::new_session(0)
    .is_some());
    <crate::configs::DelegationWeightedCollatorSessionManager as SessionManager<
      crate::AccountId,
    >>::start_session(0);
    let source = crate::configs::staking_config::SecurityRewardFundingSource::get();
    let _ = crate::Balances::deposit_creating(&source, 2_000);
    let reward_account = Staking::native_security_reward_account();
    let old_reward_account = if crate::System::account_exists(&reward_account) {
      Some(crate::System::account(&reward_account).encode())
    } else {
      None
    };
    assert!(NativeSecurityRewardPots::<crate::Runtime>::contains_key(0));
    assert!(!NativeSecurityRewardLiability::<crate::Runtime>::exists());
    (
      NativeSecurityRewardPots::<crate::Runtime>::get(0)
        .expect("planned pot exists")
        .encode(),
      crate::System::account(&source).encode(),
      old_reward_account,
      source,
      reward_account,
    )
  });
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let pot_key = NativeSecurityRewardPots::<crate::Runtime>::hashed_key_for(0);
  let liability_key = NativeSecurityRewardLiability::<crate::Runtime>::hashed_key();
  let source_key = polkadot_sdk::frame_system::Account::<crate::Runtime>::hashed_key_for(&source);
  let reward_account_key =
    polkadot_sdk::frame_system::Account::<crate::Runtime>::hashed_key_for(&reward_account);
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    assert_ok!(Staking::fund_native_security_reward(
      RuntimeOrigin::root(),
      1_000,
    ));
  });
  ext.execute_with(|| {
    assert_eq!(
      NativeSecurityRewardPots::<crate::Runtime>::get(0)
        .expect("funded pot")
        .credited,
      1_000
    );
    assert_eq!(
      NativeSecurityRewardLiability::<crate::Runtime>::get(),
      1_000
    );
  });
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  let read = |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
  assert_eq!(read(&pot_key).unwrap(), Some(old_pot));
  assert_eq!(read(&liability_key).unwrap(), None);
  assert_eq!(read(&source_key).unwrap(), Some(old_source_account));
  assert_eq!(read(&reward_account_key).unwrap(), old_reward_account);
}

#[cfg(feature = "runtime-benchmarks")]
#[test]
fn native_security_reward_funding_proves_original_pot_and_liability_domains() {
  use codec::Encode;
  use pallet_staking::{
    NativeSecurityModeProvider, NativeSecurityRewardLiability, NativeSecurityRewardPots,
  };
  use polkadot_sdk::{
    frame_support::traits::{Currency, StorageInfoTrait},
    pallet_collator_selection::CandidateInfo,
    pallet_session::SessionManager,
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let mut ext = new_test_ext();
  let (key_pot, old_pot, key_liability, old_liability, old_source_account, old_reward_account) =
    ext.execute_with(|| {
    assert_ok!(create_test_asset(0, &ALICE));
    assert_ok!(Staking::register_staking_asset(RuntimeOrigin::root(), 0));
    setup_native_staking_lp_nomination(BOB, ALICE, 20);
    crate::configs::staking_config::RuntimeNativeSecurityModeProvider::benchmark_prepare_lp_backed_selection();
    assert_ok!(Governance::record_winning_vote(
      RuntimeOrigin::root(),
      0,
      900,
      BOB,
    ));
    polkadot_sdk::pallet_collator_selection::CandidateList::<crate::Runtime>::put(
      polkadot_sdk::frame_support::BoundedVec::try_from(alloc::vec![CandidateInfo {
        who: ALICE,
        deposit: 1,
      }])
      .expect("candidate fits"),
    );
    polkadot_sdk::pallet_collator_selection::DesiredCandidates::<crate::Runtime>::put(1);
    assert!(<crate::configs::DelegationWeightedCollatorSessionManager as SessionManager<
      crate::AccountId,
    >>::new_session(0)
    .is_some());
    <crate::configs::DelegationWeightedCollatorSessionManager as SessionManager<
      crate::AccountId,
    >>::start_session(0);
    let source = crate::configs::staking_config::SecurityRewardFundingSource::get();
    let _ = crate::Balances::deposit_creating(&source, 2_000);
    assert_ok!(Staking::fund_native_security_reward(
      RuntimeOrigin::root(),
      1_000,
    ));
    let pot = NativeSecurityRewardPots::<crate::Runtime>::get(0)
      .expect("open pot")
      .encode();
    let liability = NativeSecurityRewardLiability::<crate::Runtime>::get().encode();
    let reward_account = Staking::native_security_reward_account();
    (
      NativeSecurityRewardPots::<crate::Runtime>::hashed_key_for(0),
      pot,
      NativeSecurityRewardLiability::<crate::Runtime>::hashed_key(),
      liability,
      crate::System::account(&source).encode(),
      crate::System::account(&reward_account).encode(),
    )
  });
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  assert_eq!((key_pot.len(), key_liability.len()), (52, 32));
  let info = <crate::AllPalletsWithSystem as StorageInfoTrait>::storage_info();
  let max_size = |name: &[u8]| {
    info
      .iter()
      .find(|info| info.pallet_name == b"Staking" && info.storage_name == name)
      .and_then(|info| info.max_size)
  };
  assert_eq!(max_size(b"NativeSecurityRewardPots"), Some(69));
  assert_eq!(max_size(b"NativeSecurityRewardLiability"), Some(16));
  let source_key = polkadot_sdk::frame_system::Account::<crate::Runtime>::hashed_key_for(
    &crate::configs::staking_config::SecurityRewardFundingSource::get(),
  );
  let reward_account = Staking::native_security_reward_account();
  let reward_account_key =
    polkadot_sdk::frame_system::Account::<crate::Runtime>::hashed_key_for(&reward_account);
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    assert_ok!(Staking::fund_native_security_reward(
      RuntimeOrigin::root(),
      500,
    ));
  });
  ext.execute_with(|| {
    assert_eq!(
      NativeSecurityRewardPots::<crate::Runtime>::get(0)
        .expect("open pot")
        .credited,
      1_500
    );
    assert_eq!(
      NativeSecurityRewardLiability::<crate::Runtime>::get(),
      1_500
    );
    assert_ne!(
      crate::System::account(&crate::configs::staking_config::SecurityRewardFundingSource::get())
        .encode(),
      old_source_account
    );
    assert_ne!(
      crate::System::account(&reward_account).encode(),
      old_reward_account
    );
  });
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  let read =
    |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None).unwrap();
  assert_eq!(read(&key_pot), Some(old_pot));
  assert_eq!(read(&key_liability), Some(old_liability));
  assert_eq!(read(&source_key), Some(old_source_account));
  assert_eq!(read(&reward_account_key), Some(old_reward_account));
}

#[test]
fn native_staking_custody_accounts_preserve_tagged_hash_identities() {
  let pallet_id = PalletId(*primitives::ecosystem::pallet_ids::STAKING_PALLET_ID);
  let lock_account = crate::AccountId::new(polkadot_sdk::sp_io::hashing::blake2_256(
    &(pallet_id, b"native-lp-lock").encode(),
  ));
  let reward_account = crate::AccountId::new(polkadot_sdk::sp_io::hashing::blake2_256(
    &(pallet_id, b"native-security-reward").encode(),
  ));

  assert_eq!(Staking::native_lp_lock_account(), lock_account);
  assert_eq!(Staking::native_security_reward_account(), reward_account);
  assert_ne!(lock_account, reward_account);
}

#[cfg(feature = "runtime-benchmarks")]
#[test]
fn lp_backed_security_path_composes_sessions_funding_claim_and_atomic_expiry() {
  use crate::configs::staking_config::RuntimeNativeSecurityModeProvider;
  use pallet_staking::{NativeSecurityMode, NativeSecurityModeProvider};
  use polkadot_sdk::frame_support::traits::Currency;
  use polkadot_sdk::pallet_collator_selection::CandidateInfo;
  use polkadot_sdk::pallet_session::SessionManager;

  new_test_ext().execute_with(|| {
    assert_ok!(create_test_asset(0, &ALICE));
    assert_ok!(Staking::register_staking_asset(RuntimeOrigin::root(), 0));
    setup_native_staking_lp_nomination(BOB, ALICE, 20);
    assert_eq!(
      Staking::native_security_mode(),
      NativeSecurityMode::TrustedSet
    );
    RuntimeNativeSecurityModeProvider::benchmark_prepare_lp_backed_selection();
    assert_eq!(
      Staking::native_security_mode(),
      NativeSecurityMode::LpBackedSelection
    );
    assert_ok!(Governance::record_winning_vote(
      RuntimeOrigin::root(),
      0,
      900,
      BOB,
    ));
    polkadot_sdk::pallet_collator_selection::CandidateList::<crate::Runtime>::put(
      polkadot_sdk::frame_support::BoundedVec::try_from(alloc::vec![CandidateInfo {
        who: ALICE,
        deposit: 1,
      }])
      .expect("candidate fits"),
    );
    polkadot_sdk::pallet_collator_selection::DesiredCandidates::<crate::Runtime>::put(1);
    assert_eq!(
      Staking::native_security_readiness(),
      pallet_staking::NativeSecurityReadiness::Ready
    );
    let selected = <crate::configs::DelegationWeightedCollatorSessionManager as SessionManager<
      crate::AccountId,
    >>::new_session(0)
    .expect("ready LP-backed session plans");
    assert_eq!(selected, alloc::vec![ALICE]);
    let planned = Staking::native_security_epoch_snapshot(0).expect("planned snapshot");
    assert_eq!(planned.eligible_operators[0].operator, ALICE);
    assert_eq!(planned.participants[0].account, BOB);
    <crate::configs::DelegationWeightedCollatorSessionManager as SessionManager<
      crate::AccountId,
    >>::start_session(0);
    assert_eq!(
      Staking::native_security_reward_pot(0)
        .expect("open reward pot")
        .status,
      pallet_staking::NativeSecurityRewardPotStatus::Open
    );

    let source = crate::configs::staking_config::SecurityRewardFundingSource::get();
    let reward: crate::Balance = 1_000;
    let _ = crate::Balances::deposit_creating(&source, reward.saturating_mul(2));
    assert_ok!(Staking::fund_native_security_reward(
      RuntimeOrigin::root(),
      reward,
    ));
    assert_eq!(Staking::native_security_reward_liability(), reward);

    assert!(
      <crate::configs::DelegationWeightedCollatorSessionManager as SessionManager<
        crate::AccountId,
      >>::new_session(1)
      .is_some()
    );
    polkadot_sdk::pallet_session::CurrentIndex::<crate::Runtime>::put(1);
    <crate::configs::DelegationWeightedCollatorSessionManager as SessionManager<
      crate::AccountId,
    >>::start_session(1);
    assert_eq!(
      Staking::native_security_reward_pot(0)
        .expect("finalized reward pot")
        .status,
      pallet_staking::NativeSecurityRewardPotStatus::Finalized
    );
    let bob_before = crate::Balances::free_balance(&BOB);
    assert_ok!(Staking::claim_native_security_reward(
      RuntimeOrigin::signed(BOB),
      0,
    ));
    assert!(crate::Balances::free_balance(&BOB) > bob_before);
    assert!(Staking::native_security_reward_claimed(0, BOB).is_some());

    assert_ok!(Staking::fund_native_security_reward(
      RuntimeOrigin::root(),
      reward,
    ));
    assert!(
      <crate::configs::DelegationWeightedCollatorSessionManager as SessionManager<
        crate::AccountId,
      >>::new_session(2)
      .is_some()
    );
    polkadot_sdk::pallet_session::CurrentIndex::<crate::Runtime>::put(2);
    <crate::configs::DelegationWeightedCollatorSessionManager as SessionManager<
      crate::AccountId,
    >>::start_session(2);
    let expiry_epoch = 1u32
      .saturating_add(crate::configs::staking_config::SecurityRewardClaimHorizon::get())
      .saturating_add(1);
    polkadot_sdk::pallet_session::CurrentIndex::<crate::Runtime>::put(expiry_epoch);
    <crate::configs::DelegationWeightedCollatorSessionManager as SessionManager<
      crate::AccountId,
    >>::start_session(expiry_epoch);
    assert!(Staking::native_security_epoch_snapshot(0).is_none());
    assert!(Staking::native_security_epoch_snapshot(1).is_some());
    let next_expiry_epoch = expiry_epoch.saturating_add(1);
    polkadot_sdk::pallet_session::CurrentIndex::<crate::Runtime>::put(next_expiry_epoch);
    <crate::configs::DelegationWeightedCollatorSessionManager as SessionManager<
      crate::AccountId,
    >>::start_session(next_expiry_epoch);
    assert!(Staking::native_security_epoch_snapshot(1).is_none());
    assert!(Staking::native_security_reward_pot(1).is_none());
  });
}

#[cfg(feature = "runtime-benchmarks")]
#[test]
fn native_security_compound_proves_original_pot_liability_and_claim_absence() {
  use crate::configs::staking_config::RuntimeNativeSecurityModeProvider;
  use crate::pallet_assets::Asset;
  use codec::Encode;
  use pallet_staking::{
    NativeSecurityAccountSnapshot, NativeSecurityEpochSnapshot, NativeSecurityEpochSnapshots,
    NativeSecurityModeProvider, NativeSecurityRewardClaims, NativeSecurityRewardLiability,
    NativeSecurityRewardPot, NativeSecurityRewardPotStatus, NativeSecurityRewardPots,
  };
  use polkadot_sdk::{
    frame_support::{BoundedVec, traits::Currency},
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let epoch = 0u32;
  let reward = 1_000u128;
  let mut ext = new_test_ext();
  let (old_pot, old_liability, old_reward_account) = ext.execute_with(|| {
    assert_ok!(create_test_asset(0, &ALICE));
    assert_ok!(Staking::register_staking_asset(RuntimeOrigin::root(), 0));
    setup_native_staking_lp_nomination(BOB, ALICE, 10);
    polkadot_sdk::pallet_collator_selection::Invulnerables::<crate::Runtime>::put(
      BoundedVec::try_from(alloc::vec![ALICE]).expect("single invulnerable fits"),
    );
    polkadot_sdk::pallet_session::CurrentIndex::<crate::Runtime>::put(1);
    let participant = NativeSecurityAccountSnapshot {
      account: BOB,
      conservative_native_value: 1,
      governance_coefficient: FixedU128::from_u32(1),
      reward_weight: 1,
    };
    let snapshot = NativeSecurityEpochSnapshot {
      epoch,
      participants: BoundedVec::try_from(alloc::vec![participant])
        .expect("single participant fits"),
      eligible_operators: Default::default(),
      total_reward_weight: 1,
    };
    NativeSecurityEpochSnapshots::<crate::Runtime>::insert(epoch, snapshot);
    NativeSecurityRewardPots::<crate::Runtime>::insert(
      epoch,
      NativeSecurityRewardPot {
        total_reward_weight: 1,
        credited: reward,
        claimed: 0,
        status: NativeSecurityRewardPotStatus::Finalized,
      },
    );
    NativeSecurityRewardLiability::<crate::Runtime>::put(reward);
    let reward_account = Staking::native_security_reward_account();
    let _ = crate::Balances::deposit_creating(&reward_account, reward + crate::EXISTENTIAL_DEPOSIT);
    RuntimeNativeSecurityModeProvider::benchmark_prepare_lp_backed_selection();
    (
      NativeSecurityRewardPots::<crate::Runtime>::get(epoch)
        .expect("pot exists")
        .encode(),
      NativeSecurityRewardLiability::<crate::Runtime>::get().encode(),
      crate::System::account(&reward_account).encode(),
    )
  });
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let pot_key = NativeSecurityRewardPots::<crate::Runtime>::hashed_key_for(epoch);
  let liability_key = NativeSecurityRewardLiability::<crate::Runtime>::hashed_key();
  let claim_key = NativeSecurityRewardClaims::<crate::Runtime>::hashed_key_for(epoch, &BOB);
  let reward_account = Staking::native_security_reward_account();
  let reward_account_key =
    polkadot_sdk::frame_system::Account::<crate::Runtime>::hashed_key_for(&reward_account);
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    assert_ok!(Staking::claim_and_compound_native_security_reward(
      RuntimeOrigin::signed(BOB),
      epoch,
      ALICE,
      1
    ));
  });
  ext.execute_with(|| {
    assert_eq!(
      NativeSecurityRewardPots::<crate::Runtime>::get(epoch)
        .expect("finalized pot remains retained")
        .claimed,
      reward
    );
    assert_eq!(NativeSecurityRewardLiability::<crate::Runtime>::get(), 0);
    assert!(NativeSecurityRewardClaims::<crate::Runtime>::contains_key(
      epoch, &BOB
    ));
    assert!(Asset::<crate::Runtime>::get(0).is_some());
    assert_ne!(
      crate::System::account(&reward_account).encode(),
      old_reward_account
    );
  });
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  let read = |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
  assert_eq!(read(&pot_key).unwrap(), Some(old_pot));
  assert_eq!(read(&liability_key).unwrap(), Some(old_liability));
  assert_eq!(read(&claim_key).unwrap(), None);
  assert_eq!(read(&reward_account_key).unwrap(), Some(old_reward_account));
}

#[cfg(feature = "runtime-benchmarks")]
#[test]
fn compound_path_proves_exact_reward_reserve_issuance_custody_and_backing_deltas() {
  use crate::configs::staking_config::RuntimeNativeSecurityModeProvider;
  use pallet_staking::{NativeSecurityMode, NativeSecurityModeProvider};
  use polkadot_sdk::frame_support::traits::{Currency, fungibles::Inspect};

  new_test_ext().execute_with(|| {
    assert_ok!(create_test_asset(0, &ALICE));
    assert_ok!(Staking::register_staking_asset(RuntimeOrigin::root(), 0));
    setup_native_staking_lp_nomination(BOB, ALICE, 10);
    polkadot_sdk::pallet_collator_selection::Invulnerables::<crate::Runtime>::put(
      polkadot_sdk::frame_support::BoundedVec::try_from(alloc::vec![ALICE])
        .expect("single invulnerable fits"),
    );
    let reward = 1_000;
    let epoch = 0;
    polkadot_sdk::pallet_session::CurrentIndex::<crate::Runtime>::put(1);
    let participant = pallet_staking::NativeSecurityAccountSnapshot {
      account: BOB,
      conservative_native_value: 1,
      governance_coefficient: FixedU128::from_u32(1),
      reward_weight: 1,
    };
    let snapshot = pallet_staking::NativeSecurityEpochSnapshot {
      epoch,
      participants: polkadot_sdk::frame_support::BoundedVec::try_from(alloc::vec![participant])
        .expect("single participant fits"),
      eligible_operators: Default::default(),
      total_reward_weight: 1,
    };
    pallet_staking::NativeSecurityEpochSnapshots::<crate::Runtime>::insert(epoch, snapshot);
    pallet_staking::NativeSecurityRewardPots::<crate::Runtime>::insert(
      epoch,
      pallet_staking::NativeSecurityRewardPot {
        total_reward_weight: 1,
        credited: reward,
        claimed: 0,
        status: pallet_staking::NativeSecurityRewardPotStatus::Finalized,
      },
    );
    pallet_staking::NativeSecurityRewardLiability::<crate::Runtime>::put(reward);
    let reward_account = Staking::native_security_reward_account();
    let _ = crate::Balances::deposit_creating(&reward_account, reward + crate::EXISTENTIAL_DEPOSIT);
    let prior_position =
      Staking::native_lp_lock(BOB, ALICE).expect("nomination fixture creates prior lock");
    let prior_lock = prior_position.amount;
    let lp_asset_id = prior_position.lp_asset_id;
    let staked_asset_id = Staking::staked_asset_id(0).expect("registered staked asset exists");
    let wallet_lp_before = <Assets as Inspect<_>>::balance(lp_asset_id, &BOB);
    let bob_native_before = crate::Balances::free_balance(&BOB);
    let reward_custody_before = crate::Balances::free_balance(&reward_account);
    let native_issuance_before = <Assets as Inspect<_>>::total_issuance(0);
    let staked_issuance_before = <Assets as Inspect<_>>::total_issuance(staked_asset_id);
    let lp_issuance_before = <Assets as Inspect<_>>::total_issuance(lp_asset_id);
    let (_, reserve_native_before, reserve_staked_before, _) =
      crate::configs::AssetConversionAdapter::native_staking_liquidity_pool_read_model()
        .expect("canonical native staking pool exists");
    let staking_pool_before = pallet_staking::Pools::<crate::Runtime>::get(0)
      .expect("registered native staking pool exists");
    let operator_backing_before =
      crate::configs::DelegationWeightedCollatorSessionManager::collator_backing_value(&ALICE);
    assert_eq!(
      Staking::native_security_mode(),
      NativeSecurityMode::TrustedSet
    );
    assert_noop!(
      Staking::claim_and_compound_native_security_reward(
        RuntimeOrigin::signed(BOB),
        epoch,
        ALICE,
        1
      ),
      pallet_staking::Error::<crate::Runtime>::NativeSecurityModeInactive
    );
    RuntimeNativeSecurityModeProvider::benchmark_prepare_lp_backed_selection();
    assert_eq!(
      Staking::native_security_mode(),
      NativeSecurityMode::LpBackedSelection
    );

    assert_ok!(Staking::claim_and_compound_native_security_reward(
      RuntimeOrigin::signed(BOB),
      epoch,
      ALICE,
      1,
    ));

    Staking::native_security_reward_claimed(epoch, BOB)
      .expect("compound consumes the frozen claim exactly once");
    assert_eq!(Staking::native_security_reward_liability(), 0);
    assert_eq!(
      Staking::native_security_reward_pot(epoch)
        .expect("finalized pot remains retained")
        .claimed,
      reward,
    );
    assert_eq!(
      crate::Balances::free_balance(&reward_account),
      reward_custody_before - reward,
    );
    assert_eq!(
      crate::Balances::free_balance(&BOB),
      bob_native_before,
      "the claimed native reward is consumed entirely by compound",
    );

    let lock = Staking::native_lp_lock(BOB, ALICE).expect("compound LP remains locked");
    let lp_out = lock.amount - prior_lock;
    assert!(lp_out > 0);
    assert_eq!(
      <Assets as Inspect<_>>::balance(lp_asset_id, &BOB),
      wallet_lp_before,
      "newly minted compound LP must move entirely into nomination custody",
    );
    assert_eq!(
      <Assets as Inspect<_>>::total_issuance(lp_asset_id) - lp_issuance_before,
      lp_out,
    );
    let (_, reserve_native_after, reserve_staked_after, _) =
      crate::configs::AssetConversionAdapter::native_staking_liquidity_pool_read_model()
        .expect("canonical native staking pool remains available");
    let staking_pool_after = pallet_staking::Pools::<crate::Runtime>::get(0)
      .expect("native staking pool remains available");
    let native_reserve_delta = reserve_native_after - reserve_native_before;
    let staked_reserve_delta = reserve_staked_after - reserve_staked_before;
    let stake_delta = staking_pool_after.accounted_balance - staking_pool_before.accounted_balance;
    let share_delta = staking_pool_after.total_shares - staking_pool_before.total_shares;
    assert_eq!(native_reserve_delta + stake_delta, reward);
    assert_eq!(staked_reserve_delta, share_delta);
    assert_eq!(
      <Assets as Inspect<_>>::total_issuance(0) - native_issuance_before,
      reward,
    );
    assert_eq!(
      <Assets as Inspect<_>>::total_issuance(staked_asset_id) - staked_issuance_before,
      share_delta,
    );
    assert!(
      crate::configs::DelegationWeightedCollatorSessionManager::collator_backing_value(&ALICE)
        > operator_backing_before,
    );
  });
}

#[test]
fn native_security_reward_compound_adapter_mints_canonical_lp_with_bounds() {
  use pallet_staking::NativeSecurityRewardCompound;
  use polkadot_sdk::frame_support::traits::fungibles::Inspect;

  new_test_ext().execute_with(|| {
    assert_ok!(create_test_asset(0, &ALICE));
    assert_ok!(Staking::register_staking_asset(RuntimeOrigin::root(), 0));
    setup_native_staking_lp_nomination(BOB, ALICE, 10);
    let (lp_asset_id, _, _, _) =
      crate::configs::AssetConversionAdapter::native_staking_liquidity_pool_read_model()
        .expect("canonical pool exists");
    let lp_before = <Assets as Inspect<_>>::balance(lp_asset_id, &BOB);
    let native_before = crate::Balances::free_balance(&BOB);

    let (actual_lp_asset_id, lp_out) =
      <crate::configs::staking_config::RuntimeNativeSecurityRewardCompound as NativeSecurityRewardCompound<
        crate::AccountId,
        u32,
        u128,
      >>::compound(&BOB, 1_000, 1)
      .expect("balanced compound succeeds");

    assert_eq!(actual_lp_asset_id, lp_asset_id);
    assert!(lp_out > 0);
    assert_eq!(
      <Assets as Inspect<_>>::balance(lp_asset_id, &BOB),
      lp_before + lp_out
    );
    assert_eq!(crate::Balances::free_balance(&BOB), native_before - 1_000);
  });
}

fn governance_primary_open_epoch() -> crate::BlockNumber {
  crate::configs::governance_config::ProposalLeadInPeriod::get().saturating_add(1)
}

fn governance_primary_last_open_epoch() -> crate::BlockNumber {
  governance_primary_open_epoch()
    .saturating_add(crate::configs::governance_config::ProposalVotingPeriod::get())
    .saturating_sub(1)
}

fn governance_maturity_epoch() -> crate::BlockNumber {
  governance_primary_last_open_epoch().saturating_add(1)
}

#[cfg(not(feature = "runtime-benchmarks"))]
fn governance_protection_last_open_epoch() -> crate::BlockNumber {
  crate::configs::governance_config::ProposalProtectionPeriod::get()
}

#[cfg(not(feature = "runtime-benchmarks"))]
fn governance_protection_close_epoch() -> crate::BlockNumber {
  governance_protection_last_open_epoch().saturating_add(1)
}

fn jump_to_governance_epoch(target: crate::BlockNumber) {
  System::set_block_number(target);
}

fn service_governance_epoch(target: crate::BlockNumber) {
  pallet_governance::LastProcessedEpoch::<crate::Runtime>::put(target.saturating_sub(1));
  System::set_block_number(target);
  let _ = Governance::on_initialize(target);
}

fn record_winning_vote(domain: u32, item_id: u32, account: crate::AccountId) {
  assert_ok!(Governance::record_winning_vote(
    RuntimeOrigin::root(),
    domain,
    item_id,
    account,
  ));
}

fn record_winning_vote_batch(
  domain: u32,
  item_id: u32,
  accounts: alloc::vec::Vec<crate::AccountId>,
) {
  let accounts = polkadot_sdk::frame_support::BoundedVec::try_from(accounts)
    .expect("batch accounts must fit runtime bound");
  assert_ok!(Governance::record_winning_vote_batch(
    RuntimeOrigin::root(),
    domain,
    item_id,
    accounts,
  ));
}

fn setup_native_staking_lp_nomination(
  owner: crate::AccountId,
  operator: crate::AccountId,
  amount: u128,
) {
  use polkadot_sdk::pallet_asset_conversion::PoolLocator;
  let native_asset_id = 0;
  assert_ok!(mint_tokens(native_asset_id, &ALICE, &owner, 1_000));
  assert_ok!(Staking::stake(
    RuntimeOrigin::signed(owner.clone()),
    native_asset_id,
    500
  ));
  let staked_asset_id = Staking::staked_asset_id(native_asset_id).expect("stNTVE must resolve");
  let base_asset = crate::configs::AssetKind::Local(native_asset_id);
  let staked_asset = crate::configs::AssetKind::Local(staked_asset_id);
  let _ = create_pool(
    RuntimeOrigin::signed(owner.clone()),
    base_asset,
    staked_asset,
  );
  if <Assets as Inspect<_>>::balance(staked_asset_id, &owner) >= 400
    && <Assets as Inspect<_>>::balance(native_asset_id, &owner) >= 400
  {
    let _ = add_liquidity(
      RuntimeOrigin::signed(owner.clone()),
      base_asset,
      staked_asset,
      400,
      400,
      1,
      1,
      &owner,
    );
  }
  let pool_id =
    <crate::Runtime as polkadot_sdk::pallet_asset_conversion::Config>::PoolLocator::pool_id(
      &base_asset,
      &staked_asset,
    )
    .expect("NTVE/stNTVE pool id must resolve");
  let pool = polkadot_sdk::pallet_asset_conversion::Pools::<crate::Runtime>::get(&pool_id)
    .expect("NTVE/stNTVE pool must exist");
  let lock_account = Staking::native_lp_lock_account();
  if System::providers(&lock_account) == 0 {
    let _ = System::inc_providers(&lock_account);
  }
  let owner_lp_before = <Assets as Inspect<_>>::balance(pool.lp_token, &owner);
  assert!(owner_lp_before >= amount);
  assert_ok!(Assets::transfer(
    RuntimeOrigin::signed(owner.clone()),
    pool.lp_token,
    lock_account.into(),
    amount,
  ));
  let is_new_participant =
    pallet_staking::NativeNominationOperators::<crate::Runtime>::get(&owner).is_empty();
  pallet_staking::NativeLpLocks::<crate::Runtime>::insert(
    &owner,
    &operator,
    pallet_staking::NativeLpLock {
      lp_asset_id: pool.lp_token,
      amount,
    },
  );
  pallet_staking::NativeNominationOperators::<crate::Runtime>::mutate(&owner, |operators| {
    if !operators.contains(&operator) {
      operators
        .try_push(operator.clone())
        .expect("test nomination must fit");
    }
  });
  if is_new_participant {
    pallet_staking::NativeSecurityParticipants::<crate::Runtime>::mutate(|participants| {
      participants
        .try_push(owner.clone())
        .expect("test participant must fit");
    });
  }
  pallet_staking::OperatorNativeLpLocked::<crate::Runtime>::mutate(&operator, |total| {
    *total = total.saturating_add(amount);
  });
  pallet_staking::AccountNativeLpLocked::<crate::Runtime>::mutate(&owner, |total| {
    *total = total.saturating_add(amount);
  });
  pallet_staking::TotalNativeLpLocked::<crate::Runtime>::mutate(|total| {
    *total = total.saturating_add(amount);
  });
}

fn submit_governance_proposal(domain: u32, item_id: u32) {
  assert_ok!(Governance::submit_proposal(
    RuntimeOrigin::root(),
    domain,
    item_id,
    ALICE,
    pallet_governance::ProposalCadenceMode::Ordinary,
    pallet_governance::ProposalPayloadKind::L2ParameterChange,
    Default::default(),
  ));
}

fn resolve_governance_proposal(
  domain: u32,
  item_id: u32,
  winners: alloc::vec::Vec<crate::AccountId>,
) {
  let winners = polkadot_sdk::frame_support::BoundedVec::try_from(winners)
    .expect("proposal winners must fit runtime bound");
  assert_ok!(Governance::resolve_proposal(
    RuntimeOrigin::root(),
    domain,
    item_id,
    winners,
  ));
}

fn reject_governance_proposal(domain: u32, item_id: u32) {
  assert_ok!(Governance::reject_proposal(
    RuntimeOrigin::root(),
    domain,
    item_id,
  ));
}

fn cast_governance_vote_kind(
  account: crate::AccountId,
  domain: u32,
  item_id: u32,
  vote: pallet_governance::ProposalVoteKind,
) {
  assert_ok!(Governance::cast_vote(
    RuntimeOrigin::signed(account),
    domain,
    item_id,
    vote,
  ));
}

fn cast_governance_vote(account: crate::AccountId, domain: u32, item_id: u32, aye: bool) {
  let vote = if aye {
    pallet_governance::ProposalVoteKind::Aye
  } else {
    pallet_governance::ProposalVoteKind::Nay
  };
  cast_governance_vote_kind(account, domain, item_id, vote);
}

fn prepare_weighted_governance_asset_stakes(
  asset_id: u32,
  stakes: &[(crate::AccountId, crate::Balance)],
) {
  assert_ok!(Staking::register_staking_asset(
    RuntimeOrigin::root(),
    asset_id,
  ));
  for (account, amount) in stakes {
    assert_ok!(Staking::stake(
      RuntimeOrigin::signed(account.clone()),
      asset_id,
      *amount,
    ));
  }
}

#[test]
fn governance_participation_coefficient_remains_runtime_configured_per_domain() {
  let mut ext = seeded_test_ext();
  ext.execute_with(|| {
    assert_eq!(
      Staking::governance_participation_coefficient(ASSET_A, &BOB),
      Some(FixedU128::from_inner(0))
    );
    record_winning_vote(ASSET_A, 100, BOB);
    assert_eq!(
      Staking::governance_participation_coefficient(ASSET_A, &BOB),
      Some(FixedU128::from_rational(1u128, 12u128))
    );
  });
}

#[test]
fn runtime_governance_zero_sum_eviction_clears_governance_participation_coefficient_after_decay() {
  let mut ext = seeded_test_ext();
  ext.execute_with(|| {
    record_winning_vote(ASSET_A, 100, BOB);
    assert_eq!(
      Staking::governance_participation_coefficient(ASSET_A, &BOB),
      Some(FixedU128::from_rational(1u128, 12u128))
    );
    System::set_block_number(4);
    Governance::on_initialize(4);
    assert_eq!(
      Staking::governance_participation_coefficient(ASSET_A, &BOB),
      Some(FixedU128::from_inner(0))
    );
  });
}

#[test]
fn runtime_governance_rejects_duplicate_item_within_live_window() {
  let mut ext = seeded_test_ext();
  ext.execute_with(|| {
    record_winning_vote(ASSET_A, 100, BOB);
    assert_noop!(
      Governance::record_winning_vote(RuntimeOrigin::root(), ASSET_A, 100, BOB),
      pallet_governance::Error::<crate::Runtime>::DuplicateWinningVoteResolutionItem
    );
    System::set_block_number(2);
    Governance::on_initialize(2);
    assert_noop!(
      Governance::record_winning_vote(RuntimeOrigin::root(), ASSET_A, 100, BOB),
      pallet_governance::Error::<crate::Runtime>::DuplicateWinningVoteResolutionItem
    );
  });
}

#[test]
fn runtime_governance_rejects_re_ingesting_one_item_for_different_accounts() {
  let mut ext = seeded_test_ext();
  ext.execute_with(|| {
    record_winning_vote_batch(ASSET_A, 100, alloc::vec![BOB, CHARLIE]);
    assert_noop!(
      Governance::record_winning_vote(RuntimeOrigin::root(), ASSET_A, 100, DAVE),
      pallet_governance::Error::<crate::Runtime>::DuplicateWinningVoteResolutionItem
    );
  });
}

#[test]
fn runtime_governance_proposal_resolution_feeds_reward_memory() {
  let mut ext = seeded_test_ext();
  ext.execute_with(|| {
    submit_governance_proposal(ASSET_A, 100);
    assert_eq!(Governance::active_proposal_count(ASSET_A), 1);
    assert_eq!(
      Governance::active_proposal_ids(ASSET_A).into_inner(),
      alloc::vec![100]
    );
    resolve_governance_proposal(ASSET_A, 100, alloc::vec![BOB, CHARLIE]);
    assert_eq!(Governance::active_proposal_count(ASSET_A), 0);
    assert!(Governance::active_proposal_ids(ASSET_A).is_empty());
    assert_eq!(
      Governance::finalized_proposal_outcome(ASSET_A, 100),
      Some(approved_governance_outcome(1, 2))
    );
    assert_eq!(
      Staking::governance_participation_coefficient(ASSET_A, &BOB),
      Some(FixedU128::from_rational(1u128, 12u128))
    );
    assert_eq!(
      Staking::governance_participation_coefficient(ASSET_A, &CHARLIE),
      Some(FixedU128::from_rational(1u128, 12u128))
    );
  });
}

#[test]
fn runtime_governance_recent_finalized_proposals_are_queryable() {
  let mut ext = seeded_test_ext();
  ext.execute_with(|| {
    submit_governance_proposal(ASSET_A, 100);
    resolve_governance_proposal(ASSET_A, 100, alloc::vec![BOB]);
    advance_to_block(2);
    submit_governance_proposal(ASSET_A, 101);
    reject_governance_proposal(ASSET_A, 101);
    advance_to_block(3);
    submit_governance_proposal(ASSET_B, 200);
    reject_governance_proposal(ASSET_B, 200);
    let asset_a = Governance::recent_finalized_proposals(ASSET_A).into_inner();
    assert_eq!(
      asset_a
        .iter()
        .map(|proposal| proposal.identity.item_id)
        .collect::<alloc::vec::Vec<_>>(),
      alloc::vec![101, 100]
    );
    assert_eq!(
      asset_a
        .iter()
        .map(|proposal| proposal.finalization.outcome.clone())
        .collect::<alloc::vec::Vec<_>>(),
      alloc::vec![
        rejected_governance_outcome(2, pallet_governance::ProposalRejectionReason::AdminRejected,),
        approved_governance_outcome(1, 1),
      ]
    );
    assert!(
      asset_a
        .iter()
        .all(|proposal| proposal.identity.domain == ASSET_A)
    );
    let asset_b = Governance::recent_finalized_proposals(ASSET_B).into_inner();
    assert_eq!(asset_b.len(), 1);
    assert_eq!(asset_b[0].identity.domain, ASSET_B);
    assert_eq!(asset_b[0].identity.item_id, 200);
    assert_eq!(
      asset_b[0].finalization.outcome,
      rejected_governance_outcome(3, pallet_governance::ProposalRejectionReason::AdminRejected,)
    );
  });
}

#[cfg(not(feature = "runtime-benchmarks"))]
#[test]
fn runtime_governance_auto_finalizes_matured_vote_resolution() {
  let mut ext = seeded_test_ext();
  ext.execute_with(|| {
    prepare_weighted_governance_asset_stakes(ASSET_A, &[(BOB, 500), (CHARLIE, 150), (DAVE, 150)]);
    submit_governance_proposal(ASSET_A, 103);
    jump_to_governance_epoch(governance_primary_open_epoch());
    cast_governance_vote(BOB, ASSET_A, 103, true);
    cast_governance_vote(CHARLIE, ASSET_A, 103, false);
    cast_governance_vote(DAVE, ASSET_A, 103, false);
    service_governance_epoch(governance_maturity_epoch());
    assert_eq!(Governance::active_proposal_count(ASSET_A), 0);
    assert_eq!(
      Staking::governance_participation_coefficient(ASSET_A, &BOB),
      Some(FixedU128::from_rational(1u128, 12u128))
    );
    assert_eq!(
      Staking::governance_participation_coefficient(ASSET_A, &CHARLIE),
      Some(FixedU128::from_inner(0))
    );
    assert_eq!(
      Staking::governance_participation_coefficient(ASSET_A, &DAVE),
      Some(FixedU128::from_inner(0))
    );
  });
}

#[cfg(not(feature = "runtime-benchmarks"))]
#[test]
fn runtime_governance_force_resolve_bypasses_voting_window() {
  let mut ext = seeded_test_ext();
  ext.execute_with(|| {
    prepare_weighted_governance_asset_stakes(ASSET_A, &[(BOB, 500), (CHARLIE, 150), (DAVE, 150)]);
    submit_governance_proposal(ASSET_A, 101);
    jump_to_governance_epoch(governance_primary_open_epoch());
    cast_governance_vote(BOB, ASSET_A, 101, true);
    cast_governance_vote(CHARLIE, ASSET_A, 101, false);
    cast_governance_vote(DAVE, ASSET_A, 101, false);
    assert_ok!(Governance::force_resolve_proposal_from_votes(
      RuntimeOrigin::root(),
      ASSET_A,
      101,
    ));
    assert_eq!(
      Staking::governance_participation_coefficient(ASSET_A, &BOB),
      Some(FixedU128::from_rational(1u128, 12u128))
    );
    assert_eq!(
      Staking::governance_participation_coefficient(ASSET_A, &CHARLIE),
      Some(FixedU128::from_inner(0))
    );
    assert_eq!(
      Staking::governance_participation_coefficient(ASSET_A, &DAVE),
      Some(FixedU128::from_inner(0))
    );
  });
}

#[cfg(not(feature = "runtime-benchmarks"))]
#[test]
fn runtime_governance_immediate_veto_cancels_proposal_without_reward_credit() {
  let mut ext = seeded_test_ext();
  ext.execute_with(|| {
    use primitives::{AssetKind, ecosystem::protocol_tokens};

    let veto_asset_id = protocol_tokens::VETO_ASSET_ID;
    assert!(<Assets as Inspect<_>>::asset_exists(veto_asset_id));
    assert_eq!(
      <Assets as MetadataInspect<_>>::name(veto_asset_id),
      b"Veto Governance Token".to_vec()
    );
    assert_eq!(
      <Assets as MetadataInspect<_>>::symbol(veto_asset_id),
      b"VETO".to_vec()
    );
    assert_eq!(<Assets as MetadataInspect<_>>::decimals(veto_asset_id), 12);
    assert_ok!(<Assets as FungiblesMutate<_>>::mint_into(
      veto_asset_id,
      &BOB,
      60
    ));
    assert_ok!(<Assets as FungiblesMutate<_>>::mint_into(
      veto_asset_id,
      &CHARLIE,
      40
    ));
    submit_governance_proposal(ASSET_A, 150);
    cast_governance_vote_kind(BOB, ASSET_A, 150, pallet_governance::ProposalVoteKind::Veto);
    assert_eq!(
      <Assets as Inspect<_>>::total_issuance(veto_asset_id),
      100,
      "runtime veto weight should resolve against live VETO issuance"
    );
    assert_eq!(
      primitives::get_well_known_metadata(AssetKind::Local(veto_asset_id))
        .expect("well-known metadata must exist")
        .symbol,
      b"VETO".to_vec()
    );
    assert_eq!(
      Governance::finalized_proposal_outcome(ASSET_A, 150),
      Some(veto_cancelled_governance_outcome(1, 420))
    );
    assert_eq!(
      Staking::governance_participation_coefficient(ASSET_A, &BOB),
      Some(FixedU128::from_inner(0))
    );
  });
}

#[cfg(not(feature = "runtime-benchmarks"))]
#[test]
fn runtime_governance_sub_percent_veto_does_not_block_main_track_resolution() {
  let mut ext = seeded_test_ext();
  ext.execute_with(|| {
    use primitives::ecosystem::protocol_tokens;

    let maturity_epoch = governance_maturity_epoch();
    prepare_weighted_governance_asset_stakes(ASSET_A, &[(BOB, 500), (CHARLIE, 150)]);
    let veto_asset_id = protocol_tokens::VETO_ASSET_ID;
    assert_ok!(<Assets as FungiblesMutate<_>>::mint_into(
      veto_asset_id,
      &BOB,
      9
    ));
    assert_ok!(<Assets as FungiblesMutate<_>>::mint_into(
      veto_asset_id,
      &CHARLIE,
      991
    ));
    submit_governance_proposal(ASSET_A, 153);
    jump_to_governance_epoch(governance_primary_open_epoch());
    cast_governance_vote(BOB, ASSET_A, 153, true);
    cast_governance_vote(CHARLIE, ASSET_A, 153, false);
    cast_governance_vote_kind(BOB, ASSET_A, 153, pallet_governance::ProposalVoteKind::Veto);
    service_governance_epoch(maturity_epoch);
    assert_eq!(
      Governance::finalized_proposal_outcome(ASSET_A, 153),
      Some(approved_governance_outcome(maturity_epoch, 1))
    );
    assert_eq!(
      Staking::governance_participation_coefficient(ASSET_A, &BOB),
      Some(FixedU128::from_rational(1u128, 12u128))
    );
  });
}

#[cfg(not(feature = "runtime-benchmarks"))]
#[test]
fn runtime_governance_rejects_protection_vote_after_protection_window_close() {
  let mut ext = seeded_test_ext();
  ext.execute_with(|| {
    use primitives::ecosystem::protocol_tokens;

    let maturity_epoch = governance_maturity_epoch();
    prepare_weighted_governance_asset_stakes(ASSET_A, &[(BOB, 500), (CHARLIE, 150)]);
    let veto_asset_id = protocol_tokens::VETO_ASSET_ID;
    assert_ok!(<Assets as FungiblesMutate<_>>::mint_into(
      veto_asset_id,
      &BOB,
      50
    ));
    assert_ok!(<Assets as FungiblesMutate<_>>::mint_into(
      veto_asset_id,
      &CHARLIE,
      50
    ));
    submit_governance_proposal(ASSET_A, 154);
    jump_to_governance_epoch(governance_primary_open_epoch());
    cast_governance_vote(BOB, ASSET_A, 154, true);
    cast_governance_vote(CHARLIE, ASSET_A, 154, false);
    jump_to_governance_epoch(governance_protection_close_epoch());
    assert_noop!(
      Governance::cast_vote(
        RuntimeOrigin::signed(BOB),
        ASSET_A,
        154,
        pallet_governance::ProposalVoteKind::Veto,
      ),
      pallet_governance::Error::<crate::Runtime>::ProposalProtectionTrackClosed
    );
    assert_eq!(
      Governance::proposal_vote_tally(ASSET_A, 154)
        .expect("proposal must stay active after rejected late veto")
        .veto_voters,
      0
    );
    jump_to_governance_epoch(maturity_epoch);
    assert_ok!(Governance::resolve_proposal_from_votes(
      RuntimeOrigin::root(),
      ASSET_A,
      154,
    ));
    assert_eq!(
      Governance::finalized_proposal_outcome(ASSET_A, 154),
      Some(approved_governance_outcome(maturity_epoch, 1))
    );
  });
}

#[cfg(not(feature = "runtime-benchmarks"))]
#[test]
fn runtime_governance_pass_can_replace_prior_veto_vote() {
  let mut ext = seeded_test_ext();
  ext.execute_with(|| {
    use primitives::ecosystem::protocol_tokens;

    let maturity_epoch = governance_maturity_epoch();
    prepare_weighted_governance_asset_stakes(ASSET_A, &[(BOB, 500)]);
    let veto_asset_id = protocol_tokens::VETO_ASSET_ID;
    assert_ok!(<Assets as FungiblesMutate<_>>::mint_into(
      veto_asset_id,
      &BOB,
      40
    ));
    assert_ok!(<Assets as FungiblesMutate<_>>::mint_into(
      veto_asset_id,
      &CHARLIE,
      60
    ));
    submit_governance_proposal(ASSET_A, 151);
    cast_governance_vote_kind(BOB, ASSET_A, 151, pallet_governance::ProposalVoteKind::Veto);
    cast_governance_vote_kind(BOB, ASSET_A, 151, pallet_governance::ProposalVoteKind::Pass);
    jump_to_governance_epoch(governance_primary_open_epoch());
    cast_governance_vote(BOB, ASSET_A, 151, true);
    let tally = Governance::proposal_vote_tally(ASSET_A, 151).expect("proposal must stay active");
    assert_eq!(tally.veto_voters, 0);
    assert_eq!(tally.pass_voters, 1);
    assert_eq!(tally.veto_weight, polkadot_sdk::sp_core::U256::from(0));
    assert_eq!(tally.pass_weight, polkadot_sdk::sp_core::U256::from(280));
    service_governance_epoch(maturity_epoch);
    assert_eq!(
      Governance::finalized_proposal_outcome(ASSET_A, 151),
      Some(approved_governance_outcome(maturity_epoch, 1))
    );
  });
}

#[cfg(not(feature = "runtime-benchmarks"))]
#[test]
fn runtime_governance_vote_power_profiles_match_launch_policy() {
  let mut ext = seeded_test_ext();
  ext.execute_with(|| {
    let bldr_id = primitives::ecosystem::protocol_tokens::BLDR_ASSET_ID;
    submit_governance_proposal(ASSET_A, 159);
    submit_governance_proposal(bldr_id, 160);
    assert_eq!(
      Governance::proposal_vote_power_profile(
        ASSET_A,
        159,
        pallet_governance::ProposalVoteKind::Aye,
      ),
      Some(pallet_governance::ProposalVotePowerProfile::DecliningDirectStake)
    );
    assert_eq!(
      Governance::proposal_vote_power_profile(
        ASSET_A,
        159,
        pallet_governance::ProposalVoteKind::Veto,
      ),
      Some(pallet_governance::ProposalVotePowerProfile::DecliningVetoAsset)
    );
    assert_eq!(
      Governance::proposal_vote_power_profile(
        bldr_id,
        160,
        pallet_governance::ProposalVoteKind::Aye,
      ),
      Some(pallet_governance::ProposalVotePowerProfile::DecliningDirectStake)
    );
    assert_eq!(
      Governance::proposal_vote_power_profile(
        bldr_id,
        160,
        pallet_governance::ProposalVoteKind::Veto,
      ),
      Some(pallet_governance::ProposalVotePowerProfile::DecliningNativeStake)
    );
  });
}

#[cfg(not(feature = "runtime-benchmarks"))]
#[test]
fn runtime_governance_domain_policy_view_matches_launch_hierarchy() {
  let mut ext = seeded_test_ext();
  ext.execute_with(|| {
    let bldr_id = primitives::ecosystem::protocol_tokens::BLDR_ASSET_ID;
    assert_eq!(
      Governance::governance_domain_policy(ASSET_A),
      pallet_governance::GovernanceDomainPolicy {
        ordinary_power_profile: pallet_governance::ProposalVotePowerProfile::DecliningDirectStake,
        protection_power_profile: pallet_governance::ProposalVotePowerProfile::DecliningVetoAsset,
      }
    );
    assert_eq!(
      Governance::governance_domain_policy(bldr_id),
      pallet_governance::GovernanceDomainPolicy {
        ordinary_power_profile: pallet_governance::ProposalVotePowerProfile::DecliningDirectStake,
        protection_power_profile: pallet_governance::ProposalVotePowerProfile::DecliningNativeStake,
      }
    );
  });
}

#[cfg(not(feature = "runtime-benchmarks"))]
#[test]
fn runtime_governance_bldr_primary_track_keeps_declining_same_domain_weight() {
  let mut ext = seeded_test_ext();
  ext.execute_with(|| {
    use primitives::ecosystem::protocol_tokens;

    let bldr_id = protocol_tokens::BLDR_ASSET_ID;
    assert_ok!(<Assets as FungiblesMutate<_>>::mint_into(
      bldr_id, &BOB, 100
    ));
    assert_ok!(<Assets as FungiblesMutate<_>>::mint_into(
      bldr_id, &CHARLIE, 100
    ));
    prepare_weighted_governance_asset_stakes(bldr_id, &[(BOB, 50), (CHARLIE, 50)]);
    submit_governance_proposal(bldr_id, 160);
    jump_to_governance_epoch(governance_primary_open_epoch());
    cast_governance_vote(BOB, bldr_id, 160, true);
    jump_to_governance_epoch(governance_primary_last_open_epoch());
    cast_governance_vote(CHARLIE, bldr_id, 160, true);
    let tally = Governance::proposal_vote_tally(bldr_id, 160).expect("proposal must stay active");
    assert_eq!(tally.aye_voters, 2);
    assert_eq!(tally.aye_weight, polkadot_sdk::sp_core::U256::from(400));
    assert_eq!(tally.nay_weight, polkadot_sdk::sp_core::U256::from(0));
  });
}

#[cfg(not(feature = "runtime-benchmarks"))]
#[test]
fn runtime_governance_bldr_protection_track_uses_declining_native_stake() {
  let mut ext = seeded_test_ext();
  ext.execute_with(|| {
    use polkadot_sdk::frame_support::BoundedVec;

    let bldr_id = primitives::ecosystem::protocol_tokens::BLDR_ASSET_ID;
    polkadot_sdk::pallet_collator_selection::Invulnerables::<crate::Runtime>::put(
      BoundedVec::try_from(alloc::vec![ALICE]).expect("single invulnerable must fit"),
    );
    assert_ok!(create_test_asset(0, &ALICE));
    assert_ok!(Staking::register_staking_asset(RuntimeOrigin::root(), 0));
    setup_native_staking_lp_nomination(BOB, ALICE, 20);
    setup_native_staking_lp_nomination(CHARLIE, ALICE, 30);
    submit_governance_proposal(bldr_id, 161);
    cast_governance_vote_kind(BOB, bldr_id, 161, pallet_governance::ProposalVoteKind::Pass);
    let early_tally =
      Governance::proposal_vote_tally(bldr_id, 161).expect("proposal must stay active");
    assert_eq!(
      early_tally.pass_weight,
      polkadot_sdk::sp_core::U256::from(280)
    );
    jump_to_governance_epoch(governance_protection_last_open_epoch());
    cast_governance_vote_kind(BOB, bldr_id, 161, pallet_governance::ProposalVoteKind::Veto);
    let late_tally =
      Governance::proposal_vote_tally(bldr_id, 161).expect("proposal must stay active");
    assert_eq!(late_tally.pass_voters, 0);
    assert_eq!(late_tally.veto_voters, 1);
    assert_eq!(late_tally.pass_weight, polkadot_sdk::sp_core::U256::from(0));
    assert_eq!(
      late_tally.veto_weight,
      polkadot_sdk::sp_core::U256::from(40)
    );
  });
}

#[cfg(not(feature = "runtime-benchmarks"))]
#[test]
fn runtime_governance_bldr_native_vote_power_is_frozen_against_lp_reserve_changes() {
  let mut ext = seeded_test_ext();
  ext.execute_with(|| {
    use polkadot_sdk::frame_support::BoundedVec;

    let bldr_id = primitives::ecosystem::protocol_tokens::BLDR_ASSET_ID;
    polkadot_sdk::pallet_collator_selection::Invulnerables::<crate::Runtime>::put(
      BoundedVec::try_from(alloc::vec![ALICE]).expect("single invulnerable must fit"),
    );
    assert_ok!(create_test_asset(0, &ALICE));
    assert_ok!(Staking::register_staking_asset(RuntimeOrigin::root(), 0));
    setup_native_staking_lp_nomination(BOB, ALICE, 20);
    submit_governance_proposal(bldr_id, 162);
    cast_governance_vote_kind(BOB, bldr_id, 162, pallet_governance::ProposalVoteKind::Pass);
    assert_noop!(
      Staking::request_unlock_native_lp(RuntimeOrigin::signed(BOB), ALICE, 1),
      pallet_staking::Error::<crate::Runtime>::NativeGovernanceLockActive
    );
    let early_tally =
      Governance::proposal_vote_tally(bldr_id, 162).expect("proposal must stay active");
    assert_eq!(
      early_tally.pass_weight,
      polkadot_sdk::sp_core::U256::from(280)
    );
    let early_view = Governance::account_governance_power_view(bldr_id, 162, BOB)
      .expect("active proposal must expose account governance view");
    assert!(early_view.governance_lock_until.is_some());
    assert_eq!(
      early_view.protection_power_profile,
      pallet_governance::ProposalVotePowerProfile::DecliningNativeStake
    );
    assert_eq!(
      early_view.current_protection_raw_power,
      polkadot_sdk::sp_core::U256::from(40)
    );
    let frozen_pass = early_view
      .frozen_protection_ballot
      .expect("pass ballot must be frozen");
    assert_eq!(frozen_pass.vote, pallet_governance::ProposalVoteKind::Pass);
    assert_eq!(frozen_pass.weight, polkadot_sdk::sp_core::U256::from(280));
    assert_eq!(frozen_pass.raw_power, polkadot_sdk::sp_core::U256::from(40));
    assert_ok!(mint_tokens(0, &ALICE, &CHARLIE, 200));
    assert_ok!(
      crate::configs::AssetConversionAdapter::donate_native_staking_liquidity_from_ntve(
        &CHARLIE,
        200,
        100,
        polkadot_sdk::sp_runtime::Perbill::zero(),
      ),
      (100, 100)
    );
    assert_ok!(mint_tokens(0, &ALICE, &BOB, 20));
    assert_ok!(Staking::lock_native_asset_for_governance(
      RuntimeOrigin::signed(BOB),
      0,
      20,
    ));
    record_winning_vote(bldr_id, 702, BOB);
    let later_tally =
      Governance::proposal_vote_tally(bldr_id, 162).expect("proposal must stay active");
    assert_eq!(
      later_tally.pass_weight,
      polkadot_sdk::sp_core::U256::from(280)
    );
    let later_view = Governance::account_governance_power_view(bldr_id, 162, BOB)
      .expect("active proposal must expose account governance view");
    assert!(later_view.current_protection_raw_power > frozen_pass.raw_power);
    assert_eq!(later_view.frozen_protection_ballot, Some(frozen_pass));
  });
}

#[cfg(not(feature = "runtime-benchmarks"))]
#[test]
fn trusted_security_path_composes_liquid_receipt_donation_governance_and_exit() {
  let mut ext = seeded_test_ext();
  ext.execute_with(|| {
    use polkadot_sdk::pallet_asset_conversion::PoolLocator;

    assert_eq!(
      Staking::native_security_mode(),
      pallet_staking::NativeSecurityMode::TrustedSet
    );
    assert_ok!(create_test_asset(0, &ALICE));
    assert_ok!(mint_tokens(0, &ALICE, &BOB, 1_000));
    assert_ok!(mint_tokens(0, &ALICE, &CHARLIE, 200));
    assert_ok!(Staking::register_staking_asset(RuntimeOrigin::root(), 0));
    assert_ok!(Staking::stake(RuntimeOrigin::signed(BOB), 0, 500));
    let staked_asset_id = Staking::staked_asset_id(0).expect("stNTVE must resolve");
    assert_ok!(Assets::transfer(
      RuntimeOrigin::signed(BOB),
      staked_asset_id,
      DAVE.into(),
      50,
    ));
    assert_eq!(<Assets as Inspect<_>>::balance(staked_asset_id, &DAVE), 50);

    let native = crate::configs::AssetKind::Local(0);
    let staked = crate::configs::AssetKind::Local(staked_asset_id);
    assert_ok!(create_pool(RuntimeOrigin::signed(BOB), native, staked));
    assert_ok!(add_liquidity(
      RuntimeOrigin::signed(BOB),
      native,
      staked,
      400,
      400,
      1,
      1,
      &BOB,
    ));
    let pool_id =
      <crate::Runtime as polkadot_sdk::pallet_asset_conversion::Config>::PoolLocator::pool_id(
        &native, &staked,
      )
      .expect("native staking pool id");
    let pool = polkadot_sdk::pallet_asset_conversion::Pools::<crate::Runtime>::get(&pool_id)
      .expect("native staking pool");
    let lp_supply_before = <Assets as Inspect<_>>::total_issuance(pool.lp_token);
    assert_ok!(Staking::lock_native_lp_for_governance(
      RuntimeOrigin::signed(BOB),
      pool.lp_token,
      20,
    ));

    let domain = primitives::ecosystem::protocol_tokens::BLDR_ASSET_ID;
    submit_governance_proposal(domain, 165);
    cast_governance_vote_kind(BOB, domain, 165, pallet_governance::ProposalVoteKind::Pass);
    let power_view = Governance::account_governance_power_view(domain, 165, BOB)
      .expect("active proposal power view");
    let governance_unlock = power_view
      .governance_lock_until
      .expect("vote extends governance custody");
    let frozen = power_view.frozen_protection_ballot.expect("frozen ballot");
    assert_noop!(
      Staking::request_unlock_native_lp_for_governance(RuntimeOrigin::signed(BOB), 20),
      pallet_staking::Error::<crate::Runtime>::NativeGovernanceLockActive
    );
    assert_ok!(
      crate::configs::AssetConversionAdapter::donate_native_staking_liquidity_from_ntve(
        &CHARLIE,
        200,
        100,
        polkadot_sdk::sp_runtime::Perbill::zero(),
      ),
      (100, 100)
    );
    assert_eq!(
      <Assets as Inspect<_>>::total_issuance(pool.lp_token),
      lp_supply_before
    );
    assert_eq!(
      Governance::account_governance_power_view(domain, 165, BOB)
        .expect("updated power view")
        .frozen_protection_ballot,
      Some(frozen)
    );

    reject_governance_proposal(domain, 165);
    System::set_block_number(governance_unlock);
    assert_ok!(Staking::request_unlock_native_lp_for_governance(
      RuntimeOrigin::signed(BOB),
      20,
    ));
    assert_noop!(
      Staking::withdraw_unlocked_native_lp_for_governance(RuntimeOrigin::signed(BOB)),
      pallet_staking::Error::<crate::Runtime>::NativeLpUnlockNotReady
    );
    System::set_block_number(
      System::block_number()
        .saturating_add(crate::configs::staking_config::NativeLpUnlockDelay::get()),
    );
    assert_ok!(Staking::withdraw_unlocked_native_lp_for_governance(
      RuntimeOrigin::signed(BOB),
    ));
    let shares_before = <Assets as Inspect<_>>::balance(staked_asset_id, &BOB);
    let native_before = <Assets as Inspect<_>>::balance(0, &BOB);
    assert_ok!(Staking::unstake(RuntimeOrigin::signed(BOB), 0, 10));
    assert_eq!(
      <Assets as Inspect<_>>::balance(staked_asset_id, &BOB),
      shares_before - 10
    );
    assert!(<Assets as Inspect<_>>::balance(0, &BOB) > native_before);
    assert_eq!(
      Staking::native_locked_lp_position(BOB).collator_locked_lp,
      0
    );
    assert_eq!(Staking::operator_native_lp_locked(ALICE), 0);
    assert!(matches!(
      Staking::native_security_view(),
      Ok(pallet_staking::NativeSecurityView::TrustedSet { .. })
    ));
    #[cfg(feature = "try-runtime")]
    crate::tests::common::assert_subsystem_reconciliation(System::block_number());
  });
}

#[cfg(not(feature = "runtime-benchmarks"))]
#[test]
fn runtime_governance_standalone_lp_lock_feeds_native_vote_power() {
  let mut ext = seeded_test_ext();
  ext.execute_with(|| {
    use polkadot_sdk::frame_support::BoundedVec;
    use polkadot_sdk::pallet_asset_conversion::PoolLocator;

    let bldr_id = primitives::ecosystem::protocol_tokens::BLDR_ASSET_ID;
    polkadot_sdk::pallet_collator_selection::Invulnerables::<crate::Runtime>::put(
      BoundedVec::try_from(alloc::vec![ALICE]).expect("single invulnerable must fit"),
    );
    assert_ok!(create_test_asset(0, &ALICE));
    assert_ok!(mint_tokens(0, &ALICE, &BOB, 1_000));
    assert_ok!(Staking::register_staking_asset(RuntimeOrigin::root(), 0));
    assert_ok!(Staking::stake(RuntimeOrigin::signed(BOB), 0, 500));
    let staked_asset_id = Staking::staked_asset_id(0).expect("stNTVE must resolve");
    let base_asset = crate::configs::AssetKind::Local(0);
    let staked_asset = crate::configs::AssetKind::Local(staked_asset_id);
    assert_ok!(create_pool(
      RuntimeOrigin::signed(BOB),
      base_asset,
      staked_asset,
    ));
    assert_ok!(add_liquidity(
      RuntimeOrigin::signed(BOB),
      base_asset,
      staked_asset,
      400,
      400,
      1,
      1,
      &BOB,
    ));
    let pool_id =
      <crate::Runtime as polkadot_sdk::pallet_asset_conversion::Config>::PoolLocator::pool_id(
        &base_asset,
        &staked_asset,
      )
      .expect("NTVE/stNTVE pool id must resolve");
    let pool = polkadot_sdk::pallet_asset_conversion::Pools::<crate::Runtime>::get(&pool_id)
      .expect("NTVE/stNTVE pool must exist");
    assert_ok!(Staking::lock_native_lp_for_governance(
      RuntimeOrigin::signed(BOB),
      pool.lp_token,
      20,
    ));
    assert_eq!(Staking::account_native_lp_locked(BOB), 20);
    assert_eq!(
      Staking::native_locked_lp_position(BOB).collator_locked_lp,
      0
    );
    submit_governance_proposal(bldr_id, 163);
    cast_governance_vote_kind(BOB, bldr_id, 163, pallet_governance::ProposalVoteKind::Pass);
    let tally = Governance::proposal_vote_tally(bldr_id, 163).expect("proposal must stay active");
    assert_eq!(tally.pass_weight, polkadot_sdk::sp_core::U256::from(280));
    assert_noop!(
      Staking::request_unlock_native_lp_for_governance(RuntimeOrigin::signed(BOB), 1),
      pallet_staking::Error::<crate::Runtime>::NativeGovernanceLockActive
    );
  });
}

#[cfg(not(feature = "runtime-benchmarks"))]
#[test]
fn runtime_governance_native_and_stntve_locks_feed_native_vote_power() {
  let mut ext = seeded_test_ext();
  ext.execute_with(|| {
    use polkadot_sdk::frame_support::BoundedVec;

    let bldr_id = primitives::ecosystem::protocol_tokens::BLDR_ASSET_ID;
    polkadot_sdk::pallet_collator_selection::Invulnerables::<crate::Runtime>::put(
      BoundedVec::try_from(alloc::vec![ALICE]).expect("single invulnerable must fit"),
    );
    assert_ok!(create_test_asset(0, &ALICE));
    assert_ok!(mint_tokens(0, &ALICE, &BOB, 1_000));
    assert_ok!(Staking::register_staking_asset(RuntimeOrigin::root(), 0));
    assert_ok!(Staking::stake(RuntimeOrigin::signed(BOB), 0, 100));
    let staked_asset_id = Staking::staked_asset_id(0).expect("stNTVE must resolve");
    assert_ok!(Staking::lock_native_asset_for_governance(
      RuntimeOrigin::signed(BOB),
      0,
      20,
    ));
    assert_ok!(Staking::lock_native_asset_for_governance(
      RuntimeOrigin::signed(BOB),
      staked_asset_id,
      20,
    ));
    submit_governance_proposal(bldr_id, 164);
    cast_governance_vote_kind(BOB, bldr_id, 164, pallet_governance::ProposalVoteKind::Pass);
    let tally = Governance::proposal_vote_tally(bldr_id, 164).expect("proposal must stay active");
    assert_eq!(tally.pass_weight, polkadot_sdk::sp_core::U256::from(280));
    assert_noop!(
      Staking::request_unlock_native_asset_for_governance(
        RuntimeOrigin::signed(BOB),
        staked_asset_id,
        1,
      ),
      pallet_staking::Error::<crate::Runtime>::NativeGovernanceLockActive
    );
  });
}

#[cfg(not(feature = "runtime-benchmarks"))]
#[test]
fn runtime_governance_participation_does_not_touch_staking_snapshots() {
  let mut ext = seeded_test_ext();
  ext.execute_with(|| {
    assert_ok!(create_test_asset(0, &ALICE));
    assert_ok!(Staking::register_staking_asset(RuntimeOrigin::root(), 0));
    record_winning_vote(0, 701, BOB);
    assert_eq!(
      Governance::governance_participation_coefficient(0, BOB),
      FixedU128::from_rational(1u128, 12u128)
    );
    System::reset_events();
    assert_eq!(
      Staking::on_idle(System::block_number(), Weight::MAX),
      Weight::zero()
    );
  });
}

#[cfg(not(feature = "runtime-benchmarks"))]
#[test]
fn runtime_governance_bldr_native_protection_track_can_cancel_immediately() {
  let mut ext = seeded_test_ext();
  ext.execute_with(|| {
    use polkadot_sdk::frame_support::BoundedVec;

    let bldr_id = primitives::ecosystem::protocol_tokens::BLDR_ASSET_ID;
    polkadot_sdk::pallet_collator_selection::Invulnerables::<crate::Runtime>::put(
      BoundedVec::try_from(alloc::vec![ALICE]).expect("single invulnerable must fit"),
    );
    assert_ok!(create_test_asset(0, &ALICE));
    assert_ok!(Staking::register_staking_asset(RuntimeOrigin::root(), 0));
    setup_native_staking_lp_nomination(BOB, ALICE, 30);
    setup_native_staking_lp_nomination(CHARLIE, ALICE, 20);
    submit_governance_proposal(bldr_id, 162);
    cast_governance_vote_kind(BOB, bldr_id, 162, pallet_governance::ProposalVoteKind::Veto);
    assert_eq!(
      Governance::finalized_proposal_outcome(bldr_id, 162),
      Some(veto_cancelled_governance_outcome(1, 420))
    );
  });
}

#[cfg(not(feature = "runtime-benchmarks"))]
#[test]
fn runtime_governance_declining_power_rewards_early_ordinary_votes() {
  let mut ext = seeded_test_ext();
  ext.execute_with(|| {
    prepare_weighted_governance_asset_stakes(ASSET_A, &[(BOB, 50), (CHARLIE, 50)]);
    submit_governance_proposal(ASSET_A, 160);
    jump_to_governance_epoch(governance_primary_open_epoch());
    cast_governance_vote(BOB, ASSET_A, 160, true);
    jump_to_governance_epoch(governance_primary_last_open_epoch());
    cast_governance_vote(CHARLIE, ASSET_A, 160, true);
    let tally = Governance::proposal_vote_tally(ASSET_A, 160).expect("proposal must stay active");
    assert_eq!(tally.aye_voters, 2);
    assert_eq!(tally.aye_weight, polkadot_sdk::sp_core::U256::from(400));
    assert_eq!(tally.nay_weight, polkadot_sdk::sp_core::U256::from(0));
  });
}

#[cfg(not(feature = "runtime-benchmarks"))]
#[test]
fn runtime_governance_veto_track_switch_reprices_to_late_weight() {
  let mut ext = seeded_test_ext();
  ext.execute_with(|| {
    use primitives::ecosystem::protocol_tokens;

    let veto_asset_id = protocol_tokens::VETO_ASSET_ID;
    assert_ok!(<Assets as FungiblesMutate<_>>::mint_into(
      veto_asset_id,
      &BOB,
      40
    ));
    assert_ok!(<Assets as FungiblesMutate<_>>::mint_into(
      veto_asset_id,
      &CHARLIE,
      60
    ));
    submit_governance_proposal(ASSET_A, 161);
    cast_governance_vote_kind(BOB, ASSET_A, 161, pallet_governance::ProposalVoteKind::Pass);
    let early_tally =
      Governance::proposal_vote_tally(ASSET_A, 161).expect("proposal must stay active");
    assert_eq!(
      early_tally.pass_weight,
      polkadot_sdk::sp_core::U256::from(280)
    );
    jump_to_governance_epoch(governance_protection_last_open_epoch());
    cast_governance_vote_kind(BOB, ASSET_A, 161, pallet_governance::ProposalVoteKind::Veto);
    let late_tally =
      Governance::proposal_vote_tally(ASSET_A, 161).expect("proposal must stay active");
    assert_eq!(late_tally.pass_voters, 0);
    assert_eq!(late_tally.veto_voters, 1);
    assert_eq!(late_tally.pass_weight, polkadot_sdk::sp_core::U256::from(0));
    assert_eq!(
      late_tally.veto_weight,
      polkadot_sdk::sp_core::U256::from(40)
    );
  });
}

#[cfg(not(feature = "runtime-benchmarks"))]
#[test]
fn runtime_governance_pass_can_unblock_main_track_resolution() {
  let mut ext = seeded_test_ext();
  ext.execute_with(|| {
    use primitives::ecosystem::protocol_tokens;

    let maturity_epoch = governance_maturity_epoch();
    prepare_weighted_governance_asset_stakes(ASSET_A, &[(BOB, 500), (CHARLIE, 150)]);
    let veto_asset_id = protocol_tokens::VETO_ASSET_ID;
    assert_ok!(<Assets as FungiblesMutate<_>>::mint_into(
      veto_asset_id,
      &BOB,
      20
    ));
    assert_ok!(<Assets as FungiblesMutate<_>>::mint_into(
      veto_asset_id,
      &CHARLIE,
      30
    ));
    assert_ok!(<Assets as FungiblesMutate<_>>::mint_into(
      veto_asset_id,
      &DAVE,
      50
    ));
    submit_governance_proposal(ASSET_A, 152);
    jump_to_governance_epoch(governance_primary_open_epoch());
    cast_governance_vote(BOB, ASSET_A, 152, true);
    cast_governance_vote(CHARLIE, ASSET_A, 152, false);
    cast_governance_vote_kind(BOB, ASSET_A, 152, pallet_governance::ProposalVoteKind::Veto);
    cast_governance_vote_kind(
      CHARLIE,
      ASSET_A,
      152,
      pallet_governance::ProposalVoteKind::Pass,
    );
    service_governance_epoch(maturity_epoch);
    assert_eq!(
      Governance::finalized_proposal_outcome(ASSET_A, 152),
      Some(approved_governance_outcome(maturity_epoch, 1))
    );
    assert_eq!(
      Staking::governance_participation_coefficient(ASSET_A, &BOB),
      Some(FixedU128::from_rational(1u128, 12u128))
    );
  });
}

#[cfg(not(feature = "runtime-benchmarks"))]
#[test]
fn runtime_governance_vote_resolution_feeds_reward_memory() {
  let mut ext = seeded_test_ext();
  ext.execute_with(|| {
    prepare_weighted_governance_asset_stakes(ASSET_A, &[(BOB, 500), (CHARLIE, 150), (DAVE, 150)]);
    submit_governance_proposal(ASSET_A, 101);
    jump_to_governance_epoch(governance_primary_open_epoch());
    cast_governance_vote(BOB, ASSET_A, 101, true);
    cast_governance_vote(CHARLIE, ASSET_A, 101, false);
    cast_governance_vote(DAVE, ASSET_A, 101, false);
    assert_noop!(
      Governance::resolve_proposal_from_votes(RuntimeOrigin::root(), ASSET_A, 101),
      pallet_governance::Error::<crate::Runtime>::ProposalVotingWindowStillOpen
    );
    service_governance_epoch(governance_maturity_epoch());
    assert_eq!(Governance::active_proposal_count(ASSET_A), 0);
    assert_eq!(
      Staking::governance_participation_coefficient(ASSET_A, &BOB),
      Some(FixedU128::from_rational(1u128, 12u128))
    );
    assert_eq!(
      Staking::governance_participation_coefficient(ASSET_A, &CHARLIE),
      Some(FixedU128::from_inner(0))
    );
    assert_eq!(
      Staking::governance_participation_coefficient(ASSET_A, &DAVE),
      Some(FixedU128::from_inner(0))
    );
  });
}

#[test]
fn runtime_governance_vote_resolution_rejects_below_turnout_threshold() {
  let mut ext = seeded_test_ext();
  ext.execute_with(|| {
    prepare_weighted_governance_asset_stakes(ASSET_A, &[(BOB, 10)]);
    submit_governance_proposal(ASSET_A, 102);
    jump_to_governance_epoch(governance_primary_open_epoch());
    cast_governance_vote(BOB, ASSET_A, 102, true);
    service_governance_epoch(governance_maturity_epoch());
    assert_eq!(Governance::active_proposal_count(ASSET_A), 0);
    assert_eq!(
      Staking::governance_participation_coefficient(ASSET_A, &BOB),
      Some(FixedU128::from_inner(0))
    );
    assert_eq!(Governance::active_proposal_count(ASSET_A), 0);
  });
}

#[test]
fn runtime_governance_batch_records_multiple_accounts_for_one_item() {
  let mut ext = seeded_test_ext();
  ext.execute_with(|| {
    record_winning_vote_batch(ASSET_A, 100, alloc::vec![BOB, CHARLIE]);
    assert_eq!(
      Staking::governance_participation_coefficient(ASSET_A, &BOB),
      Some(FixedU128::from_rational(1u128, 12u128))
    );
    assert_eq!(
      Staking::governance_participation_coefficient(ASSET_A, &CHARLIE),
      Some(FixedU128::from_rational(1u128, 12u128))
    );
    assert_eq!(Governance::expiry_bucket(4).len(), 2);
  });
}

#[test]
fn registering_staking_pool_creates_staked_receipt_asset_with_metadata() {
  let mut ext = seeded_test_ext();
  ext.execute_with(|| {
    const TYPE_STAKED: u32 = 0x5000_0000;
    assert_ok!(mint_tokens(ASSET_A, &ALICE, &BOB, 1_000));
    assert_ok!(Staking::register_staking_asset(
      RuntimeOrigin::root(),
      ASSET_A
    ));
    let staked_asset_id = Staking::staked_asset_id(ASSET_A).expect("staked asset id must resolve");
    assert_eq!(staked_asset_id, TYPE_STAKED | 1);
    assert!(<Assets as Inspect<_>>::asset_exists(staked_asset_id));
    assert_eq!(
      <Assets as MetadataInspect<_>>::name(staked_asset_id),
      format!("Staked Asset {}", ASSET_A).into_bytes()
    );
    assert_eq!(
      <Assets as MetadataInspect<_>>::symbol(staked_asset_id),
      format!("st{}", ASSET_A).into_bytes()
    );
    assert_eq!(<Assets as MetadataInspect<_>>::decimals(staked_asset_id), 0);
  });
}

#[test]
fn registering_native_staking_pool_creates_stntve_receipt_asset_with_metadata() {
  let mut ext = seeded_test_ext();
  ext.execute_with(|| {
    const TYPE_STAKED: u32 = 0x5000_0000;
    assert_ok!(create_test_asset(0, &ALICE));
    assert_ok!(Staking::register_staking_asset(RuntimeOrigin::root(), 0));
    assert!(<Assets as Inspect<_>>::asset_exists(TYPE_STAKED));
    assert_eq!(
      <Assets as MetadataInspect<_>>::name(TYPE_STAKED),
      b"Staked Native Token".to_vec()
    );
    assert_eq!(
      <Assets as MetadataInspect<_>>::symbol(TYPE_STAKED),
      b"stNTVE".to_vec()
    );
    assert_eq!(<Assets as MetadataInspect<_>>::decimals(TYPE_STAKED), 12);
  });
}

#[test]
fn registering_foreign_staking_pool_creates_dedicated_foreign_receipt_asset() {
  let mut ext = seeded_test_ext();
  ext.execute_with(|| {
    const TYPE_STAKED_FOREIGN: u32 = 0x6000_0000;
    assert_ok!(Assets::force_set_metadata(
      RuntimeOrigin::root(),
      ASSET_FOREIGN,
      b"Foreign Dollar".to_vec(),
      b"FUSD".to_vec(),
      12,
      false,
    ));
    assert_ok!(mint_tokens(ASSET_FOREIGN, &ALICE, &BOB, 1_000));
    assert_ok!(Staking::register_staking_asset(
      RuntimeOrigin::root(),
      ASSET_FOREIGN,
    ));
    let staked_asset_id =
      Staking::staked_asset_id(ASSET_FOREIGN).expect("staked asset id must resolve");
    assert_eq!(staked_asset_id, TYPE_STAKED_FOREIGN | 1);
    assert!(<Assets as Inspect<_>>::asset_exists(staked_asset_id));
    assert_eq!(
      <Assets as MetadataInspect<_>>::name(staked_asset_id),
      b"Staked Foreign Dollar".to_vec()
    );
    assert_eq!(
      <Assets as MetadataInspect<_>>::symbol(staked_asset_id),
      b"stFUSD".to_vec()
    );
    assert_ok!(Staking::stake(
      RuntimeOrigin::signed(BOB),
      ASSET_FOREIGN,
      400,
    ));
    assert_eq!(<Assets as Inspect<_>>::balance(staked_asset_id, &BOB), 400);
    assert_eq!(Staking::stake_value(ASSET_FOREIGN, &BOB), Some(400));
  });
}

#[test]
fn staking_pool_registers_and_stakes_local_asset() {
  let mut ext = seeded_test_ext();
  ext.execute_with(|| {
    assert_ok!(mint_tokens(ASSET_A, &ALICE, &BOB, 1_000));
    assert_ok!(Staking::register_staking_asset(
      RuntimeOrigin::root(),
      ASSET_A
    ));
    assert_ok!(Staking::stake(RuntimeOrigin::signed(BOB), ASSET_A, 400));
    let pool = Staking::pool(ASSET_A).expect("pool must exist");
    assert_eq!(pool.total_shares, 400);
    assert_eq!(pool.accounted_balance, 400);
    assert_eq!(Staking::stake_value(ASSET_A, &BOB), Some(400));
    System::assert_has_event(RuntimeEvent::Staking(pallet_staking::Event::Staked {
      asset_id: ASSET_A,
      account: BOB,
      amount_in: 400,
      minted_shares: 400,
    }));
  });
}

#[test]
fn transferred_staking_receipt_holder_can_exit_in_runtime() {
  let mut ext = seeded_test_ext();
  ext.execute_with(|| {
    assert_ok!(mint_tokens(ASSET_A, &ALICE, &BOB, 1_000));
    assert_ok!(Staking::register_staking_asset(
      RuntimeOrigin::root(),
      ASSET_A
    ));
    assert_ok!(Staking::stake(RuntimeOrigin::signed(BOB), ASSET_A, 400));
    let staked_asset_id = Staking::staked_asset_id(ASSET_A).expect("staked asset id must resolve");
    let before = <Assets as Inspect<_>>::balance(ASSET_A, &CHARLIE);
    assert_ok!(Assets::transfer(
      RuntimeOrigin::signed(BOB),
      staked_asset_id,
      CHARLIE.into(),
      150,
    ));
    assert_ok!(Staking::unstake(
      RuntimeOrigin::signed(CHARLIE),
      ASSET_A,
      150
    ));
    assert_eq!(
      <Assets as Inspect<_>>::balance(staked_asset_id, &CHARLIE),
      0
    );
    assert_eq!(
      <Assets as Inspect<_>>::balance(ASSET_A, &CHARLIE) - before,
      150
    );
  });
}

#[test]
fn stxxx_pair_pool_can_be_created_and_funded_without_special_protocol_role() {
  let mut ext = seeded_test_ext();
  ext.execute_with(|| {
    assert_ok!(mint_tokens(ASSET_A, &ALICE, &BOB, 1_000));
    assert_ok!(Staking::register_staking_asset(
      RuntimeOrigin::root(),
      ASSET_A
    ));
    assert_ok!(Staking::stake(RuntimeOrigin::signed(BOB), ASSET_A, 400));
    let staked_asset_id = Staking::staked_asset_id(ASSET_A).expect("staked asset id must resolve");
    let staked_asset = crate::configs::AssetKind::Local(staked_asset_id);
    let base_asset = crate::configs::AssetKind::Local(ASSET_A);
    let before_base = <Assets as Inspect<_>>::balance(ASSET_A, &BOB);
    let before_staked = <Assets as Inspect<_>>::balance(staked_asset_id, &BOB);
    assert_ok!(create_pool(
      RuntimeOrigin::signed(BOB),
      base_asset,
      staked_asset
    ));
    assert_ok!(add_liquidity(
      RuntimeOrigin::signed(BOB),
      base_asset,
      staked_asset,
      399,
      399,
      1,
      1,
      &BOB,
    ));
    assert_eq!(
      <Assets as Inspect<_>>::balance(ASSET_A, &BOB),
      before_base - 399
    );
    assert_eq!(
      <Assets as Inspect<_>>::balance(staked_asset_id, &BOB),
      before_staked - 399
    );
  });
}

#[test]
fn ntve_stntve_pool_direct_balanced_donation_increases_lp_value_without_minting_lp() {
  let mut ext = seeded_test_ext();
  ext.execute_with(|| {
    use polkadot_sdk::pallet_asset_conversion::PoolLocator;
    assert_ok!(create_test_asset(0, &ALICE));
    assert_ok!(mint_tokens(0, &ALICE, &BOB, 1_000));
    assert_ok!(Staking::register_staking_asset(RuntimeOrigin::root(), 0));
    assert_ok!(Staking::stake(RuntimeOrigin::signed(BOB), 0, 500));
    let staked_asset_id = Staking::staked_asset_id(0).expect("staked asset id must resolve");
    let base_asset = crate::configs::AssetKind::Local(0);
    let staked_asset = crate::configs::AssetKind::Local(staked_asset_id);
    assert_ok!(create_pool(
      RuntimeOrigin::signed(BOB),
      base_asset,
      staked_asset
    ));
    assert_ok!(add_liquidity(
      RuntimeOrigin::signed(BOB),
      base_asset,
      staked_asset,
      400,
      400,
      1,
      1,
      &BOB,
    ));
    let pool_id =
      <crate::Runtime as polkadot_sdk::pallet_asset_conversion::Config>::PoolLocator::pool_id(
        &base_asset,
        &staked_asset,
      )
      .expect("NTVE/stNTVE pool id must resolve");
    let pool_account =
      <crate::Runtime as polkadot_sdk::pallet_asset_conversion::Config>::PoolLocator::address(
        &pool_id,
      )
      .expect("NTVE/stNTVE pool account must resolve");
    let pool = polkadot_sdk::pallet_asset_conversion::Pools::<crate::Runtime>::get(&pool_id)
      .expect("NTVE/stNTVE pool must exist");
    let lp_supply_before =
      <crate::Runtime as polkadot_sdk::pallet_asset_conversion::Config>::PoolAssets::total_issuance(
        pool.lp_token,
      );
    assert_eq!(<Assets as Inspect<_>>::balance(0, &pool_account), 400);
    assert_eq!(
      <Assets as Inspect<_>>::balance(staked_asset_id, &pool_account),
      400
    );
    assert_noop!(
      crate::configs::AssetConversionAdapter::donate_balanced_liquidity(
        &BOB,
        base_asset,
        staked_asset,
        40,
        20,
        polkadot_sdk::sp_runtime::Perbill::from_percent(1),
      ),
      polkadot_sdk::sp_runtime::DispatchError::Other("DonationRatioExceeded")
    );
    assert_ok!(
      crate::configs::AssetConversionAdapter::donate_balanced_liquidity(
        &BOB,
        base_asset,
        staked_asset,
        40,
        40,
        polkadot_sdk::sp_runtime::Perbill::zero(),
      )
    );
    let lp_supply_after =
      <crate::Runtime as polkadot_sdk::pallet_asset_conversion::Config>::PoolAssets::total_issuance(
        pool.lp_token,
      );
    assert_eq!(lp_supply_after, lp_supply_before);
    assert_eq!(<Assets as Inspect<_>>::balance(0, &pool_account), 440);
    assert_eq!(
      <Assets as Inspect<_>>::balance(staked_asset_id, &pool_account),
      440
    );
    assert_ok!(mint_tokens(0, &ALICE, &BOB, 80));
    assert_ok!(
      crate::configs::AssetConversionAdapter::donate_native_staking_liquidity_from_ntve(
        &BOB,
        80,
        40,
        polkadot_sdk::sp_runtime::Perbill::zero(),
      ),
      (40, 40)
    );
    let lp_supply_after_acquisition =
      <crate::Runtime as polkadot_sdk::pallet_asset_conversion::Config>::PoolAssets::total_issuance(
        pool.lp_token,
      );
    assert_eq!(lp_supply_after_acquisition, lp_supply_before);
    assert_eq!(<Assets as Inspect<_>>::balance(0, &pool_account), 480);
    assert_eq!(
      <Assets as Inspect<_>>::balance(staked_asset_id, &pool_account),
      480
    );
  });
}

#[test]
#[cfg(not(feature = "runtime-benchmarks"))]
fn trusted_mode_rejects_new_collator_lp_nomination_without_custody_mutation() {
  let mut ext = seeded_test_ext();
  ext.execute_with(|| {
    use polkadot_sdk::pallet_asset_conversion::PoolLocator;
    polkadot_sdk::pallet_collator_selection::Invulnerables::<crate::Runtime>::put(
      polkadot_sdk::frame_support::BoundedVec::try_from(alloc::vec![ALICE])
        .expect("single invulnerable must fit"),
    );
    assert_ok!(create_test_asset(0, &ALICE));
    assert_ok!(mint_tokens(0, &ALICE, &BOB, 1_000));
    assert_ok!(Staking::register_staking_asset(RuntimeOrigin::root(), 0));
    assert_ok!(Staking::stake(RuntimeOrigin::signed(BOB), 0, 500));
    let staked_asset_id = Staking::staked_asset_id(0).expect("staked asset id must resolve");
    let base_asset = crate::configs::AssetKind::Local(0);
    let staked_asset = crate::configs::AssetKind::Local(staked_asset_id);
    assert_ok!(create_pool(
      RuntimeOrigin::signed(BOB),
      base_asset,
      staked_asset,
    ));
    assert_ok!(add_liquidity(
      RuntimeOrigin::signed(BOB),
      base_asset,
      staked_asset,
      400,
      400,
      1,
      1,
      &BOB,
    ));
    let pool_id =
      <crate::Runtime as polkadot_sdk::pallet_asset_conversion::Config>::PoolLocator::pool_id(
        &base_asset,
        &staked_asset,
      )
      .expect("NTVE/stNTVE pool id must resolve");
    let pool = polkadot_sdk::pallet_asset_conversion::Pools::<crate::Runtime>::get(&pool_id)
      .expect("NTVE/stNTVE pool must exist");
    let lock_account = Staking::native_lp_lock_account();
    let bob_lp_before = <Assets as Inspect<_>>::balance(pool.lp_token, &BOB);
    assert!(bob_lp_before >= 10);
    assert_noop!(
      Staking::lock_native_lp_for_collator(RuntimeOrigin::signed(BOB), pool.lp_token, 10, ALICE,),
      pallet_staking::Error::<crate::Runtime>::NativeSecurityModeInactive
    );
    assert_eq!(
      <Assets as Inspect<_>>::balance(pool.lp_token, &BOB),
      bob_lp_before
    );
    assert_eq!(
      <Assets as Inspect<_>>::balance(pool.lp_token, &lock_account),
      0
    );
    assert!(Staking::native_lp_lock(BOB, ALICE).is_none());
    assert_eq!(Staking::operator_native_lp_locked(ALICE), 0);
    assert_eq!(
      Staking::native_locked_lp_position(BOB).collator_locked_lp,
      0
    );
    assert!(matches!(
      Staking::native_security_view(),
      Ok(pallet_staking::NativeSecurityView::TrustedSet { .. })
    ));
  });
}

#[test]
fn runtime_native_staking_read_model_exposes_bounded_surfaces() {
  let mut ext = seeded_test_ext();
  ext.execute_with(|| {
    polkadot_sdk::pallet_collator_selection::Invulnerables::<crate::Runtime>::put(
      polkadot_sdk::frame_support::BoundedVec::try_from(alloc::vec![ALICE])
        .expect("single invulnerable must fit"),
    );
    assert_ok!(create_test_asset(0, &ALICE));
    assert_ok!(mint_tokens(0, &ALICE, &BOB, 1_000));
    assert_ok!(Staking::register_staking_asset(RuntimeOrigin::root(), 0));
    setup_native_staking_lp_nomination(BOB, ALICE, 20);
    let pool = Staking::native_staking_liquidity_pool().expect("pool read model must exist");
    assert_eq!(pool.native_asset_id, 0);
    assert_eq!(pool.staked_asset_id, Staking::staked_asset_id(0).unwrap());
    assert_eq!(pool.reserve_native, 400);
    assert_eq!(pool.reserve_staked, 400);
    assert_eq!(pool.lp_total_issuance, 400);
    assert_eq!(
      Staking::native_staking_exchange_rate(),
      Some(FixedU128::from_rational(1u128, 1u128))
    );
    let position = Staking::native_locked_lp_position(BOB);
    assert_eq!(position.total_locked_lp, 20);
    assert_eq!(position.collator_locked_lp, 20);
    assert_eq!(position.governance_locked_lp, 0);
    assert_eq!(position.conservative_native_value, Some(40));
    let collator_position = Staking::native_collator_lp_position(BOB, ALICE);
    assert_eq!(collator_position.lp_asset_id, Some(pool.lp_asset_id));
    assert_eq!(collator_position.locked_lp, 20);
    assert_eq!(collator_position.pending_unlock_lp, 0);
    assert_eq!(collator_position.pending_unlock_block, None);
    assert_eq!(collator_position.conservative_native_value, Some(40));
    assert_ok!(Staking::request_unlock_native_lp(
      RuntimeOrigin::signed(BOB),
      ALICE,
      5
    ));
    let unlock_block = System::block_number()
      .saturating_add(crate::configs::staking_config::NativeLpUnlockDelay::get());
    let collator_position = Staking::native_collator_lp_position(BOB, ALICE);
    assert_eq!(collator_position.locked_lp, 15);
    assert_eq!(collator_position.pending_unlock_lp, 5);
    assert_eq!(collator_position.pending_unlock_block, Some(unlock_block));
    assert_ok!(Staking::lock_native_lp_for_governance(
      RuntimeOrigin::signed(BOB),
      pool.lp_asset_id,
      10
    ));
    assert_ok!(Staking::request_unlock_native_lp_for_governance(
      RuntimeOrigin::signed(BOB),
      4
    ));
    assert_ok!(Staking::lock_native_asset_for_governance(
      RuntimeOrigin::signed(BOB),
      0,
      50
    ));
    assert_ok!(Staking::request_unlock_native_asset_for_governance(
      RuntimeOrigin::signed(BOB),
      0,
      20
    ));
    let governance_position = Staking::native_governance_custody_position(BOB, 0);
    assert_eq!(governance_position.lp_asset_id, Some(pool.lp_asset_id));
    assert_eq!(governance_position.governance_locked_lp, 6);
    assert_eq!(governance_position.pending_governance_lp_unlock, 4);
    assert_eq!(
      governance_position.pending_governance_lp_unlock_block,
      Some(unlock_block)
    );
    assert_eq!(governance_position.asset_id, 0);
    assert_eq!(governance_position.asset_locked, 30);
    assert_eq!(governance_position.pending_asset_unlock, 20);
    assert_eq!(
      governance_position.pending_asset_unlock_block,
      Some(unlock_block)
    );
  });
}

#[test]
fn external_inflow_sync_preserves_share_vault_yield_without_claim_state() {
  let mut ext = seeded_test_ext();
  ext.execute_with(|| {
    assert_ok!(mint_tokens(ASSET_A, &ALICE, &BOB, 1_000));
    assert_ok!(mint_tokens(ASSET_A, &ALICE, &CHARLIE, 1_000));
    assert_ok!(Staking::register_staking_asset(
      RuntimeOrigin::root(),
      ASSET_A
    ));
    assert_ok!(Staking::stake(RuntimeOrigin::signed(BOB), ASSET_A, 500));
    let pool_account = Staking::pool_account_for(ASSET_A);
    assert_ok!(Assets::transfer(
      RuntimeOrigin::signed(CHARLIE),
      ASSET_A,
      pool_account.clone().into(),
      500,
    ));
    assert_ok!(Staking::sync_pool(RuntimeOrigin::signed(DAVE), ASSET_A));
    let pool = Staking::pool(ASSET_A).expect("pool must exist");
    assert_eq!(pool.total_shares, 500);
    assert_eq!(pool.accounted_balance, 1_000);
    assert_eq!(Staking::stake_value(ASSET_A, &BOB), Some(1_000));
    assert_eq!(
      <Assets as Inspect<_>>::balance(ASSET_A, &pool_account),
      1_000
    );
  });
}

#[test]
#[cfg(not(feature = "runtime-benchmarks"))]
fn register_staking_asset_authenticates_prior_absence_of_pool_record() {
  use crate::pallet_assets::{Asset as AssetClass, Metadata};
  use pallet_staking::{LiveStakedAssetBaseAssets, Pools};
  use polkadot_sdk::{
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let mut ext = seeded_test_ext();
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let key = Pools::<crate::Runtime>::hashed_key_for(ASSET_A);
  let staked_id = Staking::staked_asset_id(ASSET_A).expect("staked asset id");
  let live_key = LiveStakedAssetBaseAssets::<crate::Runtime>::hashed_key_for(staked_id);
  let class_key = AssetClass::<crate::Runtime>::hashed_key_for(staked_id);
  let metadata_key = Metadata::<crate::Runtime>::hashed_key_for(staked_id);
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    assert_ok!(Staking::register_staking_asset(
      RuntimeOrigin::root(),
      ASSET_A
    ));
  });
  ext.execute_with(|| {
    assert!(Pools::<crate::Runtime>::contains_key(ASSET_A));
    assert_eq!(Staking::pool(ASSET_A).unwrap().accounted_balance, 0);
    assert_eq!(
      LiveStakedAssetBaseAssets::<crate::Runtime>::get(staked_id),
      Some(ASSET_A)
    );
    assert!(AssetClass::<crate::Runtime>::contains_key(staked_id));
    assert!(Metadata::<crate::Runtime>::contains_key(staked_id));
  });
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  let read = |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
  assert_eq!(read(&key).unwrap(), None);
  assert_eq!(read(&live_key).unwrap(), None);
  assert_eq!(read(&class_key).unwrap(), None);
  assert_eq!(read(&metadata_key).unwrap(), None);
}

#[test]
fn recover_unowned_pool_proves_original_pool_and_destination_asset_accounts() {
  use crate::pallet_assets::Account as AssetAccount;
  use codec::Encode;
  use pallet_staking::Pools;
  use polkadot_sdk::{
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let mut ext = seeded_test_ext();
  let (pool_account, old_pool, old_pool_account, old_dest_account, dest_before) =
    ext.execute_with(|| {
      assert_ok!(mint_tokens(ASSET_A, &ALICE, &CHARLIE, 1_000));
      let pool_account = Staking::pool_account_for(ASSET_A);
      assert_ok!(Assets::transfer(
        RuntimeOrigin::signed(CHARLIE),
        ASSET_A,
        pool_account.clone().into(),
        500,
      ));
      assert_ok!(Staking::register_staking_asset(
        RuntimeOrigin::root(),
        ASSET_A
      ));
      assert_eq!(
        Pools::<crate::Runtime>::get(ASSET_A)
          .expect("registered pool")
          .accounted_balance,
        500
      );
      let old_pool = Pools::<crate::Runtime>::get(ASSET_A)
        .expect("registered pool")
        .encode();
      let old_pool_account = AssetAccount::<crate::Runtime>::get(ASSET_A, &pool_account)
        .expect("pool asset account")
        .encode();
      let old_dest_account = AssetAccount::<crate::Runtime>::get(ASSET_A, &DAVE)
        .expect("destination asset account")
        .encode();
      let dest_before = <Assets as Inspect<_>>::balance(ASSET_A, &DAVE);
      (
        pool_account,
        old_pool,
        old_pool_account,
        old_dest_account,
        dest_before,
      )
    });
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let pool_key = Pools::<crate::Runtime>::hashed_key_for(ASSET_A);
  let pool_account_key = AssetAccount::<crate::Runtime>::hashed_key_for(ASSET_A, &pool_account);
  let dest_key = AssetAccount::<crate::Runtime>::hashed_key_for(ASSET_A, &DAVE);
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    assert_ok!(Staking::recover_unowned_pool(
      RuntimeOrigin::root(),
      ASSET_A,
      DAVE
    ));
  });
  ext.execute_with(|| {
    assert_eq!(Assets::balance(ASSET_A, &pool_account), 0);
    assert_eq!(Assets::balance(ASSET_A, &DAVE), dest_before + 500);
    assert_eq!(
      Pools::<crate::Runtime>::get(ASSET_A)
        .expect("pool remains")
        .accounted_balance,
      0
    );
  });
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  let read = |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
  assert_eq!(read(&pool_key).unwrap(), Some(old_pool));
  assert_eq!(read(&pool_account_key).unwrap(), Some(old_pool_account));
  assert_eq!(read(&dest_key).unwrap(), Some(old_dest_account));
}

#[test]
fn governance_can_recover_unowned_prefunded_runtime_pool() {
  let mut ext = seeded_test_ext();
  ext.execute_with(|| {
    assert_ok!(mint_tokens(ASSET_A, &ALICE, &CHARLIE, 1_000));
    assert_ok!(Staking::register_staking_asset(
      RuntimeOrigin::root(),
      ASSET_A
    ));
    let pool_account = Staking::pool_account_for(ASSET_A);
    assert_ok!(Assets::transfer(
      RuntimeOrigin::signed(CHARLIE),
      ASSET_A,
      pool_account.clone().into(),
      500,
    ));
    assert_noop!(
      Staking::stake(RuntimeOrigin::signed(BOB), ASSET_A, 100),
      pallet_staking::Error::<crate::Runtime>::PoolHasUnownedBalance
    );
    let beneficiary_before = <Assets as Inspect<_>>::balance(ASSET_A, &DAVE);
    assert_ok!(Staking::recover_unowned_pool(
      RuntimeOrigin::root(),
      ASSET_A,
      DAVE
    ));
    assert_eq!(<Assets as Inspect<_>>::balance(ASSET_A, &pool_account), 0);
    assert_eq!(
      <Assets as Inspect<_>>::balance(ASSET_A, &DAVE) - beneficiary_before,
      500
    );
    assert_eq!(
      Staking::pool(ASSET_A)
        .expect("pool must exist")
        .accounted_balance,
      0
    );
    System::assert_has_event(RuntimeEvent::Staking(
      pallet_staking::Event::UnownedPoolRecovered {
        asset_id: ASSET_A,
        beneficiary: DAVE,
        amount: 500,
      },
    ));
  });
}

#[test]
fn runtime_generic_stake_value_tracks_transferable_native_receipts() {
  let mut ext = seeded_test_ext();
  ext.execute_with(|| {
    use polkadot_sdk::frame_support::BoundedVec;
    polkadot_sdk::pallet_collator_selection::Invulnerables::<crate::Runtime>::put(
      BoundedVec::try_from(alloc::vec![ALICE]).expect("single invulnerable must fit"),
    );
    assert_ok!(create_test_asset(0, &ALICE));
    assert_ok!(mint_tokens(0, &ALICE, &BOB, 1_000));
    assert_ok!(mint_tokens(0, &ALICE, &CHARLIE, 1_000));
    assert_ok!(Staking::register_staking_asset(RuntimeOrigin::root(), 0));
    assert_ok!(Staking::stake(RuntimeOrigin::signed(BOB), 0, 400));
    assert_ok!(Staking::stake(RuntimeOrigin::signed(CHARLIE), 0, 300));
    let staked_asset_id = Staking::staked_asset_id(0).expect("staked asset id must resolve");
    assert_ok!(Assets::transfer(
      RuntimeOrigin::signed(CHARLIE),
      staked_asset_id,
      DAVE.into(),
      120,
    ));
    assert_eq!(Staking::stake_value(0, &BOB), Some(400));
    assert_eq!(Staking::stake_value(0, &CHARLIE), Some(180));
    assert_eq!(Staking::stake_value(0, &DAVE), Some(120));
  });
}

#[test]
fn runtime_stake_value_follows_receipt_transfer_for_local_asset() {
  let mut ext = seeded_test_ext();
  ext.execute_with(|| {
    assert_ok!(mint_tokens(ASSET_A, &ALICE, &BOB, 1_000));
    assert_ok!(Staking::register_staking_asset(
      RuntimeOrigin::root(),
      ASSET_A
    ));
    assert_ok!(Staking::stake(RuntimeOrigin::signed(BOB), ASSET_A, 400));
    let staked_asset_id = Staking::staked_asset_id(ASSET_A).expect("staked asset id must resolve");
    assert_ok!(Assets::transfer(
      RuntimeOrigin::signed(BOB),
      staked_asset_id,
      CHARLIE.into(),
      150,
    ));
    assert_eq!(Staking::stake_value(ASSET_A, &BOB), Some(250));
    assert_eq!(Staking::stake_value(ASSET_A, &CHARLIE), Some(150));
  });
}

#[test]
fn non_native_staking_is_ignored_by_native_security_queries() {
  let mut ext = seeded_test_ext();
  ext.execute_with(|| {
    use polkadot_sdk::frame_support::BoundedVec;
    polkadot_sdk::pallet_collator_selection::Invulnerables::<crate::Runtime>::put(
      BoundedVec::try_from(alloc::vec![ALICE]).expect("single invulnerable must fit"),
    );
    assert_ok!(create_test_asset(0, &ALICE));
    assert_ok!(mint_tokens(0, &ALICE, &BOB, 1_000));
    assert_ok!(Staking::register_staking_asset(RuntimeOrigin::root(), 0));
    assert_ok!(Staking::register_staking_asset(
      RuntimeOrigin::root(),
      ASSET_A
    ));
    assert_ok!(Staking::stake(RuntimeOrigin::signed(BOB), 0, 200));
    assert_ok!(Staking::stake(RuntimeOrigin::signed(CHARLIE), ASSET_A, 900));
    assert_eq!(Staking::stake_value(0, &CHARLIE), None);
  });
}

#[test]
fn stntve_transfer_no_longer_changes_session_ranking_after_lp_cutover() {
  let mut ext = seeded_test_ext();
  ext.execute_with(|| {
    use polkadot_sdk::frame_support::BoundedVec;
    use polkadot_sdk::pallet_collator_selection::CandidateInfo;

    polkadot_sdk::pallet_collator_selection::Invulnerables::<crate::Runtime>::put(
      BoundedVec::try_from(alloc::vec![ALICE, CHARLIE]).expect("invulnerables must fit"),
    );
    assert_ok!(create_test_asset(0, &ALICE));
    assert_ok!(mint_tokens(0, &ALICE, &BOB, 1_000));
    assert_ok!(mint_tokens(0, &ALICE, &EVE, 1_000));
    assert_ok!(Staking::register_staking_asset(RuntimeOrigin::root(), 0));
    assert_ok!(Staking::stake(RuntimeOrigin::signed(BOB), 0, 400));
    assert_ok!(Staking::stake(RuntimeOrigin::signed(EVE), 0, 300));
    let _ = Staking::on_idle(System::block_number(), Weight::MAX);
    let initial_ranked =
      crate::configs::DelegationWeightedCollatorSessionManager::rank_candidates(alloc::vec![
        CandidateInfo {
          who: ALICE,
          deposit: 10,
        },
        CandidateInfo {
          who: CHARLIE,
          deposit: 10,
        },
      ]);
    let initial_accounts = initial_ranked
      .into_iter()
      .map(|candidate| candidate.who)
      .collect::<alloc::vec::Vec<_>>();
    assert_eq!(initial_accounts, alloc::vec![ALICE, CHARLIE]);
    let staked_asset_id = Staking::staked_asset_id(0).expect("staked asset id must resolve");
    assert_ok!(Assets::transfer(
      RuntimeOrigin::signed(BOB),
      staked_asset_id,
      DAVE.into(),
      400,
    ));
    let _ = Staking::on_idle(System::block_number(), Weight::MAX);
    let refreshed_ranked =
      crate::configs::DelegationWeightedCollatorSessionManager::rank_candidates(alloc::vec![
        CandidateInfo {
          who: ALICE,
          deposit: 10,
        },
        CandidateInfo {
          who: CHARLIE,
          deposit: 10,
        },
      ]);
    let refreshed_accounts = refreshed_ranked
      .into_iter()
      .map(|candidate| candidate.who)
      .collect::<alloc::vec::Vec<_>>();
    assert_eq!(refreshed_accounts, alloc::vec![ALICE, CHARLIE]);
  });
}

#[test]
fn native_security_topology_rejects_duplicate_candidates_and_requires_backed_operator() {
  let mut ext = seeded_test_ext();
  ext.execute_with(|| {
    use polkadot_sdk::frame_support::BoundedVec;
    use polkadot_sdk::pallet_collator_selection::CandidateInfo;

    polkadot_sdk::pallet_collator_selection::CandidateList::<crate::Runtime>::put(
      BoundedVec::try_from(alloc::vec![
        CandidateInfo {
          who: ALICE,
          deposit: 10,
        },
        CandidateInfo {
          who: ALICE,
          deposit: 20,
        },
      ])
      .expect("duplicate candidate fixture must remain bounded"),
    );
    assert_eq!(
      crate::configs::DelegationWeightedCollatorSessionManager::native_security_topology_readiness(
      ),
      Some(pallet_staking::NativeSecurityReadiness::CandidateSetInconsistent),
    );

    polkadot_sdk::pallet_collator_selection::CandidateList::<crate::Runtime>::put(
      BoundedVec::try_from(alloc::vec![CandidateInfo {
        who: ALICE,
        deposit: 10,
      }])
      .expect("single candidate fixture must remain bounded"),
    );
    pallet_staking::NativeSecurityParticipants::<crate::Runtime>::put(
      BoundedVec::try_from(alloc::vec![BOB]).expect("single participant must fit"),
    );
    pallet_staking::NativeNominationOperators::<crate::Runtime>::insert(
      BOB,
      BoundedVec::try_from(alloc::vec![ALICE]).expect("single nomination must fit"),
    );
    assert_eq!(
      crate::configs::DelegationWeightedCollatorSessionManager::native_security_topology_readiness(
      ),
      Some(pallet_staking::NativeSecurityReadiness::EligibleOperatorSetEmpty),
      "candidate deposits cannot establish LP-backed operator eligibility",
    );
    pallet_staking::OperatorNativeLpLocked::<crate::Runtime>::insert(ALICE, 1);
    assert_eq!(
      crate::configs::DelegationWeightedCollatorSessionManager::native_security_topology_readiness(
      ),
      Some(pallet_staking::NativeSecurityReadiness::Ready),
    );
  });
}

#[test]
fn native_security_epoch_tracks_session_not_block_cadence() {
  let mut ext = seeded_test_ext();
  ext.execute_with(|| {
    System::set_block_number(42);
    polkadot_sdk::pallet_session::CurrentIndex::<crate::Runtime>::put(7);
    assert_eq!(Staking::current_security_epoch(), 7);

    System::set_block_number(99);
    assert_eq!(Staking::current_security_epoch(), 7);
    polkadot_sdk::pallet_session::CurrentIndex::<crate::Runtime>::put(8);
    assert_eq!(Staking::current_security_epoch(), 8);
  });
}

#[test]
fn security_epoch_identity_is_shared_by_runtime_planning_funding_and_claim_views() {
  use pallet_staking::SecurityEpochProvider;

  let mut ext = seeded_test_ext();
  ext.execute_with(|| {
    polkadot_sdk::pallet_session::CurrentIndex::<crate::Runtime>::put(7);
    let provider_epoch =
      <crate::configs::staking_config::RuntimeSecurityEpochProvider as SecurityEpochProvider>::current_security_epoch();
    assert_eq!(provider_epoch, 7);
    assert_eq!(Staking::current_security_epoch(), provider_epoch);

    let diagnostic = pallet_staking::NativeSecurityBoundaryDiagnostic {
      planned_epoch: provider_epoch,
      outcome: pallet_staking::NativeSecurityBoundaryOutcome::NotReady(
        pallet_staking::NativeSecurityReadiness::NativePoolMissing,
      ),
    };
    pallet_staking::LastNativeSecurityBoundaryDiagnostic::<crate::Runtime>::put(diagnostic);
    assert_eq!(
      Staking::last_native_security_boundary_diagnostic()
        .expect("bounded diagnostic exists")
        .planned_epoch,
      Staking::current_security_epoch(),
    );

    System::set_block_number(999);
    assert_eq!(Staking::current_security_epoch(), provider_epoch);
  });
}

#[test]
fn trusted_security_mode_session_boundary_settles_retained_reward_obligations() {
  use polkadot_sdk::frame_support::traits::Currency;
  use polkadot_sdk::pallet_session::SessionManager;

  let mut ext = seeded_test_ext();
  ext.execute_with(|| {
    let epoch = 0;
    pallet_staking::NativeSecurityEpochSnapshots::<crate::Runtime>::insert(
      epoch,
      pallet_staking::NativeSecurityEpochSnapshot {
        epoch,
        participants: Default::default(),
        eligible_operators: Default::default(),
        total_reward_weight: 1,
      },
    );
    pallet_staking::NativeSecurityRewardPots::<crate::Runtime>::insert(
      epoch,
      pallet_staking::NativeSecurityRewardPot {
        total_reward_weight: 1,
        credited: 10,
        claimed: 0,
        status: pallet_staking::NativeSecurityRewardPotStatus::Finalized,
      },
    );
    pallet_staking::NativeSecurityRewardLiability::<crate::Runtime>::put(10);
    let reward_account = Staking::native_security_reward_account();
    let _ = crate::Balances::deposit_creating(&reward_account, 10);
    let source = crate::configs::staking_config::SecurityRewardFundingSource::get();
    let source_before = crate::Balances::free_balance(&source);
    let boundary = crate::configs::staking_config::SecurityRewardClaimHorizon::get() + 1;
    polkadot_sdk::pallet_session::CurrentIndex::<crate::Runtime>::put(boundary);

    <crate::configs::DelegationWeightedCollatorSessionManager as SessionManager<
      crate::AccountId,
    >>::start_session(boundary);

    assert!(Staking::native_security_epoch_snapshot(epoch).is_none());
    assert!(Staking::native_security_reward_pot(epoch).is_none());
    assert_eq!(Staking::native_security_reward_liability(), 0);
    assert_eq!(crate::Balances::free_balance(source), source_before + 10);
  });
}

#[test]
#[cfg(not(feature = "runtime-benchmarks"))]
fn trusted_session_boundary_finalizes_open_state_and_removes_unactivated_planning() {
  use polkadot_sdk::pallet_session::SessionManager;

  let mut ext = seeded_test_ext();
  ext.execute_with(|| {
    let active_epoch = 0;
    let boundary = 1;
    let active = pallet_staking::NativeSecurityEpochSnapshot {
      epoch: active_epoch,
      participants: Default::default(),
      eligible_operators: Default::default(),
      total_reward_weight: 0,
    };
    pallet_staking::ActiveNativeSecurityEpochSnapshot::<crate::Runtime>::put(&active);
    pallet_staking::NativeSecurityEpochSnapshots::<crate::Runtime>::insert(active_epoch, active);
    pallet_staking::NativeSecurityRewardPots::<crate::Runtime>::insert(
      active_epoch,
      pallet_staking::NativeSecurityRewardPot {
        total_reward_weight: 0,
        credited: 0,
        claimed: 0,
        status: pallet_staking::NativeSecurityRewardPotStatus::Open,
      },
    );
    pallet_staking::NativeSecurityEpochSnapshots::<crate::Runtime>::insert(
      boundary,
      pallet_staking::NativeSecurityEpochSnapshot {
        epoch: boundary,
        participants: Default::default(),
        eligible_operators: Default::default(),
        total_reward_weight: 0,
      },
    );
    pallet_staking::NativeSecurityRewardPots::<crate::Runtime>::insert(
      boundary,
      pallet_staking::NativeSecurityRewardPot {
        total_reward_weight: 0,
        credited: 0,
        claimed: 0,
        status: pallet_staking::NativeSecurityRewardPotStatus::Planned,
      },
    );
    polkadot_sdk::pallet_session::CurrentIndex::<crate::Runtime>::put(boundary);
    let weight_before = System::block_weight();

    <crate::configs::DelegationWeightedCollatorSessionManager as SessionManager<
      crate::AccountId,
    >>::start_session(boundary);

    assert_eq!(System::block_weight(), weight_before);
    assert!(Staking::active_native_security_epoch_snapshot().is_none());
    assert_eq!(
      Staking::native_security_reward_pot(active_epoch)
        .expect("active obligation must remain claimable")
        .status,
      pallet_staking::NativeSecurityRewardPotStatus::Finalized
    );
    assert!(Staking::native_security_reward_pot(boundary).is_none());
  });
}

#[test]
fn failed_session_retention_cancels_the_plan_and_recovers_the_oldest_due_epoch() {
  use polkadot_sdk::frame_support::traits::Currency;
  use polkadot_sdk::pallet_session::SessionManager;

  let mut ext = seeded_test_ext();
  ext.execute_with(|| {
    let due_epoch = 0;
    let boundary = crate::configs::staking_config::SecurityRewardClaimHorizon::get() + 1;
    for (epoch, status, credited) in [
      (
        due_epoch,
        pallet_staking::NativeSecurityRewardPotStatus::Finalized,
        10,
      ),
      (
        boundary,
        pallet_staking::NativeSecurityRewardPotStatus::Planned,
        0,
      ),
    ] {
      pallet_staking::NativeSecurityEpochSnapshots::<crate::Runtime>::insert(
        epoch,
        pallet_staking::NativeSecurityEpochSnapshot {
          epoch,
          participants: Default::default(),
          eligible_operators: Default::default(),
          total_reward_weight: 1,
        },
      );
      pallet_staking::NativeSecurityRewardPots::<crate::Runtime>::insert(
        epoch,
        pallet_staking::NativeSecurityRewardPot {
          total_reward_weight: 1,
          credited,
          claimed: 0,
          status,
        },
      );
    }
    pallet_staking::NativeSecurityRewardLiability::<crate::Runtime>::put(10);
    polkadot_sdk::pallet_session::CurrentIndex::<crate::Runtime>::put(boundary);
    let weight_before = System::block_weight();
    <crate::configs::DelegationWeightedCollatorSessionManager as SessionManager<
      crate::AccountId,
    >>::start_session(boundary);
    assert_eq!(System::block_weight(), weight_before);
    assert!(Staking::native_security_reward_pot(due_epoch).is_some());
    assert!(Staking::native_security_reward_pot(boundary).is_none());

    let reward_account = Staking::native_security_reward_account();
    let _ = crate::Balances::deposit_creating(&reward_account, 10);
    let recovery_boundary = boundary + 1;
    polkadot_sdk::pallet_session::CurrentIndex::<crate::Runtime>::put(recovery_boundary);
    let recovery_weight = System::block_weight();
    <crate::configs::DelegationWeightedCollatorSessionManager as SessionManager<
      crate::AccountId,
    >>::start_session(recovery_boundary);
    assert_eq!(System::block_weight(), recovery_weight);
    assert!(Staking::native_security_reward_pot(due_epoch).is_none());
    assert_eq!(Staking::native_security_reward_liability(), 0);
  });
}

#[test]
#[cfg(not(feature = "runtime-benchmarks"))]
fn trusted_security_mode_ignores_candidates_and_reports_capabilities() {
  let mut ext = seeded_test_ext();
  ext.execute_with(|| {
    use polkadot_sdk::frame_support::BoundedVec;
    use polkadot_sdk::pallet_collator_selection::CandidateInfo;
    use polkadot_sdk::pallet_session::SessionManager;

    polkadot_sdk::pallet_collator_selection::Invulnerables::<crate::Runtime>::put(
      BoundedVec::try_from(alloc::vec![ALICE]).expect("single invulnerable must fit"),
    );
    polkadot_sdk::pallet_collator_selection::DesiredCandidates::<crate::Runtime>::put(1);
    polkadot_sdk::pallet_collator_selection::CandidateList::<crate::Runtime>::put(
      BoundedVec::try_from(alloc::vec![CandidateInfo {
        who: CHARLIE,
        deposit: 10,
      }])
      .expect("single candidate must fit"),
    );
    assert_eq!(
      Staking::native_security_mode(),
      pallet_staking::NativeSecurityMode::TrustedSet
    );
    let collators = <crate::configs::DelegationWeightedCollatorSessionManager as SessionManager<
      crate::AccountId,
    >>::new_session(0)
    .expect("session manager must return a collator set");
    assert_eq!(collators, alloc::vec![ALICE]);
    assert_eq!(Staking::last_native_security_boundary_diagnostic(), None);
    System::set_block_number(99);
    let _ = Staking::on_initialize(System::block_number());
    assert_eq!(
      Staking::last_native_security_boundary_diagnostic(),
      None,
      "ordinary block hooks cannot create session-bound diagnostics",
    );
  });
}

#[test]
fn session_manager_ranks_larger_candidate_set_by_backing_then_account() {
  let mut ext = seeded_test_ext();
  ext.execute_with(|| {
    use polkadot_sdk::frame_support::BoundedVec;
    use polkadot_sdk::pallet_collator_selection::CandidateInfo;

    let faythe = crate::AccountId::new([6u8; 32]);
    let grace = crate::AccountId::new([7u8; 32]);
    let heidi = crate::AccountId::new([8u8; 32]);

    polkadot_sdk::pallet_collator_selection::Invulnerables::<crate::Runtime>::put(
      BoundedVec::try_from(alloc::vec![ALICE, BOB, CHARLIE, DAVE, EVE, faythe.clone()])
        .expect("invulnerables must fit"),
    );
    assert_ok!(create_test_asset(0, &ALICE));
    assert_ok!(mint_tokens(0, &ALICE, &BOB, 1_000));
    assert_ok!(mint_tokens(0, &ALICE, &EVE, 1_000));
    assert_ok!(mint_tokens(0, &ALICE, &grace, 1_000));
    assert_ok!(mint_tokens(0, &ALICE, &heidi, 1_000));
    assert_ok!(Staking::register_staking_asset(RuntimeOrigin::root(), 0));
    assert_ok!(Staking::stake(RuntimeOrigin::signed(BOB), 0, 500));
    assert_ok!(Staking::stake(RuntimeOrigin::signed(EVE), 0, 500));
    assert_ok!(Staking::stake(RuntimeOrigin::signed(grace), 0, 300));
    assert_ok!(Staking::stake(RuntimeOrigin::signed(heidi), 0, 300));
    let _ = Staking::on_idle(System::block_number(), Weight::MAX);
    let ranked =
      crate::configs::DelegationWeightedCollatorSessionManager::rank_candidates(alloc::vec![
        CandidateInfo {
          who: faythe.clone(),
          deposit: 1,
        },
        CandidateInfo {
          who: EVE,
          deposit: 100,
        },
        CandidateInfo {
          who: DAVE,
          deposit: 10,
        },
        CandidateInfo {
          who: CHARLIE,
          deposit: 40,
        },
        CandidateInfo {
          who: BOB,
          deposit: 40,
        },
        CandidateInfo {
          who: ALICE,
          deposit: 20,
        },
      ]);
    let ranked_accounts = ranked
      .into_iter()
      .map(|candidate| candidate.who)
      .collect::<alloc::vec::Vec<_>>();
    assert_eq!(
      ranked_accounts,
      alloc::vec![ALICE, BOB, CHARLIE, DAVE, EVE, faythe]
    );
    let top_three = ranked_accounts
      .into_iter()
      .take(3)
      .collect::<alloc::vec::Vec<_>>();
    assert_eq!(top_three, alloc::vec![ALICE, BOB, CHARLIE]);
  });
}

#[test]
fn session_manager_top_n_boundary_prefers_account_order_on_equal_backing() {
  let mut ext = seeded_test_ext();
  ext.execute_with(|| {
    use polkadot_sdk::frame_support::BoundedVec;
    use polkadot_sdk::pallet_collator_selection::CandidateInfo;

    let faythe = crate::AccountId::new([6u8; 32]);
    let grace = crate::AccountId::new([7u8; 32]);
    let heidi = crate::AccountId::new([8u8; 32]);
    let ivan = crate::AccountId::new([9u8; 32]);

    polkadot_sdk::pallet_collator_selection::Invulnerables::<crate::Runtime>::put(
      BoundedVec::try_from(alloc::vec![ALICE, BOB, CHARLIE, DAVE]).expect("invulnerables must fit"),
    );
    assert_ok!(create_test_asset(0, &ALICE));
    assert_ok!(mint_tokens(0, &ALICE, &faythe, 1_000));
    assert_ok!(mint_tokens(0, &ALICE, &grace, 1_000));
    assert_ok!(mint_tokens(0, &ALICE, &heidi, 1_000));
    assert_ok!(mint_tokens(0, &ALICE, &ivan, 1_000));
    assert_ok!(Staking::register_staking_asset(RuntimeOrigin::root(), 0));
    assert_ok!(Staking::stake(RuntimeOrigin::signed(faythe), 0, 200));
    assert_ok!(Staking::stake(RuntimeOrigin::signed(grace), 0, 200));
    assert_ok!(Staking::stake(RuntimeOrigin::signed(heidi), 0, 200));
    assert_ok!(Staking::stake(RuntimeOrigin::signed(ivan), 0, 200));
    let _ = Staking::on_idle(System::block_number(), Weight::MAX);
    let ranked =
      crate::configs::DelegationWeightedCollatorSessionManager::rank_candidates(alloc::vec![
        CandidateInfo {
          who: DAVE,
          deposit: 10,
        },
        CandidateInfo {
          who: CHARLIE,
          deposit: 10,
        },
        CandidateInfo {
          who: BOB,
          deposit: 10,
        },
        CandidateInfo {
          who: ALICE,
          deposit: 10,
        },
      ]);
    let ranked_accounts = ranked
      .into_iter()
      .map(|candidate| candidate.who)
      .collect::<alloc::vec::Vec<_>>();
    assert_eq!(ranked_accounts, alloc::vec![ALICE, BOB, CHARLIE, DAVE]);
    let top_two = ranked_accounts
      .into_iter()
      .take(2)
      .collect::<alloc::vec::Vec<_>>();
    assert_eq!(top_two, alloc::vec![ALICE, BOB]);
  });
}

#[test]
fn ranking_probe_stays_candidate_bound_with_many_stntve_holders() {
  let mut ext = seeded_test_ext();
  ext.execute_with(|| {
    use polkadot_sdk::frame_support::BoundedVec;
    use polkadot_sdk::pallet_collator_selection::CandidateInfo;

    polkadot_sdk::pallet_collator_selection::Invulnerables::<crate::Runtime>::put(
      BoundedVec::try_from(alloc::vec![ALICE, BOB, CHARLIE]).expect("invulnerables must fit"),
    );
    assert_ok!(create_test_asset(0, &ALICE));
    assert_ok!(Staking::register_staking_asset(RuntimeOrigin::root(), 0));
    for seed in 6u8..30u8 {
      let delegator = crate::AccountId::new([seed; 32]);
      assert_ok!(mint_tokens(0, &ALICE, &delegator, 101));
      assert_ok!(Staking::stake(RuntimeOrigin::signed(delegator), 0, 100));
    }
    let _ = Staking::on_idle(System::block_number(), Weight::MAX);
    crate::configs::DelegationWeightedCollatorSessionManager::reset_ranking_backing_lookup_probe();
    let ranked =
      crate::configs::DelegationWeightedCollatorSessionManager::rank_candidates(alloc::vec![
        CandidateInfo {
          who: ALICE,
          deposit: 10,
        },
        CandidateInfo {
          who: BOB,
          deposit: 10,
        },
        CandidateInfo {
          who: CHARLIE,
          deposit: 10,
        },
      ]);
    let ranked_accounts = ranked
      .into_iter()
      .map(|candidate| candidate.who)
      .collect::<alloc::vec::Vec<_>>();
    assert_eq!(ranked_accounts.len(), 3);
    assert_eq!(
      crate::configs::DelegationWeightedCollatorSessionManager::ranking_backing_lookup_probe_count(
      ),
      3,
      "ranking should perform one backing lookup per candidate, not per unrelated stNTVE holder",
    );
  });
}

#[test]
fn session_manager_never_uses_candidate_deposit_as_security_backing() {
  let mut ext = seeded_test_ext();
  ext.execute_with(|| {
    use polkadot_sdk::frame_support::BoundedVec;
    use polkadot_sdk::pallet_collator_selection::CandidateInfo;

    polkadot_sdk::pallet_collator_selection::Invulnerables::<crate::Runtime>::put(
      BoundedVec::try_from(alloc::vec![ALICE, BOB, CHARLIE, DAVE]).expect("invulnerables must fit"),
    );
    assert_ok!(create_test_asset(0, &ALICE));
    assert_ok!(mint_tokens(0, &ALICE, &BOB, 1_000));
    assert_ok!(mint_tokens(0, &ALICE, &EVE, 1_000));
    assert_ok!(Staking::register_staking_asset(RuntimeOrigin::root(), 0));
    assert_ok!(Staking::stake(RuntimeOrigin::signed(BOB), 0, 400));
    assert_ok!(Staking::stake(RuntimeOrigin::signed(EVE), 0, 400));
    let _ = Staking::on_idle(System::block_number(), Weight::MAX);
    let ranked =
      crate::configs::DelegationWeightedCollatorSessionManager::rank_candidates(alloc::vec![
        CandidateInfo {
          who: DAVE,
          deposit: 30,
        },
        CandidateInfo {
          who: CHARLIE,
          deposit: 50,
        },
        CandidateInfo {
          who: BOB,
          deposit: 30,
        },
        CandidateInfo {
          who: ALICE,
          deposit: 30,
        },
      ]);
    let ranked_accounts = ranked
      .into_iter()
      .map(|candidate| candidate.who)
      .collect::<alloc::vec::Vec<_>>();
    assert_eq!(ranked_accounts, alloc::vec![ALICE, BOB, CHARLIE, DAVE]);
  });
}
