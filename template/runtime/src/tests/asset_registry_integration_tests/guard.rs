//! Default foreign namespace refusal and opt-in selective destruction diagnostics.

use super::*;
use crate::{AccountId, Runtime, System, tests::common::BOB};
use pallet_assets::{Asset, AssetsCallback, Error};
use polkadot_sdk::{
  frame_support::{
    dispatch::GetDispatchInfo, storage::storage_prefix, traits::fungibles::Destroy, weights::Weight,
  },
  sp_io::{TestExternalities, storage},
  sp_state_machine::Backend,
};

// None delegates to production. Count selective predicate calls, not physical cost.
std::thread_local! {
  static CALLS: core::cell::Cell<Option<u32>> = const { core::cell::Cell::new(None) };
}

pub struct Callback;
const SENTINEL: Weight = Weight::from_parts(17, 23);

impl AssetsCallback<u32, AccountId, crate::Balance> for Callback {
  fn destruction_guard() -> (Weight, fn(&u32) -> bool) {
    if CALLS.get().is_none() {
      return crate::configs::assets_config::ForeignDestructionGuard::destruction_guard();
    }
    (SENTINEL, |id| {
      CALLS.set(Some(CALLS.get().unwrap() + 1));
      !pallet_asset_registry::ForeignAssetLocationByAssetId::<Runtime>::contains_key(id)
    })
  }
}

fn with_guard(test: impl FnOnce()) {
  struct Restore(Option<u32>);
  impl Drop for Restore {
    fn drop(&mut self) {
      CALLS.set(self.0);
    }
  }
  let _restore = Restore(CALLS.replace(Some(0)));
  test();
}

fn assert_protected(id: u32, location: Location) {
  let owner = Asset::<Runtime>::get(id).unwrap().owner;
  let events = System::events();
  let before = CALLS.get();
  assert_noop!(
    Assets::start_destroy(RuntimeOrigin::signed(BOB), id),
    Error::<Runtime>::NoPermission
  );
  assert_noop!(
    <Assets as Destroy<AccountId>>::start_destroy(id, Some(BOB)),
    Error::<Runtime>::NoPermission
  );
  assert_eq!(CALLS.get(), before);
  assert_noop!(
    Assets::start_destroy(RuntimeOrigin::root(), id),
    Error::<Runtime>::CallbackFailed
  );
  assert_noop!(
    Assets::start_destroy(RuntimeOrigin::signed(owner.clone()), id),
    Error::<Runtime>::CallbackFailed
  );
  for check in [None, Some(owner)] {
    assert_noop!(
      <Assets as Destroy<AccountId>>::start_destroy(id, check),
      Error::<Runtime>::CallbackFailed
    );
  }
  assert_eq!(CALLS.get(), before.map(|count| count + 4));
  assert_eq!(System::events(), events);
  assert_eq!(AssetRegistry::location_to_asset(location.clone()), Some(id));
  assert_eq!(AssetRegistry::asset_to_location(id), Some(location));
  #[cfg(feature = "try-runtime")]
  {
    use polkadot_sdk::frame_support::traits::Hooks;
    assert_ok!(<AssetRegistry as Hooks<crate::BlockNumber>>::try_state(1));
  }
}

#[test]
fn guarded_foreign_destruction_start_distinguishes_linkage_across_ledger_entrypoints() {
  with_guard(|| {
    check_destruction_routes(true);
    assert_eq!(CALLS.get(), Some(8));
  });
}

#[test]
fn genesis_parent_survives_all_destruction_routes() {
  for preset in crate::genesis_config_presets::preset_names() {
    let genesis = crate::tests::production_block_replay::preset_genesis_storage(&[], &preset);
    let mut ext = TestExternalities::new(genesis);
    let mut end = storage_prefix(b"Assets", b"Account").to_vec();
    end.resize(100, 0xff);
    let parent = ext.execute_with(|| {
      System::set_block_number(1);
      let id = assert_preset_assets(&preset);
      let key = Asset::<Runtime>::hashed_key_for(id);
      assert_protected(id, Location::parent());
      // The selective diagnostic alone can remove the unregistered demo foreign class.
      with_guard(|| {
        assert_protected(id, Location::parent());
        assert_preset_assets(&preset);
        let ids: Vec<_> = Asset::<Runtime>::iter_keys()
          .filter(|other| *other != id)
          .collect();
        assert!(!ids.is_empty());
        for other in ids {
          destroy_unlinked_class(other);
        }
        assert_eq!(Asset::<Runtime>::iter_keys().collect::<Vec<_>>(), [id]);
        assert_eq!(storage::next_key(&end).as_ref(), Some(&key));
        assert_protected(id, Location::parent());
      });
      key
    });
    ext.commit_all().unwrap();
    assert_eq!(ext.backend.next_storage_key(&end).unwrap(), Some(parent));
  }
}

#[test]
fn funded_link_stays_protected_after_freeze_and_relocation() {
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
    assert_ok!(Assets::mint(
      RuntimeOrigin::signed(ALICE),
      id,
      BOB.into(),
      100
    ));
    assert_ok!(AssetRegistry::link_existing_asset(
      RuntimeOrigin::root(),
      location.clone(),
      id
    ));
    assert_protected(id, location.clone());
    with_guard(|| assert_protected(id, location.clone()));
    assert_ok!(Assets::freeze_asset(RuntimeOrigin::signed(ALICE), id));
    assert_protected(id, location.clone());
    with_guard(|| {
      let moved = sample_location(4103);
      assert_ok!(crate::configs::assets_config::fixture_migrate(
        location.clone(),
        moved.clone()
      ));
      assert_eq!(AssetRegistry::location_to_asset(location), None);
      assert_protected(id, moved);
      assert_eq!(
        Asset::<Runtime>::get(id).unwrap().status,
        pallet_assets::AssetStatus::Frozen
      );
      assert_eq!(Assets::balance(id, &BOB), 100);
      assert_eq!(Assets::total_issuance(id), 100);
    });
  });
}

#[test]
fn guard_preserves_authority_and_lp_precedence_and_restores_default() {
  use pallet_assets::WeightInfo;
  let id = primitives::assets::TYPE_LP | 123;
  let weight = || {
    pallet_assets::Call::<Runtime>::start_destroy { id }
      .get_dispatch_info()
      .call_weight
  };
  let base = <Runtime as pallet_assets::Config>::WeightInfo::start_destroy();
  assert_eq!(weight(), base);
  with_guard(|| {
    assert_eq!(weight(), base.saturating_add(SENTINEL));
    new_test_ext().execute_with(|| {
      assert_noop!(
        Assets::start_destroy(RuntimeOrigin::root(), id),
        Error::<Runtime>::Unknown
      );
      assert_ok!(Assets::force_create(
        RuntimeOrigin::root(),
        id,
        ALICE.into(),
        true,
        1
      ));
      assert_noop!(
        Assets::start_destroy(RuntimeOrigin::signed(BOB), id),
        Error::<Runtime>::NoPermission
      );
      for origin in [RuntimeOrigin::root(), RuntimeOrigin::signed(ALICE)] {
        assert_noop!(
          Assets::start_destroy(origin, id),
          Error::<Runtime>::ContainsFreezes
        );
      }
      assert_noop!(
        <Assets as Destroy<AccountId>>::start_destroy(id, None),
        Error::<Runtime>::ContainsFreezes
      );
    });
    assert_eq!(CALLS.get(), Some(0));
  });
  assert_eq!(CALLS.get(), None);
  assert_eq!(weight(), base);
}

#[test]
fn selective_guard_allows_unlinked_foreign_cleanup_and_refunds() {
  with_guard(|| {
    check_unlinked_batch_refunds(true);
    assert_eq!(CALLS.get(), Some(1));
    new_test_ext().execute_with(|| {
      for direct in [false, true] {
        let id = TYPE_FOREIGN | if direct { 127 } else { 128 };
        assert_ok!(Assets::force_create(
          RuntimeOrigin::root(),
          id,
          ALICE.into(),
          true,
          1
        ));
        if direct {
          assert_ok!(<Assets as Destroy<AccountId>>::start_destroy(id, None));
          assert_ok!(<Assets as Destroy<AccountId>>::finish_destroy(id));
        } else {
          assert_ok!(Assets::start_destroy(RuntimeOrigin::signed(ALICE), id));
          assert_ok!(Assets::finish_destroy(RuntimeOrigin::signed(ALICE), id));
        }
        assert!(!Assets::asset_exists(id));
      }
      assert_eq!(CALLS.get(), Some(3));
    });
  });
}
