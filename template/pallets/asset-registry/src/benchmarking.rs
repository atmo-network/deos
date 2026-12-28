use crate::*;
use codec::{Decode, Encode, MaxEncodedLen};
use polkadot_sdk::frame_benchmarking::v2::*;
use polkadot_sdk::staging_xcm::latest::{Junction::Parachain, Junctions::X1, Location};
use polkadot_sdk::{
  frame_support::{
    dispatch::DispatchResultWithPostInfo,
    dispatch_context::{run_in_context, with_context},
    traits::{Get, UnfilteredDispatchable},
    weights::Weight,
  },
  frame_system::{Pallet as System, RawOrigin},
  pallet_assets::{self, AssetStatus, AssetsCallback},
  sp_runtime::traits::StaticLookup,
};
use primitives::assets::CurrencyMetadata;

/// Preserve the host destruction policy outside the scoped diagnostics.
pub struct BenchmarkDestructionGuard<T, Policy = ()>(core::marker::PhantomData<(T, Policy)>);

impl<T: Config, Policy: AssetsCallback<T::AssetId, T::AccountId, T::Balance>>
  AssetsCallback<T::AssetId, T::AccountId, T::Balance> for BenchmarkDestructionGuard<T, Policy>
{
  fn destruction_guard() -> (Weight, fn(&T::AssetId) -> bool) {
    if with_context::<BenchmarkDestructionGuard<T>, _>(|slot| slot.get().is_some()) == Some(true) {
      (Weight::MAX, |id| {
        !ForeignAssetLocationByAssetId::<T>::contains_key(id)
      })
    } else {
      Policy::destruction_guard()
    }
  }
}

impl<T: Config> BenchmarkDestructionGuard<T> {
  fn scoped<R>(run: impl FnOnce() -> R) -> R {
    // FRAME reuses the outer dispatch context. Never mark an ambient caller.
    assert!(with_context::<Self, _>(|_| ()).is_none());
    run_in_context(|| {
      with_context::<Self, _>(|slot| slot.set(Self(core::marker::PhantomData)));
      run()
    })
  }
}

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

  fn wide_location() -> Location {
    use polkadot_sdk::staging_xcm::latest::{Junction, NetworkId};
    let junction = Junction::AccountId32 {
      network: Some(NetworkId::ByFork {
        block_number: 1,
        block_hash: [1; 32],
      }),
      id: [1; 32],
    };
    let location = Location::new(1, [junction; 8]);
    assert_eq!(location.encoded_size(), Location::max_encoded_len());
    location
  }

  // Create directly in Assets: no prior registration, mapping removal or token hook.
  fn unlinked_class<T: Config>() -> T::AssetId
  where
    T::AssetId: Copy + From<u32>,
    T::Balance: From<u32>,
  {
    let id: T::AssetId = (primitives::assets::TYPE_FOREIGN | 42u32).into();
    pallet_assets::Pallet::<T>::force_create(
      RawOrigin::Root.into(),
      id.into(),
      T::Lookup::unlookup(T::AssetOwner::get()),
      false,
      1u32.into(),
    )
    .expect("create unlinked class");
    let limit = T::StringLimit::get() as usize;
    pallet_assets::Pallet::<T>::force_set_metadata(
      RawOrigin::Root.into(),
      id.into(),
      alloc::vec![b'N'; limit],
      alloc::vec![b'S'; limit],
      12,
      false,
    )
    .expect("set full-width class metadata");
    id
  }

  #[benchmark]
  fn link_existing_asset() {
    let asset_id = unlinked_class::<T>();
    let location = wide_location();

    #[extrinsic_call]
    link_existing_asset(RawOrigin::Root, location.clone(), asset_id);

    assert_eq!(ForeignAssetMapping::<T>::get(&location), Some(asset_id));
    assert_eq!(
      ForeignAssetLocationByAssetId::<T>::get(asset_id),
      Some(location.clone())
    );
    System::<T>::assert_last_event(
      Event::<T>::ForeignAssetRegistered {
        asset_id,
        location,
        symbol: alloc::vec![b'S'; T::StringLimit::get() as usize],
      }
      .into(),
    );
  }

  #[benchmark(extra, pov_mode = Measured)]
  fn link_destroying_asset_refusal() {
    let asset_id = unlinked_class::<T>();
    let location = wide_location();
    // Only the diagnostic selective policy permits this otherwise restricted setup.
    BenchmarkDestructionGuard::<T>::scoped(|| {
      pallet_assets::Pallet::<T>::start_destroy(
        RawOrigin::Root.into(),
        T::AssetIdParameter::from(asset_id),
      )
    })
    .expect("unlinked destruction must start");
    let events = System::<T>::event_count();
    let encoded = Call::<T>::link_existing_asset {
      location: location.clone(),
      asset_id,
    }
    .encode();
    let result;
    #[block]
    {
      // Match the regular extrinsic's decode and dispatch, retaining the expected error.
      result = Call::<T>::decode(&mut &encoded[..])
        .expect("encoded link call")
        .dispatch_bypass_filter(RawOrigin::Root.into());
    }
    assert_eq!(
      result.expect_err("destroying class cannot be linked").error,
      pallet_assets::Error::<T>::IncorrectStatus.into()
    );
    assert_eq!(System::<T>::event_count(), events);
    assert!(!ForeignAssetMapping::<T>::contains_key(location));
    assert!(!ForeignAssetLocationByAssetId::<T>::contains_key(asset_id));
    assert_eq!(
      pallet_assets::Asset::<T>::get(asset_id)
        .expect("class retained")
        .status,
      AssetStatus::Destroying
    );
  }

  // Predicates and dispatches start with the same two classes and one occupied reverse key.
  fn destruction_classes<T: Config>() -> (T::AssetId, T::AssetId)
  where
    T::AssetId: Into<u32> + Copy + From<u32>,
    T::AssetIdParameter: From<T::AssetId> + Copy,
    T::Balance: From<u32>,
  {
    let linked = (primitives::assets::TYPE_FOREIGN | 80u32).into();
    let unlinked = (primitives::assets::TYPE_FOREIGN | 81u32).into();
    let temporary = test_location(4002);
    for (id, location) in [(linked, wide_location()), (unlinked, temporary.clone())] {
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

  fn prepare_start<T: Config>(linked: bool) -> (T::AssetId, u32)
  where
    T::AssetId: Into<u32> + Copy + From<u32>,
    T::AssetIdParameter: From<T::AssetId> + Copy,
    T::Balance: From<u32>,
  {
    let (present, absent) = destruction_classes::<T>();
    // Refuse an unwired host even when optional verification is off.
    BenchmarkDestructionGuard::<T>::scoped(|| {
      let (_, allows) = T::CallbackHandle::destruction_guard();
      assert!(!allows(&present) && allows(&absent));
    });
    let id = if linked { present } else { absent };
    (id, System::<T>::event_count())
  }

  fn dispatch_start<T: Config>(
    id: T::AssetId,
    origin: RawOrigin<T::AccountId>,
  ) -> DispatchResultWithPostInfo {
    BenchmarkDestructionGuard::<T>::scoped(|| {
      pallet_assets::Call::<T>::start_destroy { id: id.into() }
        .dispatch_bypass_filter(origin.into())
    })
  }

  fn verify_start<T: Config>(
    id: T::AssetId,
    events: u32,
    result: DispatchResultWithPostInfo,
    linked: bool,
  ) {
    let class = pallet_assets::Asset::<T>::get(&id).expect("class survives start");
    assert_eq!(class.owner, T::AssetOwner::get());
    let location = ForeignAssetLocationByAssetId::<T>::get(&id);
    if linked {
      assert_eq!(
        result.expect_err("registered class must refuse").error,
        pallet_assets::Error::<T>::CallbackFailed.into()
      );
      assert_eq!(class.status, AssetStatus::Live);
      assert_eq!(System::<T>::event_count(), events);
      assert_eq!(
        ForeignAssetMapping::<T>::get(location.expect("reverse key")),
        Some(id)
      );
    } else {
      assert!(result.is_ok());
      assert_eq!(class.status, AssetStatus::Destroying);
      assert!(location.is_none());
      assert_eq!(System::<T>::event_count(), events + 1);
      let event: <T as pallet_assets::Config>::RuntimeEvent =
        pallet_assets::Event::<T>::DestructionStarted { asset_id: id }.into();
      System::<T>::assert_last_event(event.into());
    }
  }

  #[benchmark(extra, pov_mode = Measured)]
  fn start_destroy_owner_success() {
    let (id, events) = prepare_start::<T>(false);
    let origin = RawOrigin::Signed(T::AssetOwner::get());
    let result;
    #[block]
    {
      result = dispatch_start::<T>(id, origin);
    }
    verify_start::<T>(id, events, result, false);
  }

  #[benchmark(extra, pov_mode = Measured)]
  fn start_destroy_owner_refusal() {
    let (id, events) = prepare_start::<T>(true);
    let origin = RawOrigin::Signed(T::AssetOwner::get());
    let result;
    #[block]
    {
      result = dispatch_start::<T>(id, origin);
    }
    verify_start::<T>(id, events, result, true);
  }

  #[benchmark(extra, pov_mode = Measured)]
  fn start_destroy_root_success() {
    let (id, events) = prepare_start::<T>(false);
    let result;
    #[block]
    {
      result = dispatch_start::<T>(id, RawOrigin::Root);
    }
    verify_start::<T>(id, events, result, false);
  }

  #[benchmark(extra, pov_mode = Measured)]
  fn start_destroy_root_refusal() {
    let (id, events) = prepare_start::<T>(true);
    let result;
    #[block]
    {
      result = dispatch_start::<T>(id, RawOrigin::Root);
    }
    verify_start::<T>(id, events, result, true);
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

    let result;
    #[block]
    {
      result = pallet::Pallet::<T>::migrate_location_key(
        RawOrigin::Root.into(),
        old_location,
        new_location,
      );
    }
    if T::AllowLocationMigration::get() {
      assert_eq!(result, Ok(()));
    } else {
      assert_eq!(
        result,
        Err(polkadot_sdk::sp_runtime::DispatchError::BadOrigin)
      );
    }
  }

  #[cfg(test)]
  use crate::mock::{Test, new_test_ext};
  #[cfg(test)]
  impl_benchmark_test_suite!(Pallet, new_test_ext(), Test);
}
