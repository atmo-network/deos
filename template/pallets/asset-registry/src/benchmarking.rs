use crate::*;
use polkadot_sdk::frame_benchmarking::v2::*;
use polkadot_sdk::frame_system::RawOrigin;
use polkadot_sdk::staging_xcm::latest::{Junction::Parachain, Junctions::X1, Location};
use primitives::assets::CurrencyMetadata;

fn test_location(id: u32) -> Location {
  Location::new(1, X1([Parachain(id)].into()))
}

fn test_metadata() -> CurrencyMetadata {
  CurrencyMetadata {
    name: b"Test Asset".to_vec(),
    symbol: b"TST".to_vec(),
    decimals: 12,
  }
}

#[benchmarks(
  where
    <T as polkadot_sdk::pallet_assets::Config>::AssetId: Into<u32> + Copy + From<u32>,
    <T as polkadot_sdk::pallet_assets::Config>::AssetIdParameter:
      From<<T as polkadot_sdk::pallet_assets::Config>::AssetId> + Copy,
    T::Balance: From<u32>,
)]
mod benches {
  use super::*;

  #[benchmark]
  fn register_foreign_asset() {
    let location = test_location(2000);
    let metadata = test_metadata();
    let min_balance: T::Balance = 1u32.into();

    #[extrinsic_call]
    register_foreign_asset(RawOrigin::Root, location, metadata, min_balance, false);
  }

  #[benchmark]
  fn register_foreign_asset_with_id() {
    let location = test_location(3000);
    let metadata = test_metadata();
    let min_balance: T::Balance = 1u32.into();
    let asset_id: T::AssetId = (primitives::assets::TYPE_FOREIGN | 99u32).into();

    #[extrinsic_call]
    register_foreign_asset_with_id(
      RawOrigin::Root,
      location,
      asset_id,
      metadata,
      min_balance,
      false,
    );
  }

  #[benchmark]
  fn link_existing_asset() {
    let pre_metadata = test_metadata();
    let min_balance: T::Balance = 1u32.into();

    // Prepare target asset: create it mapped to some location, then remove mapping
    let pre_location = test_location(4000);
    let asset_id: T::AssetId = (primitives::assets::TYPE_FOREIGN | 42u32).into();
    pallet::Pallet::<T>::register_foreign_asset_with_id(
      RawOrigin::Root.into(),
      pre_location.clone(),
      asset_id,
      pre_metadata,
      min_balance,
      false,
    )
    .expect("benchmark target pre-registration failed");
    ForeignAssetMapping::<T>::remove(&pre_location);
    ForeignAssetLocationByAssetId::<T>::remove(asset_id);

    let link_location = test_location(4001);

    #[extrinsic_call]
    link_existing_asset(RawOrigin::Root, link_location, asset_id);
  }

  // Both probes start with the same two ledger classes and one occupied reverse key.
  fn destruction_classes<T: Config>() -> (T::AssetId, T::AssetId)
  where
    T::AssetId: Into<u32> + Copy + From<u32>,
    T::AssetIdParameter: From<T::AssetId> + Copy,
    T::Balance: From<u32>,
  {
    use polkadot_sdk::staging_xcm::latest::{Junction, NetworkId};
    let junction = Junction::AccountId32 {
      network: Some(NetworkId::ByFork {
        block_number: 1,
        block_hash: [1; 32],
      }),
      id: [1; 32],
    };
    let linked = (primitives::assets::TYPE_FOREIGN | 80u32).into();
    let unlinked = (primitives::assets::TYPE_FOREIGN | 81u32).into();
    let temporary = test_location(4002);
    for (id, location) in [
      (linked, Location::new(1, [junction; 8])),
      (unlinked, temporary.clone()),
    ] {
      Pallet::<T>::register_foreign_asset_with_id(
        RawOrigin::Root.into(),
        location,
        id,
        test_metadata(),
        1u32.into(),
        true,
      )
      .expect("destruction predicate fixture registration failed");
    }
    ForeignAssetMapping::<T>::remove(temporary);
    ForeignAssetLocationByAssetId::<T>::remove(unlinked);
    (linked, unlinked)
  }

  #[benchmark(extra)]
  fn destruction_guard_present() {
    let (id, _) = destruction_classes::<T>();
    let allowed;
    #[block]
    {
      allowed = !ForeignAssetLocationByAssetId::<T>::contains_key(id);
    }
    assert!(!allowed);
  }

  #[benchmark(extra)]
  fn destruction_guard_absent() {
    let (_, id) = destruction_classes::<T>();
    let allowed;
    #[block]
    {
      allowed = !ForeignAssetLocationByAssetId::<T>::contains_key(id);
    }
    assert!(allowed);
  }

  #[benchmark]
  fn migrate_location_key() {
    let old_location = test_location(5000);
    let metadata = test_metadata();
    let min_balance: T::Balance = 1u32.into();
    pallet::Pallet::<T>::register_foreign_asset(
      RawOrigin::Root.into(),
      old_location.clone(),
      metadata,
      min_balance,
      false,
    )
    .expect("pre-registration failed");

    let new_location = test_location(5001);

    #[extrinsic_call]
    migrate_location_key(RawOrigin::Root, old_location, new_location);
  }

  #[cfg(test)]
  use crate::mock::{Test, new_test_ext};
  #[cfg(test)]
  impl_benchmark_test_suite!(Pallet, new_test_ext(), Test);
}
