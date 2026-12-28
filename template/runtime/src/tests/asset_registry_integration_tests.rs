use crate::tests::common::{ALICE, new_test_ext};
use crate::{AssetRegistry, Assets, RuntimeOrigin, Staking};
use polkadot_sdk::frame_support::traits::fungibles::Inspect;
use polkadot_sdk::frame_support::{assert_noop, assert_ok};
use polkadot_sdk::pallet_assets;
use polkadot_sdk::staging_xcm as xcm;
use primitives::assets::{CurrencyMetadata, TYPE_FOREIGN};
use std::sync::Arc;
use xcm::latest::{Junction::Parachain, Junctions, Location};

#[cfg(not(feature = "runtime-benchmarks"))]
pub mod guard;

fn sample_location(para_id: u32) -> Location {
  Location::new(1, Junctions::X1(Arc::new([Parachain(para_id)])))
}

fn sample_metadata() -> CurrencyMetadata {
  CurrencyMetadata {
    name: b"Foreign Token".to_vec(),
    symbol: b"FRGN".to_vec(),
    decimals: 12,
  }
}

#[cfg(not(feature = "runtime-benchmarks"))]
pub(super) fn assert_demo_collateral() {
  let demo = 0xF000_0001;
  assert_eq!(AssetRegistry::asset_to_location(demo), None);
  assert_eq!(Assets::total_issuance(demo), 1u128 << 60);
  let alice = polkadot_sdk::sp_keyring::Sr25519Keyring::Alice.to_account_id();
  assert_eq!(Assets::balance(demo, &alice), 1u128 << 60);
  let curve = crate::TokenMintingCurve::get_curve(primitives::AssetKind::Native).unwrap();
  assert_eq!(curve.foreign_asset, primitives::AssetKind::Foreign(demo));
  assert_eq!(
    (curve.initial_price, curve.slope),
    (1_000_000_000_000, 1_000_000)
  );
}

#[cfg(not(feature = "runtime-benchmarks"))]
pub(super) fn assert_preset_assets(preset: &str) -> u32 {
  use crate::Runtime;
  use polkadot_sdk::frame_support::traits::Get;

  let parent = Location::parent();
  let id = AssetRegistry::location_to_asset(parent.clone())
    .unwrap_or_else(|| panic!("{preset} must register Parent before first queue service"));
  assert_eq!(id, 0xFC77_8080);
  assert_eq!(AssetRegistry::asset_to_location(id), Some(parent));
  assert_eq!(AssetRegistry::location_to_asset(Location::here()), None);
  let owner = crate::configs::assets_config::AssetRegistryAccount::get();
  let class = pallet_assets::Asset::<Runtime>::get(id).unwrap();
  assert_eq!(class.status, pallet_assets::AssetStatus::Live);
  assert_eq!((class.supply, class.accounts, class.min_balance), (0, 0, 1));
  assert!(class.is_sufficient);
  for role in [class.owner, class.issuer, class.admin, class.freezer] {
    assert_eq!(role, owner);
  }
  let metadata = pallet_assets::Metadata::<Runtime>::get(id);
  assert_eq!(metadata.name.as_slice(), b"Relay Reserve");
  assert_eq!(metadata.symbol.as_slice(), b"RLY");
  assert_eq!(metadata.decimals, 12);
  assert_demo_collateral();
  id
}

// Use the actual named presets, not new_test_ext or a hand-registered relay class.
#[cfg(not(feature = "runtime-benchmarks"))]
#[test]
fn named_presets_deliver_first_parent_reserve_without_registration() {
  use crate::{AccountId, MessageQueue, RuntimeCall, RuntimeEvent, System};
  use codec::Encode;
  use polkadot_sdk::{
    cumulus_primitives_core::AggregateMessageOrigin,
    frame_support::traits::{EnqueueMessage, QueueFootprintQuery, ServiceQueues},
    pallet_message_queue::Event as QueueEvent,
    sp_io::{TestExternalities, hashing::blake2_256},
  };
  use xcm::{
    VersionedAssets, VersionedXcm,
    latest::prelude::{
      AccountId32, AllCounted, DepositAsset, ReserveAssetDeposited, Unlimited, UnpaidExecution, Xcm,
    },
  };

  let parent = Location::parent();
  let recipient = AccountId::new([77; 32]);
  let reserve = xcm::latest::Assets::from((parent.clone(), 1u128));
  let ticket = blake2_256(&(parent.clone(), VersionedAssets::from(reserve.clone())).encode());
  let payload = VersionedXcm::<RuntimeCall>::from(Xcm(vec![
    UnpaidExecution {
      weight_limit: Unlimited,
      check_origin: Some(parent.clone()),
    },
    ReserveAssetDeposited(reserve),
    DepositAsset {
      assets: AllCounted(1).into(),
      beneficiary: Location::new(
        0,
        [AccountId32 {
          network: None,
          id: recipient.clone().into(),
        }],
      ),
    },
  ]))
  .encode();
  for preset in crate::genesis_config_presets::preset_names() {
    let storage = super::production_block_replay::preset_genesis_storage(&[], &preset);
    TestExternalities::new(storage).execute_with(|| {
      let id = assert_preset_assets(&preset);
      assert!(!System::account_exists(&recipient));
      System::set_block_number(1);
      let origin = AggregateMessageOrigin::Parent;
      MessageQueue::enqueue_message(payload.as_slice().try_into().unwrap(), origin.clone());
      for _ in 0..2 {
        MessageQueue::service_queues(crate::configs::MessageQueueServiceWeight::get());
        assert_eq!(MessageQueue::footprint(origin.clone()), Default::default());
        assert_eq!(Assets::total_issuance(id), 1);
        assert_eq!(Assets::balance(id, &recipient), 1);
        assert_eq!(System::account(&recipient).sufficients, 1);
        assert_eq!(crate::PolkadotXcm::asset_trap(&ticket.into()), 0);
      }
      assert_eq!(
        System::events()
          .iter()
          .filter(|r| matches!(
            &r.event,
            RuntimeEvent::MessageQueue(QueueEvent::Processed {
              origin: AggregateMessageOrigin::Parent,
              success: true,
              ..
            })
          ))
          .count(),
        1
      );
      assert_demo_collateral();
    });
  }
}

#[cfg(not(feature = "runtime-benchmarks"))]
#[test]
fn named_presets_trap_parent_payment_instead_of_spending_it_as_native() {
  use crate::{Balances, MessageQueue, RuntimeCall, RuntimeEvent, System};
  use codec::Encode;
  use polkadot_sdk::{
    cumulus_primitives_core::AggregateMessageOrigin,
    frame_support::traits::{EnqueueMessage, QueueFootprintQuery, ServiceQueues},
    pallet_xcm::Event as XcmEvent,
    sp_io::{TestExternalities, hashing::blake2_256},
  };
  use xcm::{
    VersionedAssets, VersionedXcm,
    latest::prelude::{BuyExecution, ClearOrigin, ReserveAssetDeposited, Unlimited, Xcm, XcmError},
  };

  let parent = Location::parent();
  let amount = crate::UNIT;
  let reserve = xcm::latest::Assets::from((parent.clone(), amount));
  let ticket = blake2_256(&(parent.clone(), VersionedAssets::from(reserve.clone())).encode());
  let payload = VersionedXcm::<RuntimeCall>::from(Xcm(vec![
    ReserveAssetDeposited(reserve),
    ClearOrigin,
    BuyExecution {
      fees: (parent.clone(), amount).into(),
      weight_limit: Unlimited,
    },
  ]))
  .encode();
  for preset in crate::genesis_config_presets::preset_names() {
    let storage = super::production_block_replay::preset_genesis_storage(&[], &preset);
    TestExternalities::new(storage).execute_with(|| {
      let id = AssetRegistry::location_to_asset(parent.clone()).unwrap();
      let native = Balances::total_issuance();
      System::set_block_number(1);
      let origin = AggregateMessageOrigin::Parent;
      MessageQueue::enqueue_message(payload.as_slice().try_into().unwrap(), origin.clone());
      MessageQueue::service_queues(crate::configs::MessageQueueServiceWeight::get());
      assert_eq!(MessageQueue::footprint(origin), Default::default());
      assert!(System::events().iter().any(|r| matches!(
        &r.event,
        RuntimeEvent::PolkadotXcm(XcmEvent::ProcessXcmError {
          origin, error: XcmError::TooExpensive, ..
        }) if origin == &parent
      )));
      assert_eq!(crate::PolkadotXcm::asset_trap(&ticket.into()), 1);
      assert_eq!(Assets::total_issuance(id), amount);
      assert_eq!(Balances::total_issuance(), native);
    });
  }
}

#[test]
fn register_foreign_asset_creates_mapping_and_metadata() {
  new_test_ext().execute_with(|| {
    let location = sample_location(1000);
    let metadata = sample_metadata();

    assert_ok!(AssetRegistry::register_foreign_asset(
      RuntimeOrigin::root(),
      location.clone(),
      metadata.clone(),
      1,
      true
    ));

    let stored_id = AssetRegistry::location_to_asset(location.clone()).expect("id stored");
    assert_eq!(
      AssetRegistry::asset_to_location(stored_id),
      Some(location.clone())
    );
    assert!(Assets::asset_exists(stored_id));
    let stored_metadata = pallet_assets::Metadata::<crate::Runtime>::get(stored_id);
    assert_eq!(stored_metadata.name, metadata.name);
    assert_eq!(stored_metadata.symbol, metadata.symbol);
    assert_eq!(stored_metadata.decimals, metadata.decimals);
    #[cfg(feature = "try-runtime")]
    crate::tests::common::assert_subsystem_reconciliation(crate::System::block_number());
  });
}

#[test]
fn register_foreign_asset_does_not_auto_create_staking_pool() {
  new_test_ext().execute_with(|| {
    let location = sample_location(1500);
    let metadata = sample_metadata();

    assert_ok!(AssetRegistry::register_foreign_asset(
      RuntimeOrigin::root(),
      location.clone(),
      metadata,
      1,
      true
    ));

    let stored_id = AssetRegistry::location_to_asset(location).expect("id stored");
    assert_eq!(Staking::pool(stored_id), None);
    assert_ok!(Staking::register_staking_asset(
      RuntimeOrigin::root(),
      stored_id,
    ));
    assert!(Staking::pool(stored_id).is_some());
  });
}

#[test]
#[cfg(not(feature = "runtime-benchmarks"))]
fn register_foreign_asset_with_id_authenticates_prior_mapping_absence() {
  use crate::Runtime;
  use pallet_asset_registry::{
    ForeignAssetLocationByAssetId as Reverse, ForeignAssetMapping as Forward,
  };
  use polkadot_sdk::{
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let location = sample_location(4002);
  let asset_id = TYPE_FOREIGN | 44;
  let mut ext = new_test_ext();
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let forward_key = Forward::<Runtime>::hashed_key_for(&location);
  let reverse_key = Reverse::<Runtime>::hashed_key_for(asset_id);
  let class_key = pallet_assets::Asset::<Runtime>::hashed_key_for(asset_id);
  let metadata_key = pallet_assets::Metadata::<Runtime>::hashed_key_for(asset_id);
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    assert_ok!(AssetRegistry::register_foreign_asset_with_id(
      RuntimeOrigin::root(),
      location.clone(),
      asset_id,
      sample_metadata(),
      1,
      true
    ));
  });
  ext.execute_with(|| {
    assert_eq!(Forward::<Runtime>::get(&location), Some(asset_id));
    assert_eq!(Reverse::<Runtime>::get(asset_id), Some(location.clone()));
    assert!(Assets::asset_exists(asset_id));
    assert!(pallet_assets::Metadata::<Runtime>::contains_key(asset_id));
  });
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  let read = |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
  assert_eq!(read(&forward_key).unwrap(), None);
  assert_eq!(read(&reverse_key).unwrap(), None);
  assert_eq!(read(&class_key).unwrap(), None);
  assert_eq!(read(&metadata_key).unwrap(), None);
}

#[test]
#[cfg(not(feature = "runtime-benchmarks"))]
fn register_foreign_asset_auto_id_authenticates_prior_mapping_class_and_metadata_absence() {
  use crate::Runtime;
  use pallet_asset_registry::{
    ForeignAssetLocationByAssetId as Reverse, ForeignAssetMapping as Forward,
  };
  use polkadot_sdk::{
    sp_core::{Blake2Hasher, H256},
    sp_runtime::traits::Convert,
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let location = sample_location(4003);
  let asset_id =
    <Runtime as pallet_asset_registry::Config>::AssetIdGenerator::convert(location.clone());
  let mut ext = new_test_ext();
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let forward_key = Forward::<Runtime>::hashed_key_for(&location);
  let reverse_key = Reverse::<Runtime>::hashed_key_for(asset_id);
  let class_key = pallet_assets::Asset::<Runtime>::hashed_key_for(asset_id);
  let metadata_key = pallet_assets::Metadata::<Runtime>::hashed_key_for(asset_id);
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    assert_ok!(AssetRegistry::register_foreign_asset(
      RuntimeOrigin::root(),
      location.clone(),
      sample_metadata(),
      1,
      true
    ));
  });
  ext.execute_with(|| {
    assert_eq!(Forward::<Runtime>::get(&location), Some(asset_id));
    assert_eq!(Reverse::<Runtime>::get(asset_id), Some(location.clone()));
    assert!(Assets::asset_exists(asset_id));
    assert!(pallet_assets::Metadata::<Runtime>::contains_key(asset_id));
  });
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  let read = |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
  assert_eq!(read(&forward_key).unwrap(), None);
  assert_eq!(read(&reverse_key).unwrap(), None);
  assert_eq!(read(&class_key).unwrap(), None);
  assert_eq!(read(&metadata_key).unwrap(), None);
}

#[test]
fn register_foreign_asset_with_id_respects_mask_and_collision() {
  new_test_ext().execute_with(|| {
    let location = sample_location(2000);
    let asset_id = TYPE_FOREIGN | 123;
    let metadata = sample_metadata();

    assert_ok!(AssetRegistry::register_foreign_asset_with_id(
      RuntimeOrigin::root(),
      location.clone(),
      asset_id,
      metadata,
      1,
      true
    ));
    assert_eq!(AssetRegistry::location_to_asset(location), Some(asset_id));
    assert!(Assets::asset_exists(asset_id));
  });

  new_test_ext().execute_with(|| {
    let asset_id = TYPE_FOREIGN | 123;
    assert_ok!(Assets::force_create(
      RuntimeOrigin::root(),
      asset_id,
      ALICE.into(),
      true,
      1
    ));

    let res = AssetRegistry::register_foreign_asset_with_id(
      RuntimeOrigin::root(),
      sample_location(2001),
      asset_id,
      sample_metadata(),
      1,
      true,
    );
    assert_noop!(
      res,
      pallet_asset_registry::Error::<crate::Runtime>::AssetIdCollision
    );
  });
}

#[test]
fn register_foreign_asset_with_id_rejects_bad_mask() {
  new_test_ext().execute_with(|| {
    let bad_id = 0x2000_0007; // Non-foreign namespace
    let res = AssetRegistry::register_foreign_asset_with_id(
      RuntimeOrigin::root(),
      sample_location(3000),
      bad_id,
      sample_metadata(),
      1,
      true,
    );
    assert_noop!(
      res,
      pallet_asset_registry::Error::<crate::Runtime>::InvalidAssetIdMask
    );
  });
}

#[test]
#[cfg(not(feature = "runtime-benchmarks"))]
fn link_existing_asset_authenticates_prior_absence_of_both_mappings() {
  use crate::Runtime;
  use codec::Encode;
  use pallet_asset_registry::{
    ForeignAssetLocationByAssetId as Reverse, ForeignAssetMapping as Forward,
  };
  use polkadot_sdk::{
    sp_core::Blake2Hasher,
    sp_state_machine::{Backend, create_proof_check_backend},
    sp_trie::recorder::Recorder,
  };
  let location = sample_location(4001);
  let asset_id = TYPE_FOREIGN | 43;
  let mut ext = new_test_ext();
  ext.execute_with(|| {
    assert_ok!(Assets::force_create(
      RuntimeOrigin::root(),
      asset_id,
      ALICE.into(),
      true,
      1
    ));
  });
  ext.commit_all().unwrap();
  let root = *ext.backend.root();
  let class_key = pallet_assets::Asset::<Runtime>::hashed_key_for(asset_id);
  // The old existence check and typed link each read one class key, but not the same witness.
  let presence = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(presence.clone(), || assert!(Assets::asset_exists(asset_id)));
  let sparse =
    create_proof_check_backend::<Blake2Hasher>(root, presence.to_storage_proof()).unwrap();
  let hash = ext.backend.storage_hash(&class_key).unwrap().unwrap();
  assert_eq!(sparse.storage_hash(&class_key).unwrap(), Some(hash));
  assert!(sparse.storage(&class_key).is_err());

  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    assert_ok!(AssetRegistry::link_existing_asset(
      RuntimeOrigin::root(),
      location.clone(),
      asset_id
    ));
  });
  let class = ext.execute_with(|| {
    assert_eq!(Forward::<Runtime>::get(&location), Some(asset_id));
    assert_eq!(Reverse::<Runtime>::get(asset_id), Some(location.clone()));
    assert!(!pallet_assets::Metadata::<Runtime>::contains_key(asset_id));
    let class = pallet_assets::Asset::<Runtime>::get(asset_id).unwrap();
    assert_eq!(class.status, pallet_assets::AssetStatus::Live);
    class.encode()
  });
  let link = create_proof_check_backend::<Blake2Hasher>(root, recorder.to_storage_proof()).unwrap();
  assert_eq!(class.len(), 190);
  assert_eq!(link.storage(&class_key).unwrap(), Some(class));
  let forward_key = Forward::<Runtime>::hashed_key_for(&location);
  let reverse_key = Reverse::<Runtime>::hashed_key_for(asset_id);
  assert_eq!(link.storage(&forward_key).unwrap(), None);
  assert_eq!(link.storage(&reverse_key).unwrap(), None);
}

#[cfg(feature = "runtime-benchmarks")]
const LINK_REFUSAL: &str = "link_destroying_asset_refusal";

#[cfg(feature = "runtime-benchmarks")]
fn check_link_body(row: &polkadot_sdk::frame_benchmarking::BenchmarkResult, success: bool) {
  use polkadot_sdk::frame_support::storage::storage_prefix;
  assert!(row.proof_size > 0);
  assert_eq!(
    [row.reads, row.repeat_reads, row.writes, row.repeat_writes],
    if success { [4, 0, 2, 0] } else { [2, 0, 0, 0] }
  );
  assert_eq!(row.keys.len(), if success { 4 } else { 2 });
  let check = |pallet: &[u8], item: &[u8], writes| {
    let prefix = storage_prefix(pallet, item).to_vec();
    assert!(row.keys.contains(&(prefix, 1, writes, false)));
  };
  check(b"Assets", b"Asset", 0);
  check(b"AssetRegistry", b"ForeignAssetMapping", u32::from(success));
  if success {
    check(b"Assets", b"Metadata", 0);
    check(b"AssetRegistry", b"ForeignAssetLocationByAssetId", 1);
  }
}

#[cfg(feature = "runtime-benchmarks")]
#[test]
fn link_existing_asset_benchmark_refuses_destroying_before_reverse_lookup() {
  use polkadot_sdk::frame_benchmarking::Benchmarking;
  for extra in [false, true] {
    let list = <AssetRegistry as Benchmarking>::benchmarks(extra);
    assert_eq!(
      list.iter().any(|b| b.name == LINK_REFUSAL.as_bytes()),
      extra
    );
  }
  for verify in [false, true] {
    super::common::with_benchmarking_host(
      super::common::benchmarking_storage(new_test_ext()),
      |_| {
        let rows = <AssetRegistry as Benchmarking>::run_benchmark(
          LINK_REFUSAL.as_bytes(),
          &[],
          &[],
          verify,
          1,
        )
        .unwrap();
        assert_eq!(rows.len(), 1);
        if !verify {
          check_link_body(&rows[0], false);
        }
      },
    );
  }
}

#[cfg(all(
  feature = "runtime-benchmarks",
  not(feature = "benchmark-authority-scaffolding")
))]
#[test]
#[ignore = "Requires an ordinary benchmark Wasm and SHA-256; no timing evidence"]
fn link_existing_asset_matches_native_and_wasm_apis() {
  use super::common::benchmark_wasm::BenchmarkWasm;
  use polkadot_sdk::sp_genesis_builder::DEV_RUNTIME_PRESET;

  let guest = BenchmarkWasm::load("DEOS_BENCHMARK_WASM");
  let parent =
    super::production_block_replay::preset_genesis_storage(&[], &DEV_RUNTIME_PRESET.into());
  let pallet = b"pallet_asset_registry";
  let instance = b"AssetRegistry";
  let regular = "link_existing_asset";
  guest.check_inventory::<AssetRegistry>(&parent, pallet, instance, &[regular], &[LINK_REFUSAL]);
  for (name, success) in [(regular, true), (LINK_REFUSAL, false)] {
    guest.check_componentless(&parent, pallet, instance, name, |verify, row| {
      if !verify {
        check_link_body(row, success);
      }
    });
  }
  println!(
    "REGISTRY_LINK_WASM_CONFORMANCE sha256={} cases=2 verify_modes=2 timings_discarded=true",
    guest.sha256()
  );
}

#[test]
fn link_existing_asset_works() {
  new_test_ext().execute_with(|| {
    let location = sample_location(4000);
    let asset_id = TYPE_FOREIGN | 42;

    assert_ok!(Assets::force_create(
      RuntimeOrigin::root(),
      asset_id,
      ALICE.into(),
      true,
      1
    ));

    assert_ok!(AssetRegistry::link_existing_asset(
      RuntimeOrigin::root(),
      location.clone(),
      asset_id
    ));

    assert_eq!(
      AssetRegistry::location_to_asset(location.clone()),
      Some(asset_id)
    );
    assert_eq!(
      AssetRegistry::asset_to_location(asset_id),
      Some(location.clone())
    );
    assert!(Assets::asset_exists(asset_id));
    assert!(!pallet_assets::Metadata::<crate::Runtime>::contains_key(
      asset_id
    ));
    let res = AssetRegistry::link_existing_asset(RuntimeOrigin::root(), location, asset_id);
    assert_noop!(
      res,
      pallet_asset_registry::Error::<crate::Runtime>::AssetAlreadyRegistered
    );
  });
}

#[test]
#[cfg(not(feature = "runtime-benchmarks"))]
fn assets_first_metadata_authenticates_prior_metadata_absence() {
  use crate::Runtime;
  use crate::System;
  use codec::Encode;
  use pallet_assets::Metadata;
  use polkadot_sdk::{
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let id = TYPE_FOREIGN | 902;
  let mut ext = new_test_ext();
  let old_alice_account = ext.execute_with(|| {
    assert_ok!(Assets::force_create(
      RuntimeOrigin::root(),
      id,
      ALICE.into(),
      true,
      1
    ));
    assert!(!Metadata::<Runtime>::contains_key(id));
    System::account(&ALICE).encode()
  });
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let metadata_key = Metadata::<Runtime>::hashed_key_for(id);
  let alice_account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    assert_ok!(Assets::set_metadata(
      RuntimeOrigin::signed(ALICE),
      id,
      vec![b'A'; 8],
      vec![b'B'; 6],
      12
    ));
  });
  ext.execute_with(|| {
    assert!(Metadata::<Runtime>::contains_key(id));
    assert_ne!(System::account(&ALICE).encode(), old_alice_account);
  });
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  let read = |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
  assert_eq!(read(&metadata_key).unwrap(), None);
  assert_eq!(read(&alice_account_key).unwrap(), Some(old_alice_account));
}

#[test]
#[cfg(not(feature = "runtime-benchmarks"))]
fn assets_metadata_update_proves_original_value_and_storage_domain() {
  use crate::Runtime;
  use codec::Encode;
  use pallet_assets::Metadata;
  use polkadot_sdk::{
    frame_support::traits::StorageInfoTrait,
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let id = TYPE_FOREIGN | 901;
  let mut ext = new_test_ext();
  let (old_metadata, deposit) = ext.execute_with(|| {
    assert_ok!(Assets::force_create(
      RuntimeOrigin::root(),
      id,
      ALICE.into(),
      true,
      1
    ));
    assert_ok!(Assets::set_metadata(
      RuntimeOrigin::signed(ALICE),
      id,
      vec![b'A'; 8],
      vec![b'B'; 6],
      12
    ));
    let metadata = Metadata::<Runtime>::get(id);
    (metadata.encode(), metadata.deposit)
  });
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let metadata_key = Metadata::<Runtime>::hashed_key_for(id);
  assert_eq!(metadata_key.len(), 52);
  let info = <crate::AllPalletsWithSystem as StorageInfoTrait>::storage_info();
  let metadata_info = info
    .iter()
    .find(|info| info.pallet_name == b"Assets" && info.storage_name == b"Metadata")
    .expect("Assets.Metadata storage info is declared");
  assert_eq!(metadata_info.max_size, Some(140));
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    assert_ok!(Assets::set_metadata(
      RuntimeOrigin::signed(ALICE),
      id,
      vec![b'C'; 8],
      vec![b'D'; 6],
      18
    ));
  });
  ext.execute_with(|| {
    let metadata = Metadata::<Runtime>::get(id);
    assert_eq!(metadata.name, vec![b'C'; 8]);
    assert_eq!(metadata.symbol, vec![b'D'; 6]);
    assert_eq!(metadata.decimals, 18);
    assert_eq!(metadata.deposit, deposit);
  });
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  assert_eq!(
    read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &metadata_key, None, None).unwrap(),
    Some(old_metadata)
  );
}

#[test]
#[cfg(not(feature = "runtime-benchmarks"))]
fn assets_metadata_growth_proves_original_metadata_and_owner_account_domains() {
  use crate::{Runtime, System};
  use codec::Encode;
  use pallet_assets::Metadata;
  use polkadot_sdk::{
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let id = TYPE_FOREIGN | 905;
  let mut ext = new_test_ext();
  let (old_metadata, old_deposit, old_account) = ext.execute_with(|| {
    assert_ok!(Assets::force_create(
      RuntimeOrigin::root(),
      id,
      ALICE.into(),
      true,
      1
    ));
    assert_ok!(Assets::set_metadata(
      RuntimeOrigin::signed(ALICE),
      id,
      vec![1],
      vec![2],
      12
    ));
    let metadata = Metadata::<Runtime>::get(id);
    (
      metadata.clone().encode(),
      metadata.deposit,
      System::account(&ALICE).encode(),
    )
  });
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let metadata_key = Metadata::<Runtime>::hashed_key_for(id);
  let account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    assert_ok!(Assets::set_metadata(
      RuntimeOrigin::signed(ALICE),
      id,
      vec![b'L'; 16],
      vec![b'M'; 10],
      18
    ));
  });
  ext.execute_with(|| {
    let metadata = Metadata::<Runtime>::get(id);
    assert!(metadata.deposit > old_deposit);
    assert_eq!(metadata.decimals, 18);
    assert_ne!(System::account(&ALICE).encode(), old_account);
  });
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  let read = |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
  assert_eq!(read(&metadata_key).unwrap(), Some(old_metadata));
  assert_eq!(read(&account_key).unwrap(), Some(old_account));
}

#[test]
#[cfg(not(feature = "runtime-benchmarks"))]
fn assets_metadata_shrink_proves_original_metadata_and_owner_account_domains() {
  use crate::{Runtime, System};
  use codec::Encode;
  use pallet_assets::Metadata;
  use polkadot_sdk::{
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let id = TYPE_FOREIGN | 906;
  let mut ext = new_test_ext();
  let (old_metadata, old_deposit, old_account) = ext.execute_with(|| {
    assert_ok!(Assets::force_create(
      RuntimeOrigin::root(),
      id,
      ALICE.into(),
      true,
      1
    ));
    assert_ok!(Assets::set_metadata(
      RuntimeOrigin::signed(ALICE),
      id,
      vec![b'L'; 16],
      vec![b'M'; 10],
      18
    ));
    let metadata = Metadata::<Runtime>::get(id);
    (
      metadata.clone().encode(),
      metadata.deposit,
      System::account(&ALICE).encode(),
    )
  });
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let metadata_key = Metadata::<Runtime>::hashed_key_for(id);
  let account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    assert_ok!(Assets::set_metadata(
      RuntimeOrigin::signed(ALICE),
      id,
      vec![1],
      vec![2],
      12
    ));
  });
  ext.execute_with(|| {
    let metadata = Metadata::<Runtime>::get(id);
    assert!(metadata.deposit < old_deposit);
    assert_eq!(metadata.decimals, 12);
    assert_ne!(System::account(&ALICE).encode(), old_account);
  });
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  let read = |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
  assert_eq!(read(&metadata_key).unwrap(), Some(old_metadata));
  assert_eq!(read(&account_key).unwrap(), Some(old_account));
}

#[test]
#[cfg(not(feature = "runtime-benchmarks"))]
fn assets_metadata_clear_proves_original_value_and_removal_domain() {
  use crate::{Runtime, System};
  use codec::Encode;
  use pallet_assets::Metadata;
  use polkadot_sdk::{
    frame_support::traits::StorageInfoTrait,
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let id = TYPE_FOREIGN | 902;
  let mut ext = new_test_ext();
  let (old_metadata, old_account) = ext.execute_with(|| {
    assert_ok!(Assets::force_create(
      RuntimeOrigin::root(),
      id,
      ALICE.into(),
      true,
      1
    ));
    assert_ok!(Assets::set_metadata(
      RuntimeOrigin::signed(ALICE),
      id,
      vec![b'E'; 8],
      vec![b'F'; 6],
      12
    ));
    (
      Metadata::<Runtime>::get(id).encode(),
      System::account(&ALICE).encode(),
    )
  });
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let metadata_key = Metadata::<Runtime>::hashed_key_for(id);
  let account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
  assert_eq!(metadata_key.len(), 52);
  let info = <crate::AllPalletsWithSystem as StorageInfoTrait>::storage_info();
  let metadata_info = info
    .iter()
    .find(|info| info.pallet_name == b"Assets" && info.storage_name == b"Metadata")
    .expect("Assets.Metadata storage info is declared");
  assert_eq!(metadata_info.max_size, Some(140));
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    assert_ok!(Assets::clear_metadata(RuntimeOrigin::signed(ALICE), id));
  });
  ext.execute_with(|| {
    assert!(!Metadata::<Runtime>::contains_key(id));
    assert_ne!(System::account(&ALICE).encode(), old_account);
  });
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  assert_eq!(
    read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &metadata_key, None, None).unwrap(),
    Some(old_metadata)
  );
  assert_eq!(
    read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &account_key, None, None).unwrap(),
    Some(old_account)
  );
}

#[test]
#[cfg(not(feature = "runtime-benchmarks"))]
fn assets_force_clear_metadata_proves_original_value_removal_domain() {
  use crate::{Runtime, System};
  use codec::Encode;
  use pallet_assets::Metadata;
  use polkadot_sdk::{
    frame_support::traits::StorageInfoTrait,
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let id = TYPE_FOREIGN | 904;
  let mut ext = new_test_ext();
  let (old_metadata, old_account) = ext.execute_with(|| {
    assert_ok!(Assets::force_create(
      RuntimeOrigin::root(),
      id,
      ALICE.into(),
      true,
      1
    ));
    assert_ok!(Assets::set_metadata(
      RuntimeOrigin::signed(ALICE),
      id,
      vec![b'G'; 8],
      vec![b'H'; 6],
      12
    ));
    (
      Metadata::<Runtime>::get(id).encode(),
      System::account(&ALICE).encode(),
    )
  });
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let key = Metadata::<Runtime>::hashed_key_for(id);
  let account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
  assert_eq!(key.len(), 52);
  let info = <crate::AllPalletsWithSystem as StorageInfoTrait>::storage_info();
  let metadata_info = info
    .iter()
    .find(|info| info.pallet_name == b"Assets" && info.storage_name == b"Metadata")
    .expect("Assets.Metadata storage info is declared");
  assert_eq!(metadata_info.max_size, Some(140));
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    assert_ok!(Assets::force_clear_metadata(RuntimeOrigin::root(), id));
  });
  ext.execute_with(|| {
    assert!(!Metadata::<Runtime>::contains_key(id));
    assert_ne!(System::account(&ALICE).encode(), old_account);
  });
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  assert_eq!(
    read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &key, None, None).unwrap(),
    Some(old_metadata)
  );
  assert_eq!(
    read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &account_key, None, None).unwrap(),
    Some(old_account)
  );
}

#[test]
#[cfg(not(feature = "runtime-benchmarks"))]
fn assets_force_metadata_update_proves_original_value_and_deposit_domain() {
  use crate::Runtime;
  use codec::Encode;
  use pallet_assets::Metadata;
  use polkadot_sdk::{
    frame_support::traits::StorageInfoTrait,
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let id = TYPE_FOREIGN | 903;
  let mut ext = new_test_ext();
  let (old_metadata, deposit) = ext.execute_with(|| {
    assert_ok!(Assets::force_create(
      RuntimeOrigin::root(),
      id,
      ALICE.into(),
      true,
      1
    ));
    assert_ok!(Assets::set_metadata(
      RuntimeOrigin::signed(ALICE),
      id,
      vec![b'A'; 8],
      vec![b'B'; 6],
      12
    ));
    let metadata = Metadata::<Runtime>::get(id);
    (metadata.encode(), metadata.deposit)
  });
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let key = Metadata::<Runtime>::hashed_key_for(id);
  assert_eq!(key.len(), 52);
  let info = <crate::AllPalletsWithSystem as StorageInfoTrait>::storage_info();
  let metadata_info = info
    .iter()
    .find(|info| info.pallet_name == b"Assets" && info.storage_name == b"Metadata")
    .expect("Assets.Metadata storage info is declared");
  assert_eq!(metadata_info.max_size, Some(140));
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    assert_ok!(Assets::force_set_metadata(
      RuntimeOrigin::root(),
      id,
      vec![b'E'; 4],
      vec![b'F'; 3],
      18,
      true
    ));
  });
  ext.execute_with(|| {
    let metadata = Metadata::<Runtime>::get(id);
    assert_eq!(metadata.name, vec![b'E'; 4]);
    assert_eq!(metadata.symbol, vec![b'F'; 3]);
    assert_eq!(metadata.decimals, 18);
    assert!(metadata.is_frozen);
    assert_eq!(metadata.deposit, deposit);
    assert_ne!(metadata.encode(), old_metadata);
  });
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  assert_eq!(
    read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &key, None, None).unwrap(),
    Some(old_metadata)
  );
}

#[test]
#[cfg(not(feature = "runtime-benchmarks"))]
fn assets_force_first_metadata_authenticates_prior_absence() {
  use crate::Runtime;
  use pallet_assets::Metadata;
  use polkadot_sdk::{
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let id = TYPE_FOREIGN | 907;
  let mut ext = new_test_ext();
  ext.execute_with(|| {
    assert_ok!(Assets::force_create(
      RuntimeOrigin::root(),
      id,
      ALICE.into(),
      true,
      1
    ));
    assert!(!Metadata::<Runtime>::contains_key(id));
  });
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let key = Metadata::<Runtime>::hashed_key_for(id);
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    assert_ok!(Assets::force_set_metadata(
      RuntimeOrigin::root(),
      id,
      vec![b'R'; 2],
      vec![b'S'; 1],
      8,
      false
    ));
  });
  ext.execute_with(|| {
    let metadata = Metadata::<Runtime>::get(id);
    assert_eq!(metadata.deposit, 0);
    assert_eq!(metadata.name, vec![b'R'; 2]);
  });
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  assert_eq!(
    read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &key, None, None).unwrap(),
    None
  );
}

#[test]
fn registry_metadata_distinguishes_forced_registration_from_deposit_backed_linking() {
  use crate::{Balances, EXISTENTIAL_DEPOSIT, Runtime, RuntimeEvent, System};
  use codec::Encode;
  use pallet_assets::{Asset, Metadata};

  new_test_ext().execute_with(|| {
    let name = vec![b'N'; 50];
    let symbol = vec![b'S'; 50];
    let registered = TYPE_FOREIGN | 123;
    assert_ok!(AssetRegistry::register_foreign_asset_with_id(
      RuntimeOrigin::root(),
      sample_location(4100),
      registered,
      CurrencyMetadata {
        name: name.clone(),
        symbol: symbol.clone(),
        decimals: 12
      },
      1,
      true
    ));
    let forced = Metadata::<Runtime>::get(registered);
    assert_eq!(Metadata::<Runtime>::hashed_key_for(registered).len(), 52);
    assert_eq!((forced.encoded_size(), forced.deposit), (120, 0));
    let id = TYPE_FOREIGN | 124;
    let owner = || RuntimeOrigin::signed(ALICE);
    let reserved = Balances::reserved_balance(&ALICE);
    assert_ok!(Assets::force_create(
      RuntimeOrigin::root(),
      id,
      ALICE.into(),
      true,
      1
    ));
    assert_ok!(Assets::set_metadata(owner(), id, name, symbol.clone(), 12));
    let deposit = 101 * EXISTENTIAL_DEPOSIT;
    let paid = Metadata::<Runtime>::get(id);
    assert_eq!((paid.encoded_size(), paid.deposit), (120, deposit));
    assert_eq!(Balances::reserved_balance(&ALICE), reserved + deposit);
    let class = Asset::<Runtime>::get(id).unwrap().encode();
    let account = System::account(ALICE).encode();
    let location = sample_location(4101);
    System::reset_events();
    assert_ok!(AssetRegistry::link_existing_asset(
      RuntimeOrigin::root(),
      location.clone(),
      id
    ));
    assert_eq!(System::event_count(), 1);
    System::assert_last_event(RuntimeEvent::AssetRegistry(
      pallet_asset_registry::Event::ForeignAssetRegistered {
        asset_id: id,
        location,
        symbol,
      },
    ));
    assert_eq!(Metadata::<Runtime>::get(id).encode(), paid.encode());
    assert_eq!(Asset::<Runtime>::get(id).unwrap().encode(), class);
    assert_eq!(System::account(ALICE).encode(), account);

    assert_ok!(Assets::force_set_metadata(
      RuntimeOrigin::root(),
      id,
      vec![],
      vec![],
      0,
      false
    ));
    let short = Metadata::<Runtime>::get(id);
    assert_eq!((short.encoded_size(), short.deposit), (20, deposit));
    assert_eq!(Balances::reserved_balance(&ALICE), reserved + deposit);
    assert_ok!(Assets::set_metadata(owner(), id, vec![], vec![], 0));
    assert_eq!(Metadata::<Runtime>::get(id).deposit, EXISTENTIAL_DEPOSIT);
    assert_eq!(
      Balances::reserved_balance(&ALICE),
      reserved + EXISTENTIAL_DEPOSIT
    );
    assert_ok!(Assets::clear_metadata(owner(), id));
    assert!(!Metadata::<Runtime>::contains_key(id));
    assert_eq!(Balances::reserved_balance(&ALICE), reserved);
    assert_eq!(
      AssetRegistry::asset_to_location(id),
      Some(sample_location(4101))
    );
  });
}

#[test]
fn linked_ownership_requires_full_class_and_metadata_repatriation() {
  use crate::{Balances, EXISTENTIAL_DEPOSIT as ED, Runtime, RuntimeEvent, System};
  use codec::Encode;
  use pallet_assets::{Asset, Metadata};
  use polkadot_sdk::frame_support::{
    storage::{TransactionOutcome, with_transaction_unchecked},
    traits::{Get, LockableCurrency, ReservableCurrency, WithdrawReasons, tokens::BalanceStatus},
  };

  new_test_ext().execute_with(|| {
    // Root creation chooses the registry account. Its signed origin and lock are prepared controls.
    let owner = <Runtime as pallet_asset_registry::Config>::AssetOwner::get();
    let signed = || RuntimeOrigin::signed(owner.clone());
    let id = TYPE_FOREIGN | 125;
    let location = sample_location(4102);
    assert_ok!(Balances::transfer_keep_alive(
      RuntimeOrigin::signed(ALICE),
      owner.clone().into(),
      6 * ED
    ));
    assert_eq!(Balances::reserved_balance(&owner), 0);
    assert_ok!(Assets::create(RuntimeOrigin::root(), id, ALICE.into(), 1));
    assert_ok!(Assets::set_metadata(signed(), id, vec![1], vec![2], 12));
    assert_ok!(AssetRegistry::link_existing_asset(
      RuntimeOrigin::root(),
      location.clone(),
      id
    ));
    let mut class = Asset::<Runtime>::get(id).unwrap();
    let metadata = Metadata::<Runtime>::get(id);
    assert_eq!((class.deposit, metadata.deposit), (ED, 3 * ED));
    let deposit = class.deposit + metadata.deposit;
    let initial = Balances::reserved_balance(&ALICE);
    assert_eq!(Balances::reserved_balance(&owner), deposit);
    let transfer = || Assets::transfer_ownership(signed(), id, ALICE.into());
    let lock = *b"owncheck";
    Balances::set_lock(
      lock,
      &owner,
      Balances::free_balance(&owner) + ED,
      WithdrawReasons::all(),
    );
    System::reset_events();
    // Prove the underlying currency would move a nonzero strict prefix, not merely reject.
    with_transaction_unchecked(|| {
      assert_eq!(
        Balances::repatriate_reserved(&owner, &ALICE, deposit, BalanceStatus::Reserved),
        Ok(ED)
      );
      assert_eq!(Balances::reserved_balance(&owner), ED);
      assert_eq!(Balances::reserved_balance(&ALICE), initial + 3 * ED);
      TransactionOutcome::Rollback(())
    });
    assert_noop!(
      transfer(),
      pallet_assets::Error::<Runtime>::IncompleteDepositTransfer
    );
    assert_eq!(System::event_count(), 0);
    assert_eq!(Balances::reserved_balance(&owner), deposit);
    assert_eq!(Balances::reserved_balance(&ALICE), initial);
    assert_eq!(Asset::<Runtime>::get(id).unwrap().owner, owner);
    Balances::remove_lock(lock, &owner);
    System::reset_events();
    assert_ok!(transfer());
    assert_eq!(Balances::reserved_balance(&owner), 0);
    assert_eq!(Balances::reserved_balance(&ALICE), initial + deposit);
    class.owner = ALICE;
    assert_eq!(Asset::<Runtime>::get(id).unwrap().encode(), class.encode());
    assert_eq!(Metadata::<Runtime>::get(id).encode(), metadata.encode());
    assert_eq!(AssetRegistry::location_to_asset(location.clone()), Some(id));
    assert_eq!(AssetRegistry::asset_to_location(id), Some(location));
    let events: Vec<_> = System::events().into_iter().map(|r| r.event).collect();
    assert_eq!(
      events,
      vec![
        RuntimeEvent::Balances(polkadot_sdk::pallet_balances::Event::ReserveRepatriated {
          from: owner,
          to: ALICE,
          amount: deposit,
          destination_status: BalanceStatus::Reserved,
        }),
        RuntimeEvent::Assets(pallet_assets::Event::OwnerChanged {
          asset_id: id,
          owner: ALICE
        }),
      ]
    );
    assert_ok!(Assets::clear_metadata(RuntimeOrigin::signed(ALICE), id));
    assert_eq!(Balances::reserved_balance(&ALICE), initial + ED);
  });
}

#[test]
fn destruction_prefix_successors_stay_inside_assets_at_reference_genesis() {
  use crate::Runtime;
  use polkadot_sdk::frame_support::{
    storage::storage_prefix,
    traits::{StorageInfoTrait, StorageVersion},
  };
  use polkadot_sdk::sp_io::{TestExternalities, storage};

  let mut items: Vec<_> = Assets::storage_info()
    .into_iter()
    .map(|info| (info.prefix, info.storage_name))
    .collect();
  let version = StorageVersion::storage_key::<Assets>().to_vec();
  items.push((version.clone(), b"Version".to_vec()));
  items.sort();
  let names: Vec<_> = items.iter().map(|(_, name)| name.as_slice()).collect();
  assert_eq!(
    names,
    [
      b"Approvals".as_slice(),
      b"Version",
      b"Reserves",
      b"NextAssetId",
      b"Metadata",
      b"Account",
      b"Asset"
    ]
  );
  let class = storage_prefix(b"Assets", b"Asset");
  let veto = pallet_assets::Asset::<Runtime>::hashed_key_for(
    primitives::ecosystem::protocol_tokens::VETO_ASSET_ID,
  );
  for preset in crate::genesis_config_presets::preset_names() {
    let parent = super::production_block_replay::preset_genesis_storage(&[], &preset);
    assert!(parent.top.contains_key(&version));
    assert!(parent.top.contains_key(&veto));
    let first = parent
      .top
      .keys()
      .find(|k| k.starts_with(&class))
      .unwrap()
      .clone();
    assert_eq!(first.len(), 52);
    let mut ext = TestExternalities::new(parent);
    ext.execute_with(|| {
      // Probe beyond every canonical suffix, not an assertion about a particular class hash.
      for (name, width, successor) in [
        (b"Approvals".as_slice(), 148, &version),
        (b"Account".as_slice(), 100, &first),
      ] {
        let mut end = storage_prefix(b"Assets", name).to_vec();
        end.resize(width, 0xff);
        assert_eq!(storage::next_key(&end).as_ref(), Some(successor));
      }
    });
  }
}

fn destroy_unlinked_class(id: u32) {
  assert_eq!(AssetRegistry::asset_to_location(id), None);
  assert_ok!(Assets::start_destroy(RuntimeOrigin::root(), id));
  assert_ok!(Assets::destroy_accounts(RuntimeOrigin::signed(ALICE), id));
  assert_ok!(Assets::destroy_approvals(RuntimeOrigin::signed(ALICE), id));
  assert_ok!(Assets::finish_destroy(RuntimeOrigin::signed(ALICE), id));
  assert!(!Assets::asset_exists(id));
}

#[test]
fn destruction_prefix_falls_back_to_registry_version_after_last_class() {
  use crate::Runtime;
  use polkadot_sdk::{
    frame_support::{
      storage::storage_prefix,
      traits::{PalletsInfoAccess, StorageInfoTrait, StorageVersion},
    },
    sp_io::{TestExternalities, storage},
    sp_runtime::BuildStorage,
    sp_state_machine::Backend,
  };
  let registry = StorageVersion::storage_key::<AssetRegistry>().to_vec();
  let asset = storage_prefix(b"Assets", b"Asset");
  let mut end = storage_prefix(b"Assets", b"Account").to_vec();
  end.resize(100, 0xff);
  let mut pallets: Vec<_> = crate::AllPalletsWithSystem::infos()
    .into_iter()
    .map(|p| storage_prefix(p.name.as_bytes(), b"")[..16].to_vec())
    .collect();
  pallets.sort();
  assert_eq!(
    pallets
      .iter()
      .find(|p| p.as_slice() > &asset[..16])
      .unwrap(),
    &registry[..16]
  );
  assert!(
    AssetRegistry::storage_info()
      .iter()
      .all(|i| i.prefix > registry)
  );
  for preset in crate::genesis_config_presets::preset_names() {
    // A class-free successor needs a synthetic host without Parent or demo collateral.
    let mut config = super::production_block_replay::preset_genesis_config(&preset);
    config.asset_registry.registrations.clear();
    config.token_minting_curve.curves.clear();
    let demo = TYPE_FOREIGN | 1;
    config.assets.assets.retain(|row| row.0 != demo);
    config.assets.metadata.retain(|row| row.0 != demo);
    config.assets.accounts.retain(|row| row.0 != demo);
    let mut ext = TestExternalities::new(config.build_storage().unwrap());
    let first = ext.backend.next_storage_key(&end).unwrap().unwrap();
    assert!(first.starts_with(&asset));
    let id = ext.execute_with(|| {
      let ids: Vec<_> = pallet_assets::Asset::<Runtime>::iter_keys().collect();
      for &id in &ids {
        destroy_unlinked_class(id);
      }
      assert_eq!(storage::next_key(&end), Some(registry.clone()));
      ids[0]
    });
    let recreate = || {
      assert_ok!(Assets::force_create(
        RuntimeOrigin::root(),
        id,
        ALICE.into(),
        true,
        1
      ));
      assert_eq!(storage::next_key(&end), Some(first.clone()));
    };
    ext.execute_with(|| {
      use polkadot_sdk::frame_support::storage::{TransactionOutcome, with_transaction_unchecked};
      with_transaction_unchecked(|| {
        recreate();
        TransactionOutcome::Rollback(())
      });
    });
    assert_eq!(
      ext.backend.next_storage_key(&end).unwrap(),
      Some(first.clone())
    );
    ext.commit_all().unwrap();
    assert_eq!(
      ext.backend.next_storage_key(&end).unwrap(),
      Some(registry.clone())
    );
    ext.execute_with(recreate);
    assert_eq!(
      ext.backend.next_storage_key(&end).unwrap(),
      Some(registry.clone())
    );
    ext.commit_all().unwrap();
    assert_eq!(ext.backend.next_storage_key(&end).unwrap(), Some(first));
  }
}

#[test]
fn destruction_parent_proof_separates_refund_keys_from_shared_values() {
  use crate::{AccountId, Balances, EXISTENTIAL_DEPOSIT as ED, Runtime};
  use polkadot_sdk::{
    frame_system, pallet_balances,
    sp_core::Blake2Hasher,
    sp_state_machine::{Backend, create_proof_check_backend},
    sp_trie::recorder::Recorder,
  };
  use std::collections::BTreeSet;

  let id = 127u32;
  let caller = || RuntimeOrigin::signed(ALICE);
  use polkadot_sdk::frame_support::traits::{NamedReservableCurrency, fungible::MutateHold};
  let reasons = [
    crate::RuntimeHoldReason::Actors(pallet_deos_actors::HoldReason::ActorState),
    crate::RuntimeHoldReason::Preimage(polkadot_sdk::pallet_preimage::HoldReason::Preimage),
  ];
  // Vary funding independently of side-table occupancy; keep side values equal across payers.
  for (count, unequal, entries) in [
    (1, false, 0),
    (4, false, 0),
    (4, true, 0),
    (4, true, 1),
    (4, true, 2),
  ] {
    let mut ext = new_test_ext();
    assert_eq!(
      ext.state_version,
      polkadot_sdk::sp_core::storage::StateVersion::V1
    );
    let owners: Vec<_> = (0..count).map(|i| AccountId::new([90 + i; 32])).collect();
    let rows: Vec<_> = (0..4)
      .map(|i| {
        (
          owners[i % owners.len()].clone(),
          AccountId::new([100 + i as u8; 32]),
        )
      })
      .collect();
    ext.execute_with(|| {
      assert_ok!(Assets::force_create(
        RuntimeOrigin::root(),
        id,
        ALICE.into(),
        false,
        1
      ));
      for (i, owner) in owners.iter().enumerate() {
        let funding = (10 + if unequal { i as u128 } else { 0 }) * ED;
        assert_ok!(Balances::transfer_keep_alive(
          caller(),
          owner.clone().into(),
          funding
        ));
        for (j, reason) in reasons.iter().take(entries).enumerate() {
          assert_ok!(Balances::hold(reason, owner, ED));
          assert_ok!(Balances::reserve_named(
            &(j as u64).to_le_bytes(),
            owner,
            ED
          ));
        }
      }
      for (owner, who) in &rows {
        assert_ok!(Assets::touch_other(
          RuntimeOrigin::signed(owner.clone()),
          id,
          who.clone().into()
        ));
        assert_ok!(Assets::approve_transfer(
          RuntimeOrigin::signed(owner.clone()),
          id,
          who.clone().into(),
          1
        ));
      }
      assert_ok!(Assets::start_destroy(caller(), id));
    });
    ext.commit_all().unwrap();
    let root = *ext.backend.root();
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_ok!(Assets::destroy_accounts(caller(), id));
      assert_ok!(Assets::destroy_approvals(caller(), id));
    });
    let proof = recorder.to_storage_proof();
    let sparse = create_proof_check_backend::<Blake2Hasher>(root, proof.clone()).unwrap();
    let keys = recorder.recorded_keys();
    let check = |key: Vec<u8>, width: usize| {
      assert!(keys[&root].contains_key(key.as_slice()));
      let value = ext.backend.storage(&key).unwrap();
      assert_eq!(sparse.storage(&key).unwrap(), value);
      assert_eq!(value.is_none(), width == 0);
      let bytes = value.unwrap_or_default();
      assert_eq!(bytes.len(), width);
      assert_eq!(
        proof.iter_nodes().filter(|v| **v == bytes).count(),
        usize::from(width >= 33)
      );
      bytes
    };
    check(pallet_assets::Asset::<Runtime>::hashed_key_for(id), 190);
    let mut holdings = BTreeSet::new();
    for (owner, who) in &rows {
      holdings.insert(check(
        pallet_assets::Account::<Runtime>::hashed_key_for(id, who),
        66,
      ));
      check(
        pallet_assets::Approvals::<Runtime>::hashed_key_for((id, owner, who)),
        32,
      );
    }
    assert_eq!(holdings.len(), owners.len());
    let mut accounts = BTreeSet::new();
    let mut sides = BTreeSet::new();
    let mut side_keys = Vec::new();
    for owner in &owners {
      accounts.insert(check(
        frame_system::Account::<Runtime>::hashed_key_for(owner),
        80,
      ));
      for (key, width) in [
        (
          pallet_balances::Holds::<Runtime>::hashed_key_for(owner),
          [0, 19, 37][entries],
        ),
        (
          pallet_balances::Reserves::<Runtime>::hashed_key_for(owner),
          [0, 25, 49][entries],
        ),
      ] {
        let bytes = check(key.clone(), width);
        if width > 0 {
          sides.insert(bytes);
        }
        side_keys.push(key);
      }
    }
    ext.execute_with(|| {
      for key in side_keys {
        let current = polkadot_sdk::sp_io::storage::get(&key).map(|v| v.to_vec());
        assert_eq!(current, sparse.storage(&key).unwrap());
      }
      for owner in &owners {
        assert_eq!(Balances::reserved_balance(owner), 2 * entries as u128 * ED);
      }
    });
    assert_eq!(accounts.len(), if unequal { owners.len() } else { 1 });
    assert_eq!(sides.len(), if entries == 0 { 0 } else { 2 });
  }
}

#[test]
fn destruction_finish_separates_metadata_read_from_reserve_root_repair() {
  use crate::{Balances, EXISTENTIAL_DEPOSIT as ED, Runtime};
  use pallet_assets::{Asset, Metadata, Reserves};
  use polkadot_sdk::{
    sp_core::{Blake2Hasher, storage::StateVersion},
    sp_io::storage,
    sp_state_machine::{Backend, create_proof_check_backend},
    sp_trie::recorder::Recorder,
  };
  // Blake2_128Concat suffixes bc… and b9… share a branch below the item prefix.
  let id = 80u32;
  let other = 351u32;
  let caller = || RuntimeOrigin::signed(ALICE);
  let class = Asset::<Runtime>::hashed_key_for(id);
  let survivor = Asset::<Runtime>::hashed_key_for(other);
  assert_eq!((class[32], survivor[32]), (0xbc, 0xb9));
  let metadata = Metadata::<Runtime>::hashed_key_for(id);
  let reserves = Reserves::<Runtime>::hashed_key_for(id);
  let sibling = Reserves::<Runtime>::hashed_key_for(other);
  for (funded, populated) in [(false, true), (true, true), (false, false), (true, false)] {
    let mut ext = new_test_ext();
    let before = ext.execute_with(|| {
      let before = Balances::reserved_balance(ALICE);
      for asset in [id, other] {
        assert_ok!(Assets::force_create(
          RuntimeOrigin::root(),
          asset,
          ALICE.into(),
          false,
          1
        ));
        if asset == other || populated {
          assert_ok!(Assets::set_reserves(
            caller(),
            asset,
            vec![(); 5].try_into().unwrap()
          ));
        }
      }
      if funded {
        assert_ok!(Assets::set_metadata(
          caller(),
          id,
          vec![1; 50],
          vec![2; 50],
          12
        ));
      }
      assert_ok!(Assets::start_destroy(caller(), id));
      assert_eq!(
        Balances::reserved_balance(ALICE),
        before + if funded { 101 * ED } else { 0 }
      );
      before
    });
    ext.commit_all().unwrap();
    let root = *ext.backend.root();
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_ok!(Assets::finish_destroy(caller(), id));
    });
    let dispatch = recorder.to_storage_proof();
    let sparse = create_proof_check_backend::<Blake2Hasher>(root, dispatch.clone()).unwrap();
    let original = ext.backend.storage(&survivor).unwrap().unwrap();
    assert_eq!(original.len(), 190);
    let hash = ext.backend.storage_hash(&survivor).unwrap().unwrap();
    assert!(sparse.storage_hash(&survivor).is_err());
    let keys = recorder.recorded_keys();
    for key in [&class, &metadata] {
      assert!(keys[&root].contains_key(key.as_slice()));
      assert_eq!(
        sparse.storage(key).unwrap(),
        ext.backend.storage(key).unwrap()
      );
    }
    assert_eq!(
      sparse.storage(&metadata).unwrap().map(|v| v.len()),
      funded.then_some(120)
    );
    for key in [&reserves, &sibling] {
      assert!(!keys[&root].contains_key(key.as_slice()));
      assert!(sparse.storage(key).is_err());
    }
    let mut overlay = ext.overlayed_changes().clone();
    assert!(overlay.children().next().is_none());
    let delta: Vec<_> = overlay
      .changes_mut()
      .map(|(k, v)| (k.as_slice(), v.value().map(Vec::as_slice)))
      .collect();
    assert!(delta.contains(&(class.as_slice(), None)));
    assert_eq!(delta.contains(&(metadata.as_slice(), None)), funded);
    assert!(delta.contains(&(reserves.as_slice(), None)));
    for untouched in [&sibling, &survivor] {
      assert!(!delta.iter().any(|(key, _)| *key == untouched.as_slice()));
    }
    let post = ext.execute_with_recorder(recorder.clone(), || storage::root(StateVersion::V1));
    let proof = recorder.to_storage_proof();
    // The branch consumes the first suffix byte. A V1 hashed-value leaf stores
    // a two-byte header, the remaining 38 nibbles and the 32-byte value hash.
    let leaf = proof
      .iter_nodes()
      .find(|node| {
        node.len() == 53 && node[2..21] == survivor[33..] && node.ends_with(hash.as_bytes())
      })
      .expect("root repair opens the original class leaf");
    assert!(!dispatch.iter_nodes().any(|node| node == leaf));
    let augmented =
      polkadot_sdk::sp_trie::StorageProof::new(dispatch.iter_nodes().chain([leaf]).cloned());
    let repaired = create_proof_check_backend::<Blake2Hasher>(root, augmented).unwrap();
    assert_eq!(repaired.storage_hash(&survivor).unwrap(), Some(hash));
    assert!(repaired.storage(&survivor).is_err());
    let full = create_proof_check_backend::<Blake2Hasher>(root, proof).unwrap();
    assert_eq!(
      full.storage(&reserves).unwrap(),
      populated.then_some(vec![20])
    );
    assert_eq!(full.storage(&sibling).unwrap(), Some(vec![20]));
    if !populated {
      // Independent control: omitting this absent clear must give the same root.
      let without_clear = delta
        .iter()
        .copied()
        .filter(|(k, _)| *k != reserves.as_slice());
      let (expected, _) = ext.backend.storage_root(without_clear, StateVersion::V1);
      assert_eq!(post, expected.as_bytes());
    }
    // Branch collapse needs the hashed class leaf, not its external value.
    assert_eq!(full.storage_hash(&survivor).unwrap(), Some(hash));
    assert!(full.storage(&survivor).is_err());
    let (replayed, _) = full.storage_root(delta.into_iter(), StateVersion::V1);
    assert_eq!(post, replayed.as_bytes());
    ext.commit_all().unwrap();
    assert_eq!(ext.backend.root(), &replayed);
    assert_eq!(ext.backend.storage(&reserves).unwrap(), None);
    assert_eq!(ext.backend.storage(&sibling).unwrap(), Some(vec![20]));
    assert_eq!(ext.backend.storage(&survivor).unwrap(), Some(original));
    ext.execute_with(|| assert_eq!(Balances::reserved_balance(ALICE), before));
  }
}

#[test]
fn non_lp_destruction_distinct_refunds_and_direct_limits() {
  use crate::{AccountId, Balances, EXISTENTIAL_DEPOSIT as ED, Runtime, System};
  use pallet_assets::{Account, Approvals, Asset};
  use polkadot_sdk::frame_support::{
    storage::{TransactionOutcome, with_transaction_unchecked},
    traits::fungibles::Destroy,
  };

  new_test_ext().execute_with(|| {
    let id = 127u32;
    let caller = || RuntimeOrigin::signed(ALICE);
    assert_ok!(Assets::force_create(
      RuntimeOrigin::root(),
      id,
      ALICE.into(),
      false,
      1
    ));
    let owners: Vec<_> = (0u32..1001)
      .map(|i| {
        let mut bytes = [78; 32];
        bytes[..4].copy_from_slice(&i.to_le_bytes());
        let who = AccountId::new(bytes);
        assert_ok!(Balances::transfer_keep_alive(
          caller(),
          who.clone().into(),
          3 * ED
        ));
        assert_ok!(Assets::touch(RuntimeOrigin::signed(who.clone()), id));
        assert_ok!(Assets::approve_transfer(
          RuntimeOrigin::signed(who.clone()),
          id,
          ALICE.into(),
          1
        ));
        who
      })
      .collect();
    assert_ok!(Assets::start_destroy(caller(), id));
    let check = |accounts, approvals| {
      let class = Asset::<Runtime>::get(id).unwrap();
      assert_eq!((class.accounts, class.approvals), (accounts, approvals));
      let mut counts = (0, 0);
      for who in &owners {
        let holding = u32::from(Account::<Runtime>::contains_key(id, who));
        let approval = u32::from(Approvals::<Runtime>::contains_key((id, who, &ALICE)));
        counts.0 += holding;
        counts.1 += approval;
        let reserved = u128::from(holding + approval) * ED;
        let account = System::account(who);
        assert_eq!(account.data.reserved, reserved);
        assert_eq!(account.data.free, 3 * ED - reserved);
        assert_eq!(account.consumers, u32::from(reserved != 0));
      }
      assert_eq!(counts, (accounts, approvals));
    };
    // Same prepared rows; only the trait argument differs. Neither call is an extrinsic.
    for (limit, removed) in [(0, 0), (1001, 1001)] {
      with_transaction_unchecked(|| {
        assert_eq!(
          <Assets as Destroy<AccountId>>::destroy_accounts(id, limit),
          Ok(removed)
        );
        assert_eq!(
          <Assets as Destroy<AccountId>>::destroy_approvals(id, limit),
          Ok(removed)
        );
        check(1001 - removed, 1001 - removed);
        TransactionOutcome::Rollback(())
      });
    }
    check(1001, 1001);
    for remaining in [1, 0] {
      assert_ok!(Assets::destroy_accounts(caller(), id));
      check(remaining, if remaining == 1 { 1001 } else { 1 });
      assert_ok!(Assets::destroy_approvals(caller(), id));
      check(remaining, remaining);
    }
    assert_ok!(Assets::finish_destroy(caller(), id));
  });
}

#[cfg(feature = "runtime-benchmarks")]
const DESTRUCTION_GUARDS: [&str; 2] = ["destruction_guard_present", "destruction_guard_absent"];

#[cfg(feature = "runtime-benchmarks")]
const GUARDED_STARTS: [(&str, bool); 4] = [
  ("start_destroy_owner_success", true),
  ("start_destroy_owner_refusal", false),
  ("start_destroy_root_success", true),
  ("start_destroy_root_refusal", false),
];

#[cfg(feature = "runtime-benchmarks")]
fn check_start_row(
  row: &polkadot_sdk::frame_benchmarking::BenchmarkResult,
  success: bool,
  verify: bool,
) {
  use polkadot_sdk::frame_support::storage::storage_prefix;
  let access = |pallet: &[u8], item: &[u8]| {
    let prefix = storage_prefix(pallet, item);
    row
      .keys
      .iter()
      .find(|(key, ..)| key == &prefix)
      .map(|(_, reads, writes, excluded)| (*reads, *writes, *excluded))
  };
  assert!(row.components.is_empty());
  assert!(row.proof_size > 0);
  assert_eq!(
    access(b"AssetRegistry", b"ForeignAssetLocationByAssetId"),
    Some((1, 0, false))
  );
  assert_eq!(
    access(b"Assets", b"Asset"),
    Some((1, u32::from(success), false))
  );
  assert_eq!(access(b"Assets", b"Account"), None);
  if !verify {
    assert_eq!(access(b"AssetRegistry", b"ForeignAssetMapping"), None);
  }
}

#[cfg(feature = "runtime-benchmarks")]
fn check_guard_row(row: &polkadot_sdk::frame_benchmarking::BenchmarkResult) {
  use polkadot_sdk::frame_support::storage::storage_prefix;

  let prefix = storage_prefix(b"AssetRegistry", b"ForeignAssetLocationByAssetId");
  assert!(row.components.is_empty());
  assert_eq!(row.keys, vec![(prefix.to_vec(), 1, 0, false)]);
  assert_eq!(
    [row.reads, row.repeat_reads, row.writes, row.repeat_writes],
    [1, 0, 0, 0]
  );
  assert!(row.proof_size > 0);
}

#[cfg(all(
  feature = "runtime-benchmarks",
  not(feature = "benchmark-authority-scaffolding")
))]
#[test]
#[ignore = "Requires an ordinary benchmark Wasm and SHA-256; no timing evidence"]
fn destruction_guard_matches_native_and_wasm_apis() {
  use super::common::benchmark_wasm::BenchmarkWasm;
  use polkadot_sdk::sp_genesis_builder::DEV_RUNTIME_PRESET;

  let guest = BenchmarkWasm::load("DEOS_BENCHMARK_WASM");
  let parent =
    super::production_block_replay::preset_genesis_storage(&[], &DEV_RUNTIME_PRESET.into());
  let pallet = b"pallet_asset_registry";
  let instance = b"AssetRegistry";
  let extras: Vec<_> = DESTRUCTION_GUARDS
    .into_iter()
    .chain(GUARDED_STARTS.map(|(name, _)| name))
    .collect();
  guest.check_inventory::<AssetRegistry>(&parent, pallet, instance, &[], &extras);
  for name in DESTRUCTION_GUARDS {
    // Verification only checks the predicate result; it must not read storage again.
    guest.check_componentless(&parent, pallet, instance, name, |_, row| {
      check_guard_row(row)
    });
  }
  for (name, success) in GUARDED_STARTS {
    guest.check_componentless(&parent, pallet, instance, name, |verify, row| {
      check_start_row(row, success, verify)
    });
  }
  println!(
    "REGISTRY_GUARD_WASM_CONFORMANCE sha256={} cases={} verify_modes=2 timings_discarded=true",
    guest.sha256(),
    extras.len()
  );
}

#[cfg(feature = "runtime-benchmarks")]
#[test]
fn destruction_guard_benchmarks_dispatch_guarded_starts_only_in_extras() {
  use polkadot_sdk::frame_benchmarking::Benchmarking;
  let regular = <AssetRegistry as Benchmarking>::benchmarks(false);
  let extra = <AssetRegistry as Benchmarking>::benchmarks(true);
  for (name, success) in GUARDED_STARTS {
    assert!(!regular.iter().any(|entry| entry.name == name.as_bytes()));
    assert!(
      extra.iter().any(|entry| entry.name == name.as_bytes()),
      "{name}"
    );
    for verify in [false, true] {
      super::common::with_benchmarking_host(
        super::common::benchmarking_storage(new_test_ext()),
        |_| {
          let rows =
            <AssetRegistry as Benchmarking>::run_benchmark(name.as_bytes(), &[], &[], verify, 1)
              .unwrap();
          assert_eq!(rows.len(), 1);
          check_start_row(&rows[0], success, verify);
        },
      );
    }
  }
  // Neither diagnostic branch may relax ordinary benchmark-host admission.
  check_destruction_routes(false);
}

#[cfg(feature = "runtime-benchmarks")]
#[test]
fn destruction_guard_benchmarks_isolate_one_reverse_read() {
  use polkadot_sdk::frame_benchmarking::Benchmarking;

  let regular = <AssetRegistry as Benchmarking>::benchmarks(false);
  let extra = <AssetRegistry as Benchmarking>::benchmarks(true);
  for name in DESTRUCTION_GUARDS {
    assert!(!regular.iter().any(|entry| entry.name == name.as_bytes()));
    assert!(extra.iter().any(|entry| entry.name == name.as_bytes()));
    for verify in [true, false] {
      super::common::with_benchmarking_host(
        super::common::benchmarking_storage(new_test_ext()),
        |_| {
          let rows =
            <AssetRegistry as Benchmarking>::run_benchmark(name.as_bytes(), &[], &[], verify, 1)
              .unwrap();
          assert_eq!(rows.len(), 1);
          let row = &rows[0];
          check_guard_row(row);
          if !verify {
            println!(
              "{name} native predicate proof interval: {} B",
              row.proof_size
            );
          }
        },
      );
    }
  }
}

#[test]
fn foreign_destruction_refuses_linked_and_unlinked_classes_across_ledger_entrypoints() {
  check_destruction_routes(false);
}

#[test]
fn foreign_destruction_refusal_keeps_class_only_ledger_access_and_base_weight() {
  use crate::Runtime;
  use pallet_assets::{Asset, Error, WeightInfo};
  use polkadot_sdk::{
    frame_support::{dispatch::GetDispatchInfo, storage::transactional::TRANSACTION_LEVEL_KEY},
    sp_core::Blake2Hasher,
    sp_trie::recorder::Recorder,
  };

  let base = <Runtime as pallet_assets::Config>::WeightInfo::start_destroy();
  for (id, linked) in [(TYPE_FOREIGN, false), (u32::MAX, true)] {
    let mut ext = new_test_ext();
    ext.execute_with(|| {
      assert_ok!(Assets::force_create(
        RuntimeOrigin::root(),
        id,
        ALICE.into(),
        true,
        1
      ));
      if linked {
        assert_ok!(AssetRegistry::link_existing_asset(
          RuntimeOrigin::root(),
          sample_location(4102),
          id
        ));
      }
    });
    ext.commit_all().unwrap();
    let root = *ext.backend.root();
    for origin in [RuntimeOrigin::root(), RuntimeOrigin::signed(ALICE)] {
      let recorder = Recorder::<Blake2Hasher>::default();
      ext.execute_with_recorder(recorder.clone(), || {
        let call = pallet_assets::Call::<Runtime>::start_destroy { id };
        assert_eq!(call.get_dispatch_info().call_weight, base);
        assert_eq!(
          Assets::start_destroy(origin, id),
          Err(Error::<Runtime>::CallbackFailed.into())
        );
      });
      let recorded = recorder.recorded_keys();
      // FRAME's checked dispatch layer can read and then clear its own nesting key.
      let keys = &recorded[&root];
      let class = Asset::<Runtime>::hashed_key_for(id);
      assert!(keys.contains_key(class.as_slice()));
      assert_eq!(
        keys.len(),
        1 + usize::from(keys.contains_key(TRANSACTION_LEVEL_KEY))
      );
      for (key, change) in ext.overlayed_changes().clone().changes_mut() {
        assert_eq!(key.as_slice(), TRANSACTION_LEVEL_KEY);
        assert!(change.value().is_none());
      }
    }
  }
}

fn check_destruction_routes(allow_unlinked: bool) {
  use crate::{AccountId, Runtime, tests::common::BOB};
  use pallet_assets::{Asset, AssetStatus, Error};
  use polkadot_sdk::frame_support::traits::fungibles::Destroy;

  enum Route {
    Root,
    Owner,
    Direct(Option<AccountId>),
  }
  for linked in [false, true] {
    for route in [
      Route::Root,
      Route::Owner,
      Route::Direct(None),
      Route::Direct(Some(ALICE)),
    ] {
      new_test_ext().execute_with(|| {
        let id = TYPE_FOREIGN | 125;
        let location = sample_location(4102);
        assert_ok!(Assets::force_create(
          RuntimeOrigin::root(),
          id,
          ALICE.into(),
          true,
          1
        ));
        if linked {
          assert_ok!(AssetRegistry::link_existing_asset(
            RuntimeOrigin::root(),
            location.clone(),
            id
          ));
        }
        let before = Asset::<Runtime>::get(id).unwrap();
        assert_eq!(before.owner, ALICE);
        assert_eq!(before.supply, 0);
        assert_noop!(
          Assets::start_destroy(RuntimeOrigin::signed(BOB), id),
          Error::<Runtime>::NoPermission
        );
        assert_noop!(
          <Assets as Destroy<AccountId>>::start_destroy(id, Some(BOB)),
          Error::<Runtime>::NoPermission
        );
        let start = || match route {
          Route::Root => Assets::start_destroy(RuntimeOrigin::root(), id),
          Route::Owner => Assets::start_destroy(RuntimeOrigin::signed(ALICE), id),
          Route::Direct(owner) => <Assets as Destroy<AccountId>>::start_destroy(id, owner),
        };
        if linked || !allow_unlinked {
          assert_noop!(start(), Error::<Runtime>::CallbackFailed);
          assert_noop!(
            Assets::finish_destroy(RuntimeOrigin::signed(ALICE), id),
            Error::<Runtime>::IncorrectStatus
          );
        } else {
          assert_ok!(start());
          assert_eq!(
            Asset::<Runtime>::get(id).unwrap().status,
            AssetStatus::Destroying
          );
        }
        assert_eq!(
          AssetRegistry::location_to_asset(location.clone()),
          linked.then_some(id)
        );
        assert_eq!(
          AssetRegistry::asset_to_location(id),
          linked.then_some(location)
        );
        if !linked && allow_unlinked {
          assert_ok!(Assets::finish_destroy(RuntimeOrigin::signed(ALICE), id));
          assert!(!Assets::asset_exists(id));
        }
      });
    }
  }
}

#[test]
fn unlinked_foreign_refusal_retains_sponsor_and_owner_deposits() {
  check_unlinked_batch_refunds(false);
}

fn check_unlinked_batch_refunds(allow_cleanup: bool) {
  use crate::{AccountId, Balances, EXISTENTIAL_DEPOSIT as ED, Runtime};
  use pallet_assets::{Account, Approvals, Asset, Error, Metadata};
  use polkadot_sdk::frame_support::traits::Get;

  new_test_ext().execute_with(|| {
    let id = TYPE_FOREIGN | 126;
    let owner = <Runtime as pallet_asset_registry::Config>::AssetOwner::get();
    let caller = || RuntimeOrigin::signed(ALICE);
    let initial = Balances::reserved_balance(&ALICE);
    assert_ok!(Balances::transfer_keep_alive(
      caller(),
      owner.clone().into(),
      6 * ED
    ));
    assert_eq!(Balances::reserved_balance(&owner), 0);
    assert_ok!(Assets::create(RuntimeOrigin::root(), id, ALICE.into(), 1));
    assert_ok!(Assets::set_metadata(
      RuntimeOrigin::signed(owner.clone()),
      id,
      vec![1],
      vec![2],
      12
    ));
    assert_eq!(AssetRegistry::asset_to_location(id), None);
    for i in 0u32..1001 {
      let mut bytes = [77; 32];
      bytes[..4].copy_from_slice(&i.to_le_bytes());
      let who = AccountId::new(bytes);
      assert_ok!(Assets::touch_other(caller(), id, who.clone().into()));
      assert_ok!(Assets::approve_transfer(caller(), id, who.into(), 1));
    }
    let check = |accounts: u32, approvals: u32| {
      let class = Asset::<Runtime>::get(id).unwrap();
      assert_eq!((class.accounts, class.approvals), (accounts, approvals));
      assert_eq!(
        Account::<Runtime>::iter_prefix(id).count(),
        accounts as usize
      );
      assert_eq!(
        Approvals::<Runtime>::iter_prefix((id,)).count(),
        approvals as usize
      );
      assert_eq!(
        Balances::reserved_balance(&ALICE),
        initial + u128::from(accounts + approvals) * ED
      );
      assert_eq!(Balances::reserved_balance(&owner), 4 * ED);
    };
    if !allow_cleanup {
      assert_noop!(
        Assets::start_destroy(RuntimeOrigin::root(), id),
        Error::<Runtime>::CallbackFailed
      );
      assert_noop!(
        Assets::destroy_accounts(caller(), id),
        Error::<Runtime>::IncorrectStatus
      );
      assert_noop!(
        Assets::destroy_approvals(caller(), id),
        Error::<Runtime>::IncorrectStatus
      );
      assert_noop!(
        Assets::finish_destroy(caller(), id),
        Error::<Runtime>::IncorrectStatus
      );
      check(1001, 1001);
      return;
    }
    assert_ok!(Assets::start_destroy(RuntimeOrigin::root(), id));
    check(1001, 1001);
    assert_ok!(Assets::destroy_accounts(caller(), id));
    check(1, 1001);
    assert_ok!(Assets::destroy_approvals(caller(), id));
    check(1, 1);
    assert_noop!(
      Assets::finish_destroy(caller(), id),
      Error::<Runtime>::InUse
    );
    assert_ok!(Assets::destroy_accounts(caller(), id));
    check(0, 1);
    assert_noop!(
      Assets::finish_destroy(caller(), id),
      Error::<Runtime>::InUse
    );
    assert_ok!(Assets::destroy_approvals(caller(), id));
    check(0, 0);
    #[cfg(feature = "try-runtime")]
    {
      use polkadot_sdk::frame_support::traits::Hooks;
      assert_ok!(<AssetRegistry as Hooks<crate::BlockNumber>>::try_state(0));
    }
    assert_ok!(Assets::finish_destroy(caller(), id));
    assert_eq!(Balances::reserved_balance(&owner), 0);
    assert!(!Metadata::<Runtime>::contains_key(id));
    assert!(!Asset::<Runtime>::contains_key(id));
    assert_eq!(Balances::reserved_balance(&ALICE), initial);
    assert_eq!(AssetRegistry::asset_to_location(id), None);
    #[cfg(feature = "try-runtime")]
    {
      use polkadot_sdk::frame_support::traits::Hooks;
      assert_ok!(<AssetRegistry as Hooks<crate::BlockNumber>>::try_state(0));
    }
  });
}

#[test]
fn linked_foreign_refusal_preserves_both_registry_directions() {
  use crate::Runtime;
  #[cfg(feature = "try-runtime")]
  use polkadot_sdk::frame_support::traits::Hooks;

  new_test_ext().execute_with(|| {
    let id = TYPE_FOREIGN | 126;
    let location = sample_location(4103);
    assert_ok!(Assets::force_create(
      RuntimeOrigin::root(),
      id,
      ALICE.into(),
      true,
      1
    ));
    assert_ok!(AssetRegistry::link_existing_asset(
      RuntimeOrigin::root(),
      location.clone(),
      id
    ));
    assert_noop!(
      Assets::start_destroy(RuntimeOrigin::root(), id),
      pallet_assets::Error::<Runtime>::CallbackFailed
    );
    assert_noop!(
      Assets::finish_destroy(RuntimeOrigin::signed(ALICE), id),
      pallet_assets::Error::<Runtime>::IncorrectStatus
    );
    assert!(Assets::asset_exists(id));
    assert_eq!(AssetRegistry::location_to_asset(location.clone()), Some(id));
    assert_eq!(AssetRegistry::asset_to_location(id), Some(location));
    assert_noop!(
      AssetRegistry::register_foreign_asset_with_id(
        RuntimeOrigin::root(),
        sample_location(4104),
        id,
        sample_metadata(),
        1,
        true
      ),
      pallet_asset_registry::Error::<Runtime>::AssetIdCollision
    );
    #[cfg(feature = "try-runtime")]
    assert_ok!(<AssetRegistry as Hooks<crate::BlockNumber>>::try_state(0));
  });
}

#[test]
fn link_existing_asset_rejects_unknown_asset() {
  new_test_ext().execute_with(|| {
    let res = AssetRegistry::link_existing_asset(
      RuntimeOrigin::root(),
      sample_location(5000),
      TYPE_FOREIGN | 99,
    );
    assert_noop!(
      res,
      pallet_asset_registry::Error::<crate::Runtime>::AssetNotFound
    );
  });
}

#[test]
fn registered_location_is_immutable_even_for_root() {
  new_test_ext().execute_with(|| {
    let old_location = sample_location(6000);
    let new_location = sample_location(6001);
    let metadata = sample_metadata();

    assert_ok!(AssetRegistry::register_foreign_asset(
      RuntimeOrigin::root(),
      old_location.clone(),
      metadata,
      1,
      true
    ));

    let id = AssetRegistry::location_to_asset(old_location.clone()).unwrap();

    assert_noop!(
      AssetRegistry::migrate_location_key(
        RuntimeOrigin::root(),
        old_location.clone(),
        new_location.clone()
      ),
      polkadot_sdk::sp_runtime::DispatchError::BadOrigin
    );
    assert_eq!(
      AssetRegistry::location_to_asset(old_location.clone()),
      Some(id)
    );
    assert_eq!(AssetRegistry::location_to_asset(new_location), None);
    assert_eq!(AssetRegistry::asset_to_location(id), Some(old_location));
  });
}

fn wide_location(byte: u8) -> Location {
  let junction = xcm::latest::Junction::AccountId32 {
    network: Some(xcm::latest::NetworkId::ByFork {
      block_number: 1,
      block_hash: [byte; 32],
    }),
    id: [byte; 32],
  };
  Location::new(1, [junction; 8])
}

#[test]
fn migrate_location_key_intermediate_clear_preserves_parent_root_delta() {
  use crate::Runtime;
  use codec::{Decode, Encode};
  use pallet_asset_registry::{
    ForeignAssetLocationByAssetId as Reverse, ForeignAssetMapping as Forward,
  };
  use polkadot_sdk::{sp_core::storage::StateVersion, sp_state_machine::Backend};

  let mut locations = vec![Location::parent(), wide_location(3)];
  for n in [0, 63, 64, 16383, 16384, (1 << 30) - 1, 1 << 30, u32::MAX] {
    locations.push(sample_location(n));
  }
  let mut encodings = Vec::new();
  for location in &locations {
    let key = Forward::<Runtime>::hashed_key_for(location);
    let bytes = location.encode();
    assert_eq!(&key[48..], bytes);
    let mut framed = bytes.clone();
    framed.extend([0xaa, 0x55]);
    let mut input = framed.as_slice();
    assert_eq!(Location::decode(&mut input).unwrap(), *location);
    assert_eq!(input, [0xaa, 0x55]);
    encodings.push(bytes);
  }
  encodings.sort();
  assert!(
    encodings
      .windows(2)
      .all(|pair| !pair[1].starts_with(&pair[0]))
  );

  let start = sample_location(6000);
  for (middle, end) in [
    (Location::parent(), wide_location(3)),
    (wide_location(3), Location::parent()),
  ] {
    let mut ext = new_test_ext();
    let id = ext.execute_with(|| {
      assert_ok!(AssetRegistry::register_foreign_asset(
        RuntimeOrigin::root(),
        start.clone(),
        sample_metadata(),
        1,
        true
      ));
      Forward::<Runtime>::get(&start).unwrap()
    });
    ext.commit_all().unwrap();
    let transient = Forward::<Runtime>::hashed_key_for(&middle);
    assert_eq!(ext.backend.storage(&transient).unwrap(), None);
    ext.execute_with(|| {
      for (from, to) in [(&start, &middle), (&middle, &end)] {
        assert_ok!(crate::configs::assets_config::fixture_migrate(
          from.clone(),
          to.clone()
        ));
        assert_eq!(Reverse::<Runtime>::get(id).as_ref(), Some(to));
      }
    });
    let mut overlay = ext.overlayed_changes().clone();
    assert!(overlay.children().next().is_none());
    let delta: Vec<_> = overlay
      .changes_mut()
      .map(|(k, v)| (k.as_slice(), v.value().map(Vec::as_slice)))
      .collect();
    assert!(delta.contains(&(transient.as_slice(), None)));
    let without_clear = delta
      .into_iter()
      .filter(|(k, _)| *k != transient.as_slice());
    let (expected, _) = ext.backend.storage_root(without_clear, StateVersion::V1);
    ext.commit_all().unwrap();
    assert_eq!(ext.backend.root(), &expected);
    ext.execute_with(|| {
      assert_eq!(Forward::<Runtime>::get(&start), None);
      assert_eq!(Forward::<Runtime>::get(&middle), None);
      assert_eq!(Forward::<Runtime>::get(&end), Some(id));
      assert_eq!(Reverse::<Runtime>::get(id), Some(end));
    });
  }
}

#[test]
#[cfg(not(feature = "runtime-benchmarks"))]
fn mapping_migration_proves_original_forward_entry_and_absent_destination() {
  use crate::Runtime;
  use codec::Encode;
  use pallet_asset_registry::{
    ForeignAssetLocationByAssetId as Reverse, ForeignAssetMapping as Forward,
  };
  use polkadot_sdk::{
    frame_support::traits::StorageInfoTrait,
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let mut ext = new_test_ext();
  let old = wide_location(21);
  let new = wide_location(22);
  let (id, old_value) = ext.execute_with(|| {
    assert_ok!(AssetRegistry::register_foreign_asset(
      RuntimeOrigin::root(),
      old.clone(),
      sample_metadata(),
      1,
      true
    ));
    let id = Forward::<Runtime>::get(&old).expect("registered mapping");
    (id, id.encode())
  });
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let old_key = Forward::<Runtime>::hashed_key_for(&old);
  let new_key = Forward::<Runtime>::hashed_key_for(&new);
  let reverse_key = Reverse::<Runtime>::hashed_key_for(id);
  assert_eq!(
    (old_key.len(), new_key.len(), reverse_key.len()),
    (650, 650, 52)
  );
  let info = <crate::AllPalletsWithSystem as StorageInfoTrait>::storage_info();
  let max_size = |name: &[u8]| {
    info
      .iter()
      .find(|info| info.pallet_name == b"AssetRegistry" && info.storage_name == name)
      .and_then(|info| info.max_size)
  };
  assert_eq!(max_size(b"ForeignAssetMapping"), Some(622));
  assert_eq!(max_size(b"ForeignAssetLocationByAssetId"), Some(622));
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    assert_ok!(crate::configs::assets_config::fixture_migrate(
      old.clone(),
      new.clone()
    ));
  });
  ext.execute_with(|| {
    assert_eq!(Forward::<Runtime>::get(&old), None);
    assert_eq!(Forward::<Runtime>::get(&new), Some(id));
    assert_eq!(Reverse::<Runtime>::get(id), Some(new));
  });
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  let read =
    |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None).unwrap();
  assert_eq!(read(&old_key), Some(old_value));
  assert_eq!(read(&new_key), None);
  assert!(
    read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &reverse_key, None, None).is_err(),
    "migrate_location_key overwrote reverse mapping without proof coverage of its prior location"
  );
}

#[test]
fn migrate_location_key_preserves_funded_class_at_maximum_location_width() {
  use crate::{Runtime, RuntimeEvent, System};
  use codec::{Encode, MaxEncodedLen};
  use pallet_asset_registry::{
    ForeignAssetLocationByAssetId as Reverse, ForeignAssetMapping as Forward,
  };
  use polkadot_sdk::frame_support::traits::fungibles::Mutate;

  new_test_ext().execute_with(|| {
    let old = wide_location(1);
    let new = wide_location(2);
    assert_eq!(Location::max_encoded_len(), 602);
    for location in [&old, &new] {
      assert_eq!(location.encoded_size(), 602);
      assert_eq!(Forward::<Runtime>::hashed_key_for(location).len(), 650);
    }
    assert_ok!(AssetRegistry::register_foreign_asset(
      RuntimeOrigin::root(),
      old.clone(),
      sample_metadata(),
      1,
      true
    ));
    let id = Forward::<Runtime>::get(&old).unwrap();
    assert_eq!(Reverse::<Runtime>::hashed_key_for(id).len(), 52);
    assert_eq!(Reverse::<Runtime>::get(id), Some(old.clone()));
    assert_eq!(Assets::mint_into(id, &ALICE, 100), Ok(100));
    let ledger = || {
      (
        pallet_assets::Asset::<Runtime>::get(id).unwrap().encode(),
        pallet_assets::Account::<Runtime>::get(id, ALICE)
          .unwrap()
          .encode(),
        pallet_assets::Metadata::<Runtime>::get(id).encode(),
        System::account(ALICE).encode(),
      )
    };
    let before = ledger();
    System::reset_events();
    assert_ok!(crate::configs::assets_config::fixture_migrate(
      old.clone(),
      new.clone()
    ));
    assert!(!Forward::<Runtime>::contains_key(&old));
    assert_eq!(Forward::<Runtime>::get(&new), Some(id));
    assert_eq!(Reverse::<Runtime>::get(id), Some(new.clone()));
    assert_eq!(ledger(), before);
    assert_eq!(Assets::balance(id, &ALICE), 100);
    let event = RuntimeEvent::AssetRegistry(pallet_asset_registry::Event::MigrationApplied {
      asset_id: id,
      old_location: old,
      new_location: new,
    });
    assert_eq!(event.encoded_size(), 1210);
    assert_eq!(System::event_count(), 1);
    System::assert_last_event(event);
  });
}

#[test]
fn migrate_location_key_rejects_duplicate_target() {
  new_test_ext().execute_with(|| {
    let old_location = sample_location(7000);
    let new_location = sample_location(7001);

    assert_ok!(AssetRegistry::register_foreign_asset(
      RuntimeOrigin::root(),
      new_location.clone(),
      sample_metadata(),
      1,
      true
    ));

    assert_ok!(AssetRegistry::register_foreign_asset(
      RuntimeOrigin::root(),
      old_location.clone(),
      sample_metadata(),
      1,
      true
    ));

    let res = crate::configs::assets_config::fixture_migrate(old_location, new_location);
    assert_noop!(
      res,
      pallet_asset_registry::Error::<crate::Runtime>::AssetAlreadyRegistered
    );
  });
}

#[test]
fn convert_unknown_location_returns_none() {
  new_test_ext().execute_with(|| {
    let missing = sample_location(9999);
    assert_eq!(AssetRegistry::location_to_asset(missing), None);
  });
}

#[cfg(feature = "try-runtime")]
#[test]
fn reconciliation_rejects_a_broken_reverse_mapping() {
  use polkadot_sdk::frame_support::traits::Hooks;
  new_test_ext().execute_with(|| {
    let location = sample_location(1001);
    assert_ok!(AssetRegistry::register_foreign_asset(
      RuntimeOrigin::root(),
      location.clone(),
      sample_metadata(),
      1,
      true
    ));
    let stored_id = AssetRegistry::location_to_asset(location).expect("id stored");
    assert_ok!(<AssetRegistry as Hooks<crate::BlockNumber>>::try_state(0));
    pallet_asset_registry::ForeignAssetLocationByAssetId::<crate::Runtime>::remove(stored_id);
    assert!(<AssetRegistry as Hooks<crate::BlockNumber>>::try_state(0).is_err());
  });
}
