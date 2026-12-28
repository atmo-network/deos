//! Direct Root calls against the runtime library, without unit-test configuration overrides.

#![cfg(not(feature = "runtime-benchmarks"))]

use deos_runtime::{AssetRegistry, Assets, Runtime, RuntimeGenesisConfig, RuntimeOrigin};
use polkadot_sdk::{
  frame_support::{assert_noop, assert_ok},
  pallet_assets,
  sp_io::TestExternalities,
  sp_runtime::{BuildStorage, DispatchError},
  staging_xcm::latest::prelude::*,
};

#[test]
fn root_can_register_but_cannot_move_or_destroy_parent() {
  let storage = RuntimeGenesisConfig::default().build_storage().unwrap();
  TestExternalities::new(storage).execute_with(|| {
    let relay = Location::parent();
    let moved = Location::new(1, [Parachain(7001)]);
    assert_ok!(AssetRegistry::register_foreign_asset(
      RuntimeOrigin::root(),
      relay.clone(),
      primitives::assets::CurrencyMetadata {
        name: b"Relay Reserve".to_vec(),
        symbol: b"RLY".to_vec(),
        decimals: 12,
      },
      1,
      true,
    ));
    let id = AssetRegistry::location_to_asset(relay.clone()).unwrap();
    assert_eq!(AssetRegistry::location_to_asset(moved.clone()), None);
    assert_noop!(
      AssetRegistry::migrate_location_key(RuntimeOrigin::root(), relay.clone(), moved),
      DispatchError::BadOrigin
    );
    assert_noop!(
      Assets::start_destroy(RuntimeOrigin::root(), id),
      pallet_assets::Error::<Runtime>::CallbackFailed
    );
    assert_eq!(AssetRegistry::location_to_asset(relay.clone()), Some(id));
    assert_eq!(AssetRegistry::asset_to_location(id), Some(relay));
  });
}
