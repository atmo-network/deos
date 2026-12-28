//! Asset-related pallet configurations for the parachain runtime.
//!
//! Configures:
//! - `pallet-assets`: Fungible asset management
//! - `pallet-asset-conversion`: Uniswap V2-like DEX functionality

use alloc::{vec, vec::Vec};
use polkadot_sdk::{
  frame_support::{parameter_types, traits::*, weights::Weight},
  pallet_asset_conversion::{self, PoolLocator},
  pallet_assets,
  sp_runtime::traits::{AccountIdConversion, TryConvert},
};

use crate::{
  AccountId, Balance, Balances, EXISTENTIAL_DEPOSIT, Runtime, RuntimeEvent, RuntimeOrigin,
};
pub use primitives::AssetKind;

/// Asset ID type used throughout the runtime
pub type AssetId = u32;

/// Ensure that privileged asset operations can only be performed by root.
pub type AssetsForceOrigin = polkadot_sdk::frame_system::EnsureRoot<AccountId>;

/// Root-only origin for creating assets, returning deterministic owner account.
pub struct AssetsCreateOrigin;
impl polkadot_sdk::frame_support::traits::EnsureOriginWithArg<RuntimeOrigin, AssetId>
  for AssetsCreateOrigin
{
  type Success = AccountId;

  fn try_origin(o: RuntimeOrigin, _: &AssetId) -> Result<Self::Success, RuntimeOrigin> {
    <AssetsForceOrigin as polkadot_sdk::frame_support::traits::EnsureOrigin<RuntimeOrigin>>::try_origin(o)
      .map(|_| AssetRegistryAccount::get())
  }

  #[cfg(feature = "runtime-benchmarks")]
  fn try_successful_origin(_: &AssetId) -> Result<RuntimeOrigin, ()> {
    Ok(RuntimeOrigin::root())
  }
}

/// Consensus-level LP custody lock for the two immutable TMCTOL Anchor accounts.
///
/// Incoming LP remains admissible, while every debit path observes zero reducible LP balance.
/// Declaring the LP namespace frozen also prevents destruction of an LP asset class.
pub struct AnchorLpFreezer;

impl pallet_assets::FrozenBalance<AssetId, AccountId, Balance> for AnchorLpFreezer {
  fn frozen_balance(asset: AssetId, who: &AccountId) -> Option<Balance> {
    let is_lp = (asset & primitives::assets::MASK_TYPE) == primitives::assets::TYPE_LP;
    let is_anchor = [
      primitives::ecosystem::actor_ids::TOL_BUCKET_A_ACTORS_ID,
      primitives::ecosystem::actor_ids::BLDR_ANCHOR_ACTORS_ID,
    ]
    .into_iter()
    .map(pallet_deos_actors::Pallet::<Runtime>::sovereign_account_id_system)
    .any(|anchor| anchor == *who);
    (is_lp && is_anchor).then_some(Balance::MAX)
  }

  fn died(_: AssetId, _: &AccountId) {}

  fn contains_freezes(asset: AssetId) -> bool {
    (asset & primitives::assets::MASK_TYPE) == primitives::assets::TYPE_LP
  }
}

/// Converter to distinguish between native and asset tokens
pub struct NativeOrAssetIdConverter;

/// Canonical DEOS pool identity boundary.
///
/// Upstream Asset Conversion compares semantic values only. DEOS additionally rejects semantic
/// aliases of the same `pallet-assets` ledger and any variant that disagrees with its ID namespace.
pub struct DeosPoolLocator;

impl PoolLocator<AccountId, AssetKind, (AssetKind, AssetKind)> for DeosPoolLocator {
  fn address(id: &(AssetKind, AssetKind)) -> Result<AccountId, ()> {
    if !id.0.is_valid_market_pair(id.1) {
      return Err(());
    }
    pallet_asset_conversion::AccountIdConverter::<
      AssetConversionPalletId,
      (AssetKind, AssetKind),
    >::try_convert(id)
    .map_err(|_| ())
  }

  fn pool_id(asset1: &AssetKind, asset2: &AssetKind) -> Result<(AssetKind, AssetKind), ()> {
    if !asset1.is_valid_market_pair(*asset2) {
      return Err(());
    }
    if asset1 < asset2 {
      Ok((*asset1, *asset2))
    } else {
      Ok((*asset2, *asset1))
    }
  }
}

impl
  polkadot_sdk::sp_runtime::traits::Convert<
    AssetKind,
    polkadot_sdk::sp_runtime::Either<(), AssetId>,
  > for NativeOrAssetIdConverter
{
  fn convert(asset_kind: AssetKind) -> polkadot_sdk::sp_runtime::Either<(), AssetId> {
    match asset_kind {
      AssetKind::Native => polkadot_sdk::sp_runtime::Either::Left(()),
      AssetKind::Local(asset_id) | AssetKind::Foreign(asset_id) => {
        polkadot_sdk::sp_runtime::Either::Right(asset_id)
      }
    }
  }
}

polkadot_sdk::frame_support::parameter_types! {
  /// Native asset ID
  pub const NativeAssetId: AssetKind = AssetKind::Native;
}

parameter_types! {
  // -- Assets Pallet Constants --
  /// Minimum balance required to approve an asset transfer
  pub const ApprovalDeposit: Balance = EXISTENTIAL_DEPOSIT;
  /// Minimum balance required to keep an asset account alive
  pub const AssetAccountDeposit: Balance = EXISTENTIAL_DEPOSIT;
  /// Minimum balance required to create an asset
  pub const AssetDeposit: Balance = EXISTENTIAL_DEPOSIT;
  /// Minimum balance required to create metadata for an asset
  pub const MetadataDepositBase: Balance = EXISTENTIAL_DEPOSIT;
  /// Additional deposit required per byte of metadata
  pub const MetadataDepositPerByte: Balance = EXISTENTIAL_DEPOSIT;
  /// Maximum length of asset name
  pub const StringLimit: u32 = 50;

  // -- Asset Conversion Constants --
  pub const AssetConversionPalletId: polkadot_sdk::frame_support::PalletId = polkadot_sdk::frame_support::PalletId(*primitives::ecosystem::pallet_ids::ASSET_CONVERSION_PALLET_ID);
  /// XYK liquidity-provider swap fee (0% for the current launch line).
  pub const XykLpFee: polkadot_sdk::sp_runtime::Permill = polkadot_sdk::sp_runtime::Permill::from_percent(0);
  /// Independent liquidity withdrawal fee (0% for the current launch line).
  pub const LiquidityWithdrawalFee: polkadot_sdk::sp_runtime::Permill = polkadot_sdk::sp_runtime::Permill::from_percent(0);
  /// Minimum liquidity that must be minted when creating a pool
  pub const MintMinLiquidity: Balance = 100;
  /// Pool setup fee to prevent spam pool creation (temporarily disabled for testing)
  pub const PoolSetupFee: Balance = 0;
}

/// Refuse the whole foreign namespace before cleanup. No registry lookup:
/// the existing Assets start dispatch owns the class access and ID check.
pub struct ForeignDestructionGuard;

impl pallet_assets::AssetsCallback<AssetId, AccountId, Balance> for ForeignDestructionGuard {
  fn destruction_guard() -> (Weight, fn(&AssetId) -> bool) {
    use primitives::assets::{MASK_TYPE, TYPE_FOREIGN};
    (Weight::zero(), |id| id & MASK_TYPE != TYPE_FOREIGN)
  }
}

impl pallet_assets::Config for Runtime {
  type ApprovalDeposit = ApprovalDeposit;
  type AssetAccountDeposit = AssetAccountDeposit;
  type AssetDeposit = AssetDeposit;
  type AssetId = AssetId;
  type AssetIdParameter = AssetId;
  type Balance = Balance;
  #[cfg(feature = "runtime-benchmarks")]
  type BenchmarkHelper = ();
  #[cfg(all(test, not(feature = "runtime-benchmarks")))]
  type CallbackHandle = crate::tests::asset_registry_integration_tests::guard::Callback;
  #[cfg(feature = "runtime-benchmarks")]
  type CallbackHandle =
    pallet_asset_registry::BenchmarkDestructionGuard<Runtime, ForeignDestructionGuard>;
  #[cfg(not(any(test, feature = "runtime-benchmarks")))]
  type CallbackHandle = ForeignDestructionGuard;
  type AssetIdAllocator = ();
  type CreateOrigin = AssetsCreateOrigin;
  type Currency = Balances;
  type Extra = ();
  type ReserveData = ();
  type ForceOrigin = AssetsForceOrigin;
  type Freezer = AnchorLpFreezer;
  type Holder = ();
  type MetadataDepositBase = MetadataDepositBase;
  type MetadataDepositPerByte = MetadataDepositPerByte;
  type RemoveItemsLimit = ConstU32<1000>;
  type RuntimeEvent = RuntimeEvent;
  type StringLimit = StringLimit;
  type WeightInfo = pallet_assets::weights::SubstrateWeight<Runtime>;
}

parameter_types! {
  pub const AssetRegistryPalletId: polkadot_sdk::frame_support::PalletId = polkadot_sdk::frame_support::PalletId(*primitives::ecosystem::pallet_ids::ASSET_REGISTRY_PALLET_ID);
}

pub struct AssetRegistryAccount;
impl polkadot_sdk::frame_support::traits::Get<AccountId> for AssetRegistryAccount {
  fn get() -> AccountId {
    AssetRegistryPalletId::get().into_account_truncating()
  }
}

pub fn genesis_protocol_assets() -> Vec<(AssetId, AccountId, bool, Balance)> {
  vec![(
    primitives::ecosystem::protocol_tokens::VETO_ASSET_ID,
    AssetRegistryAccount::get(),
    true,
    1,
  )]
}

pub fn genesis_protocol_asset_metadata() -> Vec<(AssetId, Vec<u8>, Vec<u8>, u8)> {
  let asset_id = primitives::ecosystem::protocol_tokens::VETO_ASSET_ID;
  let metadata = primitives::get_well_known_metadata(AssetKind::Local(asset_id))
    .expect("well-known protocol asset metadata must exist");
  vec![(asset_id, metadata.name, metadata.symbol, metadata.decimals)]
}

pub struct AssetRegistryTokenDomainHook;
impl pallet_asset_registry::TokenDomainHook for AssetRegistryTokenDomainHook {
  fn on_token_registered(_token_asset: AssetKind) -> polkadot_sdk::sp_runtime::DispatchResult {
    Ok(())
  }
}

pub struct ReservedForeignAssetLocations;
impl Contains<polkadot_sdk::staging_xcm::latest::Location> for ReservedForeignAssetLocations {
  fn contains(location: &polkadot_sdk::staging_xcm::latest::Location) -> bool {
    location == &polkadot_sdk::staging_xcm::latest::Location::here()
  }
}

#[cfg(test)]
polkadot_sdk::frame_support::parameter_types! {
  pub static AllowFixtureMigration: bool = false;
}

/// Exercise a mutable host only for counterfactual registry and witness fixtures.
#[cfg(test)]
pub(crate) fn fixture_migrate(
  old: polkadot_sdk::staging_xcm::latest::Location,
  new: polkadot_sdk::staging_xcm::latest::Location,
) -> polkadot_sdk::frame_support::dispatch::DispatchResult {
  struct Reset;
  impl Drop for Reset {
    fn drop(&mut self) {
      AllowFixtureMigration::set(false);
    }
  }
  assert!(!AllowFixtureMigration::get());
  let _reset = Reset;
  AllowFixtureMigration::set(true);
  crate::AssetRegistry::migrate_location_key(RuntimeOrigin::root(), old, new)
}

impl pallet_asset_registry::Config for Runtime {
  type RegistryOrigin = AssetsForceOrigin;
  #[cfg(not(test))]
  type AllowLocationMigration = polkadot_sdk::frame_support::traits::ConstBool<false>;
  #[cfg(test)]
  type AllowLocationMigration = AllowFixtureMigration;
  type AssetIdGenerator = crate::configs::xcm_config::LocationToAssetId;
  type AssetOwner = AssetRegistryAccount;
  type ReservedLocations = ReservedForeignAssetLocations;
  type TokenDomainHook = AssetRegistryTokenDomainHook;
  type WeightInfo = crate::weights::pallet_asset_registry::SubstrateWeight<Runtime>;
}

pub struct DeosPoolLifecycle;

#[cfg(test)]
std::thread_local! {
  static FAIL_AFTER_POOL_CREATION: core::cell::Cell<bool> = const { core::cell::Cell::new(false) };
  static FORCE_LP_IDENTITY_MISMATCH: core::cell::Cell<bool> = const { core::cell::Cell::new(false) };
}

#[cfg(test)]
pub(crate) fn set_fail_after_pool_creation(value: bool) {
  FAIL_AFTER_POOL_CREATION.with(|flag| flag.set(value));
}

#[cfg(test)]
pub(crate) fn set_force_lp_identity_mismatch(value: bool) {
  FORCE_LP_IDENTITY_MISMATCH.with(|flag| flag.set(value));
}

impl pallet_deos_router::PoolLifecycleApi<AccountId> for DeosPoolLifecycle {
  #[polkadot_sdk::frame_support::transactional]
  fn create_pool(
    who: &AccountId,
    asset1: AssetKind,
    asset2: AssetKind,
  ) -> polkadot_sdk::sp_runtime::DispatchResult {
    let pool_id = DeosPoolLocator::pool_id(&asset1, &asset2)
      .map_err(|_| polkadot_sdk::sp_runtime::DispatchError::Other("Invalid asset pair"))?;
    polkadot_sdk::frame_support::ensure!(
      !pallet_asset_conversion::Pools::<Runtime>::contains_key(pool_id),
      polkadot_sdk::sp_runtime::DispatchError::Other("Pool already exists")
    );
    super::deos_router_config::AssetConversionAdapter::ensure_lp_asset_namespace();
    let expected_lp = pallet_asset_conversion::NextPoolAssetId::<Runtime>::get().ok_or(
      polkadot_sdk::sp_runtime::DispatchError::Other("LP namespace unavailable"),
    )?;
    preflight_register_pool_lp_pair(pool_id.0, pool_id.1, expected_lp)?;
    crate::AssetConversion::create_pool(
      RuntimeOrigin::signed(who.clone()),
      alloc::boxed::Box::new(pool_id.0),
      alloc::boxed::Box::new(pool_id.1),
    )?;
    let actual = pallet_asset_conversion::Pools::<Runtime>::get(pool_id).ok_or(
      polkadot_sdk::sp_runtime::DispatchError::Other("Created pool missing"),
    )?;
    #[cfg(test)]
    let expected_lp = if FORCE_LP_IDENTITY_MISMATCH.with(|flag| flag.get()) {
      expected_lp.saturating_add(1)
    } else {
      expected_lp
    };
    polkadot_sdk::frame_support::ensure!(
      actual.lp_token == expected_lp,
      polkadot_sdk::sp_runtime::DispatchError::Other("LP identity mismatch")
    );
    #[cfg(test)]
    if FAIL_AFTER_POOL_CREATION.with(|flag| flag.get()) {
      return Err(polkadot_sdk::sp_runtime::DispatchError::Other(
        "Injected post-pool lifecycle failure",
      ));
    }
    register_pool_lp_pair(pool_id.0, pool_id.1)
  }
}

pub(crate) fn preflight_register_pool_lp_pair(
  asset1: AssetKind,
  asset2: AssetKind,
  lp_token: u32,
) -> polkadot_sdk::sp_runtime::DispatchResult {
  crate::DeosRouter::preflight_register_lp_pair(lp_token, (asset1, asset2))?;
  super::oracle_config::preflight_deos_router_pool_feeds(asset1, asset2)
}

#[polkadot_sdk::frame_support::transactional]
pub(crate) fn register_pool_lp_pair(
  asset1: AssetKind,
  asset2: AssetKind,
) -> polkadot_sdk::sp_runtime::DispatchResult {
  let pool_id =
    <Runtime as pallet_asset_conversion::Config>::PoolLocator::pool_id(&asset1, &asset2)
      .map_err(|_| polkadot_sdk::sp_runtime::DispatchError::Other("Invalid asset pair"))?;
  let pool = pallet_asset_conversion::Pools::<Runtime>::get(&pool_id).ok_or(
    polkadot_sdk::sp_runtime::DispatchError::Other("Pool not found"),
  )?;
  crate::DeosRouter::register_lp_pair(pool.lp_token, pool_id)?;
  super::oracle_config::ensure_deos_router_pool_feeds(pool_id.0, pool_id.1)
}

#[cfg(feature = "runtime-benchmarks")]
pub struct AssetConversionBenchmarkHelper;

#[cfg(feature = "runtime-benchmarks")]
impl pallet_asset_conversion::BenchmarkHelper<AssetKind> for AssetConversionBenchmarkHelper {
  fn create_pair(seed1: u32, seed2: u32) -> (AssetKind, AssetKind) {
    (
      AssetKind::Local(seed1 & primitives::MASK_INDEX),
      AssetKind::Local(seed2 & primitives::MASK_INDEX),
    )
  }
}

impl pallet_asset_conversion::Config for Runtime {
  type AssetKind = AssetKind;
  type Assets = polkadot_sdk::frame_support::traits::fungible::UnionOf<
    Balances,
    pallet_assets::Pallet<Runtime>,
    NativeOrAssetIdConverter,
    AssetKind,
    AccountId,
  >;
  type Balance = Balance;
  #[cfg(feature = "runtime-benchmarks")]
  type BenchmarkHelper = AssetConversionBenchmarkHelper;
  type HigherPrecisionBalance = polkadot_sdk::sp_core::U256;
  type LiquidityWithdrawalFee = LiquidityWithdrawalFee;
  type LPFee = XykLpFee;
  type AdminOrigin = polkadot_sdk::frame_system::EnsureNever<()>;
  type MaxSwapFee = XykLpFee;
  type MaxSwapPathLength = ConstU32<4>;
  type MintMinLiquidity = MintMinLiquidity;
  type PalletId = AssetConversionPalletId;
  type PoolAssetId = u32;
  type PoolAssets = pallet_assets::Pallet<Runtime>;
  type PoolId = (AssetKind, AssetKind);
  type PoolLocator = DeosPoolLocator;
  type PoolSetupFee = PoolSetupFee;
  type PoolSetupFeeAsset = NativeAssetId;
  type PoolSetupFeeTarget = ();
  type RuntimeEvent = RuntimeEvent;
  type WeightInfo = pallet_asset_conversion::weights::SubstrateWeight<Runtime>;
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::System;
  use polkadot_sdk::pallet_balances;

  #[test]
  fn native_issuance_separates_offset_drop_and_inactive_state() {
    use crate::tests::common::{ALICE, BOB, new_test_ext};
    use pallet_balances::{Event, InactiveIssuance, TotalIssuance};
    use polkadot_sdk::frame_support::traits::{
      fungible::{Balanced, Inspect, Unbalanced},
      tokens::{Fortitude, Precision, Preservation},
    };
    new_test_ext().execute_with(|| {
      let total = TotalIssuance::<Runtime>::get();
      assert!(!InactiveIssuance::<Runtime>::exists());
      let withdraw = || {
        <Balances as Balanced<AccountId>>::withdraw(
          &ALICE,
          1,
          Precision::Exact,
          Preservation::Preserve,
          Fortitude::Polite,
        )
        .unwrap()
      };
      System::reset_events();
      assert!(Balances::resolve(&BOB, withdraw()).is_ok());
      assert_eq!(TotalIssuance::<Runtime>::get(), total);
      assert_eq!(System::events().len(), 2);
      System::assert_last_event(RuntimeEvent::Balances(Event::Deposit {
        who: BOB,
        amount: 1,
      }));

      let absent = AccountId::new([70; 32]);
      assert!(!System::account_exists(&absent));
      let credit = Balances::resolve(&absent, withdraw()).expect_err("below ED");
      assert_eq!(TotalIssuance::<Runtime>::get(), total);
      drop(credit);
      assert_eq!(TotalIssuance::<Runtime>::get(), total - 1);
      System::assert_last_event(RuntimeEvent::Balances(Event::BurnedDebt { amount: 1 }));
      let debt = Balances::deposit(&ALICE, 1, Precision::Exact).unwrap();
      assert_eq!(TotalIssuance::<Runtime>::get(), total - 1);
      drop(debt);
      assert_eq!(TotalIssuance::<Runtime>::get(), total);
      System::assert_last_event(RuntimeEvent::Balances(Event::MintedCredit { amount: 1 }));
      assert!(!InactiveIssuance::<Runtime>::exists());

      // Direct trait control, not a public deactivation route.
      <Balances as Unbalanced<AccountId>>::deactivate(Balance::MAX);
      drop(withdraw());
      <Balances as Unbalanced<AccountId>>::deactivate(1);
      assert_eq!(InactiveIssuance::<Runtime>::get(), total);
      assert_eq!(TotalIssuance::<Runtime>::get(), total - 1);
      assert_eq!(<Balances as Inspect<AccountId>>::active_issuance(), 0);
      <Balances as Unbalanced<AccountId>>::reactivate(Balance::MAX);
      assert!(InactiveIssuance::<Runtime>::exists());
      assert_eq!(InactiveIssuance::<Runtime>::get(), 0);
      assert_eq!(
        <Balances as Inspect<AccountId>>::active_issuance(),
        total - 1
      );
    });
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_deposit_creating_proves_original_total_and_absent_account() {
    use crate::Runtime;
    use crate::tests::common::new_test_ext;
    use codec::Encode;
    use pallet_balances::TotalIssuance;
    use polkadot_sdk::{
      frame_support::traits::Currency,
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let who = AccountId::new([0x62; 32]);
    let mut ext = new_test_ext();
    let old_total = ext.execute_with(|| {
      assert!(!System::account_exists(&who));
      TotalIssuance::<Runtime>::get().encode()
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let total_key = TotalIssuance::<Runtime>::hashed_key();
    let account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&who);
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      let _ = Balances::deposit_creating(&who, ed);
    });
    ext.execute_with(|| {
      assert_ne!(TotalIssuance::<Runtime>::get().encode(), old_total);
      assert_eq!(System::account(&who).data.free, ed);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    let read =
      |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
    assert_eq!(read(&total_key).unwrap(), Some(old_total));
    assert_eq!(read(&account_key).unwrap(), None);
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_deposit_existing_proves_original_total_and_account_domains() {
    use crate::Runtime;
    use crate::tests::common::new_test_ext;
    use codec::Encode;
    use pallet_balances::TotalIssuance;
    use polkadot_sdk::{
      frame_support::{assert_ok, traits::Currency},
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let who = AccountId::new([0x75; 32]);
    let mut ext = new_test_ext();
    let (old_total, old_account) = ext.execute_with(|| {
      assert_ok!(Balances::force_set_balance(
        RuntimeOrigin::root(),
        who.clone().into(),
        2 * ed
      ));
      (
        TotalIssuance::<Runtime>::get().encode(),
        System::account(&who).encode(),
      )
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let total_key = TotalIssuance::<Runtime>::hashed_key();
    let account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&who);
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert!(Balances::deposit_into_existing(&who, 3 * ed).is_ok());
    });
    ext.execute_with(|| {
      assert_eq!(System::account(&who).data.free, 5 * ed);
      assert_ne!(TotalIssuance::<Runtime>::get().encode(), old_total);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    let read =
      |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
    assert_eq!(read(&total_key).unwrap(), Some(old_total));
    assert_eq!(read(&account_key).unwrap(), Some(old_account));
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_withdraw_proves_original_total_and_account_domains() {
    use crate::Runtime;
    use crate::tests::common::{ALICE, new_test_ext};
    use codec::Encode;
    use pallet_balances::TotalIssuance;
    use polkadot_sdk::{
      frame_support::{
        assert_ok,
        traits::{Currency, ExistenceRequirement, WithdrawReasons},
      },
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let mut ext = new_test_ext();
    let (old_total, old_account) = ext.execute_with(|| {
      (
        TotalIssuance::<Runtime>::get().encode(),
        System::account(&ALICE).encode(),
      )
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let total_key = TotalIssuance::<Runtime>::hashed_key();
    let account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_ok!(Balances::withdraw(
        &ALICE,
        ed,
        WithdrawReasons::all(),
        ExistenceRequirement::KeepAlive,
      ));
    });
    ext.execute_with(|| {
      assert_ne!(TotalIssuance::<Runtime>::get().encode(), old_total);
      assert_ne!(System::account(&ALICE).encode(), old_account);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    let read =
      |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
    assert_eq!(read(&total_key).unwrap(), Some(old_total));
    assert_eq!(read(&account_key).unwrap(), Some(old_account));
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_withdraw_allow_death_removes_fresh_account_and_proves_original_domains() {
    use crate::Runtime;
    use crate::tests::common::new_test_ext;
    use codec::Encode;
    use pallet_balances::TotalIssuance;
    use polkadot_sdk::{
      frame_support::{
        assert_ok,
        traits::{Currency, ExistenceRequirement, WithdrawReasons},
      },
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let who = AccountId::new([0x76; 32]);
    let mut ext = new_test_ext();
    let (old_total, old_account) = ext.execute_with(|| {
      assert_ok!(Balances::force_set_balance(
        RuntimeOrigin::root(),
        who.clone().into(),
        2 * ed
      ));
      (
        TotalIssuance::<Runtime>::get().encode(),
        System::account(&who).encode(),
      )
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let total_key = TotalIssuance::<Runtime>::hashed_key();
    let account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&who);
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_ok!(Balances::withdraw(
        &who,
        2 * ed,
        WithdrawReasons::all(),
        ExistenceRequirement::AllowDeath,
      ));
    });
    ext.execute_with(|| {
      assert!(!System::account_exists(&who));
      assert_ne!(TotalIssuance::<Runtime>::get().encode(), old_total);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    let read =
      |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
    assert_eq!(read(&total_key).unwrap(), Some(old_total));
    assert_eq!(read(&account_key).unwrap(), Some(old_account));
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_reactivation_proves_original_inactive_and_unproven_total_domain() {
    use crate::Runtime;
    use crate::tests::common::new_test_ext;
    use codec::Encode;
    use pallet_balances::{InactiveIssuance, TotalIssuance};
    use polkadot_sdk::{
      frame_support::traits::fungible::Unbalanced,
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let mut ext = new_test_ext();
    let (old_total, old_inactive) = ext.execute_with(|| {
      let _ = <Balances as Unbalanced<AccountId>>::deactivate(5);
      (
        TotalIssuance::<Runtime>::get().encode(),
        InactiveIssuance::<Runtime>::get().encode(),
      )
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let total_key = TotalIssuance::<Runtime>::hashed_key();
    let inactive_key = InactiveIssuance::<Runtime>::hashed_key();
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      let _ = <Balances as Unbalanced<AccountId>>::reactivate(3);
    });
    ext.execute_with(|| {
      assert_eq!(InactiveIssuance::<Runtime>::get(), 2);
      assert_eq!(TotalIssuance::<Runtime>::get().encode(), old_total);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    let read =
      |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
    assert!(read(&total_key).is_err());
    assert_eq!(read(&inactive_key).unwrap(), Some(old_inactive));
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_force_transfer_proves_original_source_and_absent_destination_accounts() {
    use crate::tests::common::{ALICE, new_test_ext};
    use codec::Encode;
    use polkadot_sdk::{
      frame_support::assert_ok,
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let who = AccountId::new([0x6e; 32]);
    let mut ext = new_test_ext();
    let old_source = ext.execute_with(|| {
      assert!(!System::account_exists(&who));
      System::account(&ALICE).encode()
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let source_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
    let dest_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&who);
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_ok!(Balances::force_transfer(
        RuntimeOrigin::root(),
        ALICE.into(),
        who.clone().into(),
        2 * ed
      ));
    });
    ext.execute_with(|| {
      assert_eq!(Balances::free_balance(&who), 2 * ed);
      assert_ne!(System::account(&ALICE).encode(), old_source);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    assert_eq!(
      read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &source_key, None, None).unwrap(),
      Some(old_source)
    );
    assert_eq!(
      read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &dest_key, None, None).unwrap(),
      None
    );
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_force_transfer_existing_destination_proves_both_accounts() {
    use crate::tests::common::{ALICE, new_test_ext};
    use codec::Encode;
    use polkadot_sdk::{
      frame_support::assert_ok,
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let dest = AccountId::new([0x7f; 32]);
    let mut ext = new_test_ext();
    let (old_source, old_dest) = ext.execute_with(|| {
      assert_ok!(Balances::force_set_balance(
        RuntimeOrigin::root(),
        dest.clone().into(),
        ed
      ));
      (
        System::account(&ALICE).encode(),
        System::account(&dest).encode(),
      )
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let source_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
    let dest_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&dest);
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_ok!(Balances::force_transfer(
        RuntimeOrigin::root(),
        ALICE.into(),
        dest.clone().into(),
        2 * ed
      ));
    });
    ext.execute_with(|| {
      assert_eq!(Balances::free_balance(&dest), 3 * ed);
      assert_ne!(System::account(&ALICE).encode(), old_source);
      assert_ne!(System::account(&dest).encode(), old_dest);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    assert_eq!(
      read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &source_key, None, None).unwrap(),
      Some(old_source)
    );
    assert_eq!(
      read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &dest_key, None, None).unwrap(),
      Some(old_dest)
    );
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_force_transfer_full_removes_fresh_source_and_creates_destination() {
    use crate::tests::common::new_test_ext;
    use codec::Encode;
    use polkadot_sdk::{
      frame_support::assert_ok,
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let source = AccountId::new([0x7a; 32]);
    let dest = AccountId::new([0x7b; 32]);
    let mut ext = new_test_ext();
    let old_source = ext.execute_with(|| {
      assert_ok!(Balances::force_set_balance(
        RuntimeOrigin::root(),
        source.clone().into(),
        2 * ed
      ));
      assert!(!System::account_exists(&dest));
      System::account(&source).encode()
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let source_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&source);
    let dest_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&dest);
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_ok!(Balances::force_transfer(
        RuntimeOrigin::root(),
        source.clone().into(),
        dest.clone().into(),
        2 * ed
      ));
    });
    ext.execute_with(|| {
      assert!(!System::account_exists(&source));
      assert_eq!(Balances::free_balance(&dest), 2 * ed);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    let read =
      |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
    assert_eq!(read(&source_key).unwrap(), Some(old_source));
    assert_eq!(read(&dest_key).unwrap(), None);
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_transfer_proves_original_source_and_absent_destination_accounts() {
    use crate::tests::common::{ALICE, new_test_ext};
    use codec::Encode;
    use polkadot_sdk::{
      frame_support::assert_ok,
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let who = AccountId::new([0x6d; 32]);
    let mut ext = new_test_ext();
    let old_source = ext.execute_with(|| {
      assert!(!System::account_exists(&who));
      System::account(&ALICE).encode()
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let source_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
    let dest_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&who);
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_ok!(Balances::transfer_allow_death(
        RuntimeOrigin::signed(ALICE),
        who.clone().into(),
        2 * ed
      ));
    });
    ext.execute_with(|| {
      assert_eq!(Balances::free_balance(&who), 2 * ed);
      assert_ne!(System::account(&ALICE).encode(), old_source);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    assert_eq!(
      read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &source_key, None, None).unwrap(),
      Some(old_source)
    );
    assert_eq!(
      read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &dest_key, None, None).unwrap(),
      None
    );
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_transfer_allow_death_existing_destination_proves_both_account_domains() {
    use crate::tests::common::{ALICE, new_test_ext};
    use codec::Encode;
    use polkadot_sdk::{
      frame_support::assert_ok,
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let dest = AccountId::new([0x6e; 32]);
    let mut ext = new_test_ext();
    let (old_source, old_dest) = ext.execute_with(|| {
      assert_ok!(Balances::force_set_balance(
        RuntimeOrigin::root(),
        dest.clone().into(),
        ed
      ));
      assert!(System::account_exists(&dest));
      (
        System::account(&ALICE).encode(),
        System::account(&dest).encode(),
      )
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let source_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
    let dest_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&dest);
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_ok!(Balances::transfer_allow_death(
        RuntimeOrigin::signed(ALICE),
        dest.clone().into(),
        2 * ed
      ));
    });
    ext.execute_with(|| {
      assert_eq!(Balances::free_balance(&dest), 3 * ed);
      assert_ne!(System::account(&ALICE).encode(), old_source);
      assert_ne!(System::account(&dest).encode(), old_dest);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    assert_eq!(
      read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &source_key, None, None).unwrap(),
      Some(old_source)
    );
    assert_eq!(
      read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &dest_key, None, None).unwrap(),
      Some(old_dest)
    );
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_transfer_allow_death_full_existing_destination_proves_both_accounts() {
    use crate::tests::common::new_test_ext;
    use codec::Encode;
    use polkadot_sdk::{
      frame_support::assert_ok,
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let source = AccountId::new([0x70; 32]);
    let dest = AccountId::new([0x71; 32]);
    let mut ext = new_test_ext();
    let (old_source, old_dest) = ext.execute_with(|| {
      assert_ok!(Balances::force_set_balance(
        RuntimeOrigin::root(),
        source.clone().into(),
        2 * ed
      ));
      assert_ok!(Balances::force_set_balance(
        RuntimeOrigin::root(),
        dest.clone().into(),
        ed
      ));
      (
        System::account(&source).encode(),
        System::account(&dest).encode(),
      )
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let source_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&source);
    let dest_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&dest);
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_ok!(Balances::transfer_allow_death(
        RuntimeOrigin::signed(source.clone()),
        dest.clone().into(),
        2 * ed
      ));
    });
    ext.execute_with(|| {
      assert!(!System::account_exists(&source));
      assert_eq!(Balances::free_balance(&dest), 3 * ed);
      assert_ne!(System::account(&dest).encode(), old_dest);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    assert_eq!(
      read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &source_key, None, None).unwrap(),
      Some(old_source)
    );
    assert_eq!(
      read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &dest_key, None, None).unwrap(),
      Some(old_dest)
    );
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_burn_proves_original_total_and_account_domains() {
    use crate::Runtime;
    use crate::tests::common::{ALICE, new_test_ext};
    use codec::Encode;
    use pallet_balances::TotalIssuance;
    use polkadot_sdk::{
      frame_support::assert_ok,
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let mut ext = new_test_ext();
    let (old_total, old_account, old_free) = ext.execute_with(|| {
      (
        TotalIssuance::<Runtime>::get().encode(),
        System::account(&ALICE).encode(),
        Balances::free_balance(&ALICE),
      )
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let total_key = TotalIssuance::<Runtime>::hashed_key();
    let account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_ok!(Balances::burn(RuntimeOrigin::signed(ALICE), ed, true));
    });
    ext.execute_with(|| {
      assert_eq!(Balances::free_balance(&ALICE), old_free - ed);
      assert_ne!(TotalIssuance::<Runtime>::get().encode(), old_total);
      assert_ne!(System::account(&ALICE).encode(), old_account);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    let read =
      |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
    assert_eq!(read(&total_key).unwrap(), Some(old_total));
    assert_eq!(read(&account_key).unwrap(), Some(old_account));
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_burn_allow_death_removes_fresh_account_and_proves_original_domains() {
    use crate::tests::common::new_test_ext;
    use codec::Encode;
    use polkadot_sdk::{
      frame_support::assert_ok,
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let who = AccountId::new([0x72; 32]);
    let mut ext = new_test_ext();
    let (old_account, old_total) = ext.execute_with(|| {
      assert_ok!(Balances::force_set_balance(
        RuntimeOrigin::root(),
        who.clone().into(),
        2 * ed
      ));
      (System::account(&who).encode(), Balances::total_issuance())
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&who);
    let total_key = pallet_balances::TotalIssuance::<Runtime>::hashed_key();
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_ok!(Balances::burn(
        RuntimeOrigin::signed(who.clone()),
        2 * ed,
        false
      ));
    });
    ext.execute_with(|| {
      assert_eq!(Balances::free_balance(&who), 0);
      assert!(!System::account_exists(&who));
      assert_eq!(Balances::total_issuance(), old_total.saturating_sub(2 * ed));
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    assert_eq!(
      read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &account_key, None, None).unwrap(),
      Some(old_account)
    );
    assert_eq!(
      read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &total_key, None, None).unwrap(),
      Some(old_total.encode())
    );
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_transfer_allow_death_removes_fresh_source_and_creates_destination() {
    use crate::tests::common::new_test_ext;
    use codec::Encode;
    use polkadot_sdk::{
      frame_support::assert_ok,
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let source = AccountId::new([0x73; 32]);
    let dest = AccountId::new([0x74; 32]);
    let mut ext = new_test_ext();
    let old_source = ext.execute_with(|| {
      assert_ok!(Balances::force_set_balance(
        RuntimeOrigin::root(),
        source.clone().into(),
        2 * ed
      ));
      assert!(!System::account_exists(&dest));
      System::account(&source).encode()
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let source_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&source);
    let dest_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&dest);
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_ok!(Balances::transfer_allow_death(
        RuntimeOrigin::signed(source.clone()),
        dest.clone().into(),
        2 * ed
      ));
    });
    ext.execute_with(|| {
      assert!(!System::account_exists(&source));
      assert_eq!(Balances::free_balance(&dest), 2 * ed);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    assert_eq!(
      read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &source_key, None, None).unwrap(),
      Some(old_source)
    );
    assert_eq!(
      read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &dest_key, None, None).unwrap(),
      None
    );
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_transfer_keep_alive_proves_original_source_and_absent_destination_accounts() {
    use crate::tests::common::{ALICE, new_test_ext};
    use codec::Encode;
    use polkadot_sdk::{
      frame_support::assert_ok,
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let who = AccountId::new([0x6e; 32]);
    let mut ext = new_test_ext();
    let old_source = ext.execute_with(|| {
      assert!(!System::account_exists(&who));
      System::account(&ALICE).encode()
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let source_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
    let dest_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&who);
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_ok!(Balances::transfer_keep_alive(
        RuntimeOrigin::signed(ALICE),
        who.clone().into(),
        2 * ed
      ));
    });
    ext.execute_with(|| {
      assert_eq!(Balances::free_balance(&who), 2 * ed);
      assert_ne!(System::account(&ALICE).encode(), old_source);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    assert_eq!(
      read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &source_key, None, None).unwrap(),
      Some(old_source)
    );
    assert_eq!(
      read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &dest_key, None, None).unwrap(),
      None
    );
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_transfer_keep_alive_existing_destination_proves_both_accounts() {
    use crate::tests::common::{ALICE, new_test_ext};
    use codec::Encode;
    use polkadot_sdk::{
      frame_support::assert_ok,
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let dest = AccountId::new([0x6f; 32]);
    let mut ext = new_test_ext();
    let (old_source, old_dest) = ext.execute_with(|| {
      assert_ok!(Balances::force_set_balance(
        RuntimeOrigin::root(),
        dest.clone().into(),
        ed
      ));
      assert!(System::account_exists(&dest));
      (
        System::account(&ALICE).encode(),
        System::account(&dest).encode(),
      )
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let source_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
    let dest_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&dest);
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_ok!(Balances::transfer_keep_alive(
        RuntimeOrigin::signed(ALICE),
        dest.clone().into(),
        2 * ed
      ));
    });
    ext.execute_with(|| {
      assert_eq!(Balances::free_balance(&dest), 3 * ed);
      assert_ne!(System::account(&ALICE).encode(), old_source);
      assert_ne!(System::account(&dest).encode(), old_dest);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    assert_eq!(
      read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &source_key, None, None).unwrap(),
      Some(old_source)
    );
    assert_eq!(
      read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &dest_key, None, None).unwrap(),
      Some(old_dest)
    );
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_transfer_all_proves_original_source_and_absent_destination_accounts() {
    use crate::tests::common::{ALICE, new_test_ext};
    use codec::Encode;
    use polkadot_sdk::{
      frame_support::assert_ok,
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let who = AccountId::new([0x6f; 32]);
    let mut ext = new_test_ext();
    let (old_source, old_free) = ext.execute_with(|| {
      assert!(!System::account_exists(&who));
      (
        System::account(&ALICE).encode(),
        Balances::free_balance(&ALICE),
      )
    });
    assert!(old_free > 0);
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let source_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
    let dest_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&who);
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_ok!(Balances::transfer_all(
        RuntimeOrigin::signed(ALICE),
        who.clone().into(),
        false
      ));
    });
    ext.execute_with(|| {
      assert_eq!(Balances::free_balance(&ALICE), 0);
      assert_eq!(Balances::free_balance(&who), old_free);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    assert_eq!(
      read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &source_key, None, None).unwrap(),
      Some(old_source)
    );
    assert_eq!(
      read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &dest_key, None, None).unwrap(),
      None
    );
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_transfer_all_existing_destination_proves_both_accounts() {
    use crate::tests::common::{ALICE, new_test_ext};
    use codec::Encode;
    use polkadot_sdk::{
      frame_support::assert_ok,
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let dest = AccountId::new([0x7e; 32]);
    let mut ext = new_test_ext();
    let (old_source, old_dest, old_free) = ext.execute_with(|| {
      assert_ok!(Balances::force_set_balance(
        RuntimeOrigin::root(),
        dest.clone().into(),
        ed
      ));
      let old_free = Balances::free_balance(&ALICE);
      assert!(old_free > 0);
      (
        System::account(&ALICE).encode(),
        System::account(&dest).encode(),
        old_free,
      )
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let source_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
    let dest_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&dest);
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_ok!(Balances::transfer_all(
        RuntimeOrigin::signed(ALICE),
        dest.clone().into(),
        false
      ));
    });
    ext.execute_with(|| {
      assert_eq!(Balances::free_balance(&ALICE), 0);
      assert_eq!(Balances::free_balance(&dest), old_free + ed);
      assert_ne!(System::account(&ALICE).encode(), old_source);
      assert_ne!(System::account(&dest).encode(), old_dest);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    assert_eq!(
      read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &source_key, None, None).unwrap(),
      Some(old_source)
    );
    assert_eq!(
      read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &dest_key, None, None).unwrap(),
      Some(old_dest)
    );
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_transfer_all_keep_alive_proves_original_source_and_absent_destination_accounts() {
    use crate::tests::common::{ALICE, new_test_ext};
    use codec::Encode;
    use polkadot_sdk::{
      frame_support::assert_ok,
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let who = AccountId::new([0x7c; 32]);
    let mut ext = new_test_ext();
    let (old_source, old_free) = ext.execute_with(|| {
      assert!(!System::account_exists(&who));
      (
        System::account(&ALICE).encode(),
        Balances::free_balance(&ALICE),
      )
    });
    assert!(old_free > ed);
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let source_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
    let dest_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&who);
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_ok!(Balances::transfer_all(
        RuntimeOrigin::signed(ALICE),
        who.clone().into(),
        true
      ));
    });
    ext.execute_with(|| {
      assert_eq!(Balances::free_balance(&ALICE), ed);
      assert_eq!(Balances::free_balance(&who), old_free - ed);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    let read =
      |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
    assert_eq!(read(&source_key).unwrap(), Some(old_source));
    assert_eq!(read(&dest_key).unwrap(), None);
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_transfer_all_keep_alive_existing_destination_proves_both_accounts() {
    use crate::tests::common::{ALICE, new_test_ext};
    use codec::Encode;
    use polkadot_sdk::{
      frame_support::assert_ok,
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let dest = AccountId::new([0x7d; 32]);
    let mut ext = new_test_ext();
    let (old_source, old_dest, old_free) = ext.execute_with(|| {
      assert_ok!(Balances::force_set_balance(
        RuntimeOrigin::root(),
        dest.clone().into(),
        ed
      ));
      let old_free = Balances::free_balance(&ALICE);
      assert!(old_free > ed);
      (
        System::account(&ALICE).encode(),
        System::account(&dest).encode(),
        old_free,
      )
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let source_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
    let dest_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&dest);
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_ok!(Balances::transfer_all(
        RuntimeOrigin::signed(ALICE),
        dest.clone().into(),
        true
      ));
    });
    ext.execute_with(|| {
      assert_eq!(Balances::free_balance(&ALICE), ed);
      assert_eq!(Balances::free_balance(&dest), old_free);
      assert_ne!(System::account(&ALICE).encode(), old_source);
      assert_ne!(System::account(&dest).encode(), old_dest);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    assert_eq!(
      read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &source_key, None, None).unwrap(),
      Some(old_source)
    );
    assert_eq!(
      read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &dest_key, None, None).unwrap(),
      Some(old_dest)
    );
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_force_set_balance_proves_original_account_and_total_domains() {
    use crate::tests::common::{ALICE, new_test_ext};
    use codec::Encode;
    use polkadot_sdk::{
      frame_support::assert_ok,
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let mut ext = new_test_ext();
    let (old_account, old_total, new_free) = ext.execute_with(|| {
      let new_free = Balances::free_balance(&ALICE).saturating_add(2 * ed);
      (
        System::account(&ALICE).encode(),
        Balances::total_issuance(),
        new_free,
      )
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
    let total_key = pallet_balances::TotalIssuance::<Runtime>::hashed_key();
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_ok!(Balances::force_set_balance(
        RuntimeOrigin::root(),
        ALICE.into(),
        new_free
      ));
    });
    ext.execute_with(|| {
      assert_eq!(Balances::free_balance(&ALICE), new_free);
      assert_ne!(System::account(&ALICE).encode(), old_account);
      assert_ne!(Balances::total_issuance(), old_total);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    assert_eq!(
      read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &account_key, None, None).unwrap(),
      Some(old_account)
    );
    assert_eq!(
      read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &total_key, None, None).unwrap(),
      Some(old_total.encode())
    );
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_force_set_balance_creating_authenticates_prior_account_absence_and_total() {
    use crate::tests::common::new_test_ext;
    use codec::Encode;
    use polkadot_sdk::{
      frame_support::assert_ok,
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let who = AccountId::new([0x70; 32]);
    let mut ext = new_test_ext();
    let old_total = ext.execute_with(|| {
      assert!(!System::account_exists(&who));
      Balances::total_issuance()
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&who);
    let total_key = pallet_balances::TotalIssuance::<Runtime>::hashed_key();
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_ok!(Balances::force_set_balance(
        RuntimeOrigin::root(),
        who.clone().into(),
        2 * ed
      ));
    });
    ext.execute_with(|| {
      assert_eq!(Balances::free_balance(&who), 2 * ed);
      assert_eq!(Balances::total_issuance(), old_total.saturating_add(2 * ed));
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    assert_eq!(
      read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &account_key, None, None).unwrap(),
      None
    );
    assert_eq!(
      read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &total_key, None, None).unwrap(),
      Some(old_total.encode())
    );
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_force_set_balance_wipeout_below_ed_proves_original_account_and_total_domains() {
    use crate::tests::common::new_test_ext;
    use codec::Encode;
    use polkadot_sdk::{
      frame_support::assert_ok,
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let who = AccountId::new([0x71; 32]);
    let mut ext = new_test_ext();
    let (old_account, old_total) = ext.execute_with(|| {
      assert_ok!(Balances::force_set_balance(
        RuntimeOrigin::root(),
        who.clone().into(),
        2 * ed
      ));
      (System::account(&who).encode(), Balances::total_issuance())
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&who);
    let total_key = pallet_balances::TotalIssuance::<Runtime>::hashed_key();
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_ok!(Balances::force_set_balance(
        RuntimeOrigin::root(),
        who.clone().into(),
        ed.saturating_sub(1)
      ));
    });
    ext.execute_with(|| {
      assert_eq!(Balances::free_balance(&who), 0);
      assert_eq!(Balances::total_issuance(), old_total.saturating_sub(2 * ed));
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    assert_eq!(
      read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &account_key, None, None).unwrap(),
      Some(old_account)
    );
    assert_eq!(
      read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &total_key, None, None).unwrap(),
      Some(old_total.encode())
    );
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_force_adjust_total_issuance_decrease_saturates_and_recovers_original_total() {
    use crate::tests::common::new_test_ext;
    use codec::Encode;
    use pallet_balances::{AdjustmentDirection, TotalIssuance};
    use polkadot_sdk::{
      frame_support::assert_ok,
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let mut ext = new_test_ext();
    let old_total = ext.execute_with(|| Balances::total_issuance());
    assert!(old_total > 0);
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let total_key = TotalIssuance::<Runtime>::hashed_key();
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_ok!(Balances::force_adjust_total_issuance(
        RuntimeOrigin::root(),
        AdjustmentDirection::Decrease,
        u128::MAX
      ));
    });
    ext.execute_with(|| {
      assert_eq!(Balances::total_issuance(), 0);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    assert_eq!(
      read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &total_key, None, None).unwrap(),
      Some(old_total.encode())
    );
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_force_adjust_decrease_refusal_recovers_total_and_inactive_domains() {
    use crate::tests::common::new_test_ext;
    use codec::Encode;
    use pallet_balances::{AdjustmentDirection, InactiveIssuance, TotalIssuance};
    use polkadot_sdk::{
      frame_support::assert_noop,
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let mut ext = new_test_ext();
    let (old_total, old_inactive) = ext.execute_with(|| {
      Balances::deactivate(5);
      (
        Balances::total_issuance(),
        InactiveIssuance::<Runtime>::get(),
      )
    });
    assert_eq!(old_inactive, 5);
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let total_key = TotalIssuance::<Runtime>::hashed_key();
    let inactive_key = InactiveIssuance::<Runtime>::hashed_key();
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_noop!(
        Balances::force_adjust_total_issuance(
          RuntimeOrigin::root(),
          AdjustmentDirection::Decrease,
          u128::MAX
        ),
        pallet_balances::Error::<Runtime>::IssuanceDeactivated
      );
    });
    ext.execute_with(|| {
      assert_eq!(Balances::total_issuance(), old_total);
      assert_eq!(InactiveIssuance::<Runtime>::get(), old_inactive);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    assert_eq!(
      read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &total_key, None, None).unwrap(),
      Some(old_total.encode())
    );
    assert_eq!(
      read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &inactive_key, None, None).unwrap(),
      Some(old_inactive.encode())
    );
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_upgrade_accounts_legacy_flags_proves_original_account_domain() {
    use crate::tests::common::{ALICE, BOB, new_test_ext};
    use codec::Encode;
    use polkadot_sdk::{
      frame_support::assert_ok,
      pallet_balances::ExtraFlags,
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let mut ext = new_test_ext();
    let old_account = ext.execute_with(|| {
      polkadot_sdk::frame_system::Account::<Runtime>::mutate(&ALICE, |account| {
        account.data.flags = ExtraFlags::old_logic();
        account.data.reserved = ed;
        account.providers = 0;
        account.consumers = 0;
        account.sufficients = 0;
      });
      assert!(!System::account(&ALICE).data.flags.is_new_logic());
      assert_eq!(System::account(&ALICE).data.reserved, ed);
      System::account(&ALICE).encode()
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_ok!(Balances::upgrade_accounts(
        RuntimeOrigin::signed(BOB),
        vec![ALICE]
      ));
    });
    ext.execute_with(|| {
      let account = System::account(&ALICE);
      assert!(account.data.flags.is_new_logic());
      assert_eq!(account.providers, 1);
      assert_eq!(account.consumers, 1);
      assert_ne!(account.encode(), old_account);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    assert_eq!(
      read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &account_key, None, None).unwrap(),
      Some(old_account)
    );
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_upgrade_accounts_existing_provider_adds_consumer_and_proves_original_account_domain() {
    use crate::tests::common::{ALICE, BOB, new_test_ext};
    use codec::Encode;
    use polkadot_sdk::{
      frame_support::assert_ok,
      pallet_balances::ExtraFlags,
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let mut ext = new_test_ext();
    let old_account = ext.execute_with(|| {
      polkadot_sdk::frame_system::Account::<Runtime>::mutate(&ALICE, |account| {
        account.data.flags = ExtraFlags::old_logic();
        account.data.reserved = ed;
        account.providers = 1;
        account.consumers = 0;
        account.sufficients = 0;
      });
      assert!(!System::account(&ALICE).data.flags.is_new_logic());
      assert_eq!(System::account(&ALICE).providers, 1);
      assert_eq!(System::account(&ALICE).consumers, 0);
      System::account(&ALICE).encode()
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_ok!(Balances::upgrade_accounts(
        RuntimeOrigin::signed(BOB),
        vec![ALICE]
      ));
    });
    ext.execute_with(|| {
      let account = System::account(&ALICE);
      assert!(account.data.flags.is_new_logic());
      assert_eq!(account.providers, 1);
      assert_eq!(account.consumers, 1);
      assert_ne!(account.encode(), old_account);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    assert_eq!(
      read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &account_key, None, None).unwrap(),
      Some(old_account)
    );
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_upgrade_accounts_legacy_zero_free_tops_up_to_ed_and_proves_original_account() {
    use crate::tests::common::{ALICE, BOB, new_test_ext};
    use codec::Encode;
    use polkadot_sdk::{
      frame_support::assert_ok,
      pallet_balances::ExtraFlags,
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let mut ext = new_test_ext();
    let old_account = ext.execute_with(|| {
      polkadot_sdk::frame_system::Account::<Runtime>::mutate(&ALICE, |account| {
        account.data.flags = ExtraFlags::old_logic();
        account.data.free = 0;
        account.data.reserved = ed;
        account.data.frozen = 0;
        account.providers = 0;
        account.consumers = 0;
        account.sufficients = 0;
      });
      assert!(!System::account(&ALICE).data.flags.is_new_logic());
      assert_eq!(System::account(&ALICE).data.free, 0);
      System::account(&ALICE).encode()
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_ok!(Balances::upgrade_accounts(
        RuntimeOrigin::signed(BOB),
        vec![ALICE]
      ));
    });
    ext.execute_with(|| {
      let account = System::account(&ALICE);
      assert!(account.data.flags.is_new_logic());
      assert_eq!(account.data.free, ed);
      assert_eq!(account.providers, 1);
      assert_eq!(account.consumers, 1);
      assert_ne!(account.encode(), old_account);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    assert_eq!(
      read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &account_key, None, None).unwrap(),
      Some(old_account)
    );
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_upgrade_accounts_frozen_reserve_skips_reference_changes_and_proves_original_account_domain()
   {
    use crate::tests::common::{ALICE, BOB, new_test_ext};
    use codec::Encode;
    use polkadot_sdk::{
      frame_support::assert_ok,
      pallet_balances::ExtraFlags,
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let mut ext = new_test_ext();
    let old_account = ext.execute_with(|| {
      polkadot_sdk::frame_system::Account::<Runtime>::mutate(&ALICE, |account| {
        account.data.flags = ExtraFlags::old_logic();
        account.data.reserved = ed;
        account.data.frozen = ed;
        account.providers = 0;
        account.consumers = 0;
        account.sufficients = 0;
      });
      assert!(!System::account(&ALICE).data.flags.is_new_logic());
      assert_eq!(System::account(&ALICE).data.frozen, ed);
      System::account(&ALICE).encode()
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_ok!(Balances::upgrade_accounts(
        RuntimeOrigin::signed(BOB),
        vec![ALICE]
      ));
    });
    ext.execute_with(|| {
      let account = System::account(&ALICE);
      assert!(account.data.flags.is_new_logic());
      assert_eq!(account.providers, 0);
      assert_eq!(account.consumers, 0);
      assert_ne!(account.encode(), old_account);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    assert_eq!(
      read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &account_key, None, None).unwrap(),
      Some(old_account)
    );
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_upgrade_accounts_zero_reserve_skips_and_proves_original_account() {
    use crate::tests::common::{ALICE, BOB, new_test_ext};
    use codec::Encode;
    use polkadot_sdk::{
      frame_support::assert_ok,
      pallet_balances::ExtraFlags,
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let mut ext = new_test_ext();
    let old_account = ext.execute_with(|| {
      polkadot_sdk::frame_system::Account::<Runtime>::mutate(&ALICE, |account| {
        account.data.flags = ExtraFlags::old_logic();
        account.data.reserved = 0;
        account.data.frozen = 0;
        account.providers = 0;
        account.consumers = 0;
        account.sufficients = 0;
      });
      assert!(!System::account(&ALICE).data.flags.is_new_logic());
      System::account(&ALICE).encode()
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_ok!(Balances::upgrade_accounts(
        RuntimeOrigin::signed(BOB),
        vec![ALICE]
      ));
    });
    ext.execute_with(|| {
      let account = System::account(&ALICE);
      assert!(account.data.flags.is_new_logic());
      assert_eq!(account.providers, 0);
      assert_eq!(account.consumers, 0);
      assert_ne!(account.encode(), old_account);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    assert_eq!(
      read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &account_key, None, None).unwrap(),
      Some(old_account)
    );
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_force_adjust_total_issuance_proves_original_total_domain() {
    use crate::tests::common::new_test_ext;
    use codec::Encode;
    use pallet_balances::{AdjustmentDirection, TotalIssuance};
    use polkadot_sdk::{
      frame_support::assert_ok,
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let mut ext = new_test_ext();
    let old_total = ext.execute_with(|| Balances::total_issuance());
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let total_key = TotalIssuance::<Runtime>::hashed_key();
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_ok!(Balances::force_adjust_total_issuance(
        RuntimeOrigin::root(),
        AdjustmentDirection::Increase,
        5
      ));
    });
    ext.execute_with(|| {
      assert_eq!(Balances::total_issuance(), old_total.saturating_add(5));
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    assert_eq!(
      read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &total_key, None, None).unwrap(),
      Some(old_total.encode())
    );
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_first_inactive_issuance_proves_original_total_and_absent_inactive() {
    use crate::Runtime;
    use crate::tests::common::new_test_ext;
    use codec::Encode;
    use pallet_balances::{InactiveIssuance, TotalIssuance};
    use polkadot_sdk::{
      frame_support::traits::fungible::Unbalanced,
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let mut ext = new_test_ext();
    let old_total = ext.execute_with(|| {
      assert!(!InactiveIssuance::<Runtime>::exists());
      TotalIssuance::<Runtime>::get().encode()
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let total_key = TotalIssuance::<Runtime>::hashed_key();
    let inactive_key = InactiveIssuance::<Runtime>::hashed_key();
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      let _ = <Balances as Unbalanced<AccountId>>::deactivate(5);
    });
    ext.execute_with(|| {
      assert_eq!(InactiveIssuance::<Runtime>::get(), 5);
      assert_eq!(TotalIssuance::<Runtime>::get().encode(), old_total);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    let read =
      |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
    assert_eq!(read(&total_key).unwrap(), Some(old_total));
    assert_eq!(read(&inactive_key).unwrap(), None);
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_issuance_update_proves_original_total_and_inactive_domain() {
    use crate::Runtime;
    use crate::tests::common::new_test_ext;
    use codec::Encode;
    use pallet_balances::{InactiveIssuance, TotalIssuance};
    use polkadot_sdk::{
      frame_support::traits::{StorageInfoTrait, fungible::Unbalanced},
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let mut ext = new_test_ext();
    let (old_total, old_inactive) = ext.execute_with(|| {
      let total = TotalIssuance::<Runtime>::get();
      <Balances as Unbalanced<AccountId>>::deactivate(5);
      let inactive = InactiveIssuance::<Runtime>::get();
      assert_eq!((total, inactive), (TotalIssuance::<Runtime>::get(), 5));
      (total, inactive)
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let total_key = TotalIssuance::<Runtime>::hashed_key();
    let inactive_key = InactiveIssuance::<Runtime>::hashed_key();
    let info = <crate::AllPalletsWithSystem as StorageInfoTrait>::storage_info();
    let max_size = |name: &[u8]| {
      info
        .iter()
        .find(|info| info.pallet_name == b"Balances" && info.storage_name == name)
        .and_then(|info| info.max_size)
    };
    assert_eq!(max_size(b"TotalIssuance"), Some(16));
    assert_eq!(max_size(b"InactiveIssuance"), Some(16));
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      <Balances as Unbalanced<AccountId>>::deactivate(7);
    });
    ext.execute_with(|| {
      assert_eq!(InactiveIssuance::<Runtime>::get(), 12);
      assert_eq!(TotalIssuance::<Runtime>::get(), old_total);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    let read = |key: &[u8]| {
      read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None).unwrap()
    };
    assert_eq!(read(&total_key), Some(old_total.encode()));
    assert_eq!(read(&inactive_key), Some(old_inactive.encode()));
  }

  #[test]
  fn native_lock_count_is_weak_and_only_the_maximum_changes_frozen() {
    use crate::tests::common::{ALICE, new_test_ext};
    use codec::Encode;
    use pallet_balances::{Event, Freezes, Locks};
    use polkadot_sdk::frame_support::{
      assert_ok,
      traits::{LockableCurrency, ReservableCurrency, VariantCount, WithdrawReasons},
    };
    new_test_ext().execute_with(|| {
      assert_eq!(
        <crate::RuntimeFreezeReason as VariantCount>::VARIANT_COUNT,
        0
      );
      assert_eq!(Freezes::<Runtime>::hashed_key_for(ALICE).len(), 80);
      assert_eq!(Locks::<Runtime>::hashed_key_for(ALICE).len(), 80);
      let reasons = WithdrawReasons::all();
      assert_ok!(Balances::reserve(&ALICE, 1));
      System::reset_events();
      for i in 0u64..64 {
        Balances::set_lock(i.to_le_bytes(), &ALICE, 10, reasons);
        if matches!(i, 49 | 50 | 63) {
          let locks = Locks::<Runtime>::get(ALICE);
          assert_eq!(locks.len(), i as usize + 1);
          assert_eq!(
            locks.encoded_size(),
            25 * locks.len() + 1 + usize::from(i == 63)
          );
        }
      }
      let last = 63u64.to_le_bytes();
      Balances::extend_lock(last, &ALICE, 17, reasons);
      Balances::extend_lock(last, &ALICE, 12, reasons);
      assert_eq!(System::account(ALICE).data.frozen, 17);
      assert_eq!(Locks::<Runtime>::get(ALICE).len(), 64);
      Balances::set_lock(last, &ALICE, 0, reasons);
      assert_eq!(System::account(ALICE).data.frozen, 10);
      for i in 0u64..63 {
        Balances::remove_lock(i.to_le_bytes(), &ALICE);
      }
      assert!(!Locks::<Runtime>::contains_key(ALICE));
      assert!(!Freezes::<Runtime>::contains_key(ALICE));
      assert_eq!(System::account(ALICE).data.frozen, 0);
      assert_eq!(System::consumers(&ALICE), 1);
      let changes: Vec<_> = System::events().into_iter().map(|r| r.event).collect();
      assert_eq!(
        changes,
        vec![
          RuntimeEvent::Balances(Event::Locked {
            who: ALICE,
            amount: 10
          }),
          RuntimeEvent::Balances(Event::Locked {
            who: ALICE,
            amount: 7
          }),
          RuntimeEvent::Balances(Event::Unlocked {
            who: ALICE,
            amount: 7
          }),
          RuntimeEvent::Balances(Event::Unlocked {
            who: ALICE,
            amount: 10
          }),
        ]
      );
      assert_eq!(Balances::unreserve(&ALICE, 1), 0);
      assert_eq!(System::consumers(&ALICE), 0);
    });
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_lock_update_proves_original_locks_and_domain() {
    use crate::tests::common::{ALICE, new_test_ext};
    use codec::Encode;
    use pallet_balances::Locks;
    use polkadot_sdk::{
      frame_support::traits::{LockableCurrency, StorageInfoTrait, WithdrawReasons},
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let mut ext = new_test_ext();
    ext.execute_with(|| {
      Balances::set_lock(*b"lock-one", &ALICE, 10, WithdrawReasons::all());
    });
    ext.commit_all().unwrap();
    let old_locks = ext.execute_with(|| Locks::<Runtime>::get(&ALICE).encode());
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let key = Locks::<Runtime>::hashed_key_for(&ALICE);
    assert_eq!(key.len(), 80);
    let info = <crate::AllPalletsWithSystem as StorageInfoTrait>::storage_info();
    let max_size = info
      .iter()
      .find(|info| info.pallet_name == b"Balances" && info.storage_name == b"Locks")
      .and_then(|info| info.max_size);
    assert_eq!(max_size, Some(1299));
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      Balances::set_lock(*b"lock-two", &ALICE, 20, WithdrawReasons::all());
    });
    ext.execute_with(|| {
      assert_ne!(Locks::<Runtime>::get(&ALICE).encode(), old_locks);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    assert_eq!(
      read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &key, None, None).unwrap(),
      Some(old_locks)
    );
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_last_lock_removal_proves_original_locks_and_absence() {
    use crate::tests::common::{ALICE, new_test_ext};
    use codec::Encode;
    use pallet_balances::Locks;
    use polkadot_sdk::{
      frame_support::traits::{LockableCurrency, WithdrawReasons},
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let mut ext = new_test_ext();
    let old_locks = ext.execute_with(|| {
      Balances::set_lock(*b"lock-one", &ALICE, 10, WithdrawReasons::all());
      Locks::<Runtime>::get(&ALICE).encode()
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let key = Locks::<Runtime>::hashed_key_for(&ALICE);
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      Balances::set_lock(*b"lock-one", &ALICE, 0, WithdrawReasons::all());
    });
    ext.execute_with(|| {
      assert!(Locks::<Runtime>::get(&ALICE).is_empty());
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    assert_eq!(
      read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &key, None, None).unwrap(),
      Some(old_locks)
    );
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_nonlast_lock_removal_proves_original_vector_and_preserves_second_lock() {
    use crate::tests::common::{ALICE, new_test_ext};
    use codec::Encode;
    use pallet_balances::Locks;
    use polkadot_sdk::{
      frame_support::traits::{LockableCurrency, WithdrawReasons},
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let mut ext = new_test_ext();
    let old_locks = ext.execute_with(|| {
      Balances::set_lock(*b"lock-one", &ALICE, 10, WithdrawReasons::all());
      Balances::set_lock(*b"lock-two", &ALICE, 20, WithdrawReasons::all());
      Locks::<Runtime>::get(&ALICE).encode()
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let key = Locks::<Runtime>::hashed_key_for(&ALICE);
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      Balances::set_lock(*b"lock-one", &ALICE, 0, WithdrawReasons::all());
    });
    ext.execute_with(|| {
      let locks = Locks::<Runtime>::get(&ALICE);
      assert_eq!(locks.len(), 1);
      assert_eq!(locks[0].id, *b"lock-two");
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    assert_eq!(
      read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &key, None, None).unwrap(),
      Some(old_locks)
    );
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_first_lock_authenticates_prior_locks_absence() {
    use crate::tests::common::{ALICE, new_test_ext};
    use pallet_balances::Locks;
    use polkadot_sdk::{
      frame_support::traits::{LockableCurrency, WithdrawReasons},
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let mut ext = new_test_ext();
    ext.execute_with(|| {
      assert!(Locks::<Runtime>::get(&ALICE).is_empty());
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let key = Locks::<Runtime>::hashed_key_for(&ALICE);
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      Balances::set_lock(*b"lock-one", &ALICE, 10, WithdrawReasons::all());
    });
    ext.execute_with(|| {
      assert_eq!(Locks::<Runtime>::get(&ALICE).len(), 1);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    assert_eq!(
      read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &key, None, None).unwrap(),
      None
    );
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_lock_extend_proves_original_locks_and_domain() {
    use crate::tests::common::{ALICE, new_test_ext};
    use codec::Encode;
    use pallet_balances::Locks;
    use polkadot_sdk::{
      frame_support::traits::{LockableCurrency, StorageInfoTrait, WithdrawReasons},
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let mut ext = new_test_ext();
    ext.execute_with(|| {
      Balances::set_lock(*b"lock-one", &ALICE, 10, WithdrawReasons::all());
    });
    ext.commit_all().unwrap();
    let old_locks = ext.execute_with(|| Locks::<Runtime>::get(&ALICE).encode());
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let key = Locks::<Runtime>::hashed_key_for(&ALICE);
    assert_eq!(key.len(), 80);
    let info = <crate::AllPalletsWithSystem as StorageInfoTrait>::storage_info();
    let max_size = info
      .iter()
      .find(|info| info.pallet_name == b"Balances" && info.storage_name == b"Locks")
      .and_then(|info| info.max_size);
    assert_eq!(max_size, Some(1299));
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      Balances::extend_lock(*b"lock-one", &ALICE, 15, WithdrawReasons::all());
    });
    ext.execute_with(|| {
      assert_ne!(Locks::<Runtime>::get(&ALICE).encode(), old_locks);
      assert_eq!(Locks::<Runtime>::get(&ALICE)[0].amount, 15);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    assert_eq!(
      read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &key, None, None).unwrap(),
      Some(old_locks)
    );
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_set_lock_replacement_proves_original_locks_and_preserved_second_lock() {
    use crate::tests::common::{ALICE, new_test_ext};
    use codec::Encode;
    use pallet_balances::Locks;
    use polkadot_sdk::{
      frame_support::traits::{LockableCurrency, WithdrawReasons},
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let mut ext = new_test_ext();
    ext.execute_with(|| {
      Balances::set_lock(*b"lock-one", &ALICE, 10, WithdrawReasons::all());
      Balances::set_lock(*b"lock-two", &ALICE, 5, WithdrawReasons::all());
    });
    ext.commit_all().unwrap();
    let old_locks = ext.execute_with(|| Locks::<Runtime>::get(&ALICE).encode());
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let key = Locks::<Runtime>::hashed_key_for(&ALICE);
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      Balances::set_lock(*b"lock-one", &ALICE, 25, WithdrawReasons::all());
    });
    ext.execute_with(|| {
      let locks = Locks::<Runtime>::get(&ALICE);
      assert_eq!(locks.len(), 2);
      assert_eq!(locks[0].amount, 25);
      assert_eq!(locks[1].amount, 5);
      assert_ne!(locks.encode(), old_locks);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    assert_eq!(
      read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &key, None, None).unwrap(),
      Some(old_locks)
    );
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_extend_lock_first_authenticates_prior_locks_absence() {
    use crate::tests::common::{ALICE, new_test_ext};
    use pallet_balances::Locks;
    use polkadot_sdk::{
      frame_support::traits::{LockableCurrency, WithdrawReasons},
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let mut ext = new_test_ext();
    ext.execute_with(|| {
      assert!(!Locks::<Runtime>::contains_key(&ALICE));
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let key = Locks::<Runtime>::hashed_key_for(&ALICE);
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      Balances::extend_lock(*b"lock-one", &ALICE, 10, WithdrawReasons::all());
    });
    ext.execute_with(|| {
      let locks = Locks::<Runtime>::get(&ALICE);
      assert_eq!(locks.len(), 1);
      assert_eq!(locks[0].amount, 10);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    assert_eq!(
      read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &key, None, None).unwrap(),
      None
    );
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_unnamed_unreserve_proves_original_account_domain() {
    use crate::tests::common::{ALICE, new_test_ext};
    use codec::Encode;
    use polkadot_sdk::{
      frame_support::{assert_ok, traits::ReservableCurrency},
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let mut ext = new_test_ext();
    let old_account = ext.execute_with(|| {
      assert_ok!(Balances::reserve(&ALICE, ed));
      System::account(&ALICE).encode()
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_eq!(Balances::unreserve(&ALICE, ed), 0);
    });
    ext.execute_with(|| {
      assert_eq!(Balances::reserved_balance(&ALICE), 0);
      assert_ne!(System::account(&ALICE).encode(), old_account);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    assert_eq!(
      read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &key, None, None).unwrap(),
      Some(old_account)
    );
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_partial_unnamed_unreserve_proves_original_account_domain() {
    use crate::tests::common::{ALICE, new_test_ext};
    use codec::Encode;
    use polkadot_sdk::{
      frame_support::{assert_ok, traits::ReservableCurrency},
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let mut ext = new_test_ext();
    let old_account = ext.execute_with(|| {
      assert_ok!(Balances::reserve(&ALICE, 2 * ed));
      System::account(&ALICE).encode()
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_eq!(Balances::unreserve(&ALICE, ed), 0);
    });
    ext.execute_with(|| {
      assert_eq!(Balances::reserved_balance(&ALICE), ed);
      assert_ne!(System::account(&ALICE).encode(), old_account);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    assert_eq!(
      read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &key, None, None).unwrap(),
      Some(old_account)
    );
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_first_unnamed_reserve_proves_original_account_domain() {
    use crate::tests::common::{ALICE, new_test_ext};
    use codec::Encode;
    use polkadot_sdk::{
      frame_support::{assert_ok, traits::ReservableCurrency},
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let mut ext = new_test_ext();
    let old_account = ext.execute_with(|| System::account(&ALICE).encode());
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_ok!(Balances::reserve(&ALICE, ed));
    });
    ext.execute_with(|| {
      assert_eq!(Balances::reserved_balance(&ALICE), ed);
      assert_ne!(System::account(&ALICE).encode(), old_account);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    assert_eq!(
      read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &key, None, None).unwrap(),
      Some(old_account)
    );
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_first_holds_and_reserves_authenticate_prior_table_absence() {
    use crate::tests::common::{ALICE, new_test_ext};
    use pallet_balances::{Holds, Reserves};
    use polkadot_sdk::{
      frame_support::{
        assert_ok,
        traits::{NamedReservableCurrency, fungible::MutateHold},
      },
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let reason = crate::RuntimeHoldReason::Actors(pallet_deos_actors::HoldReason::ActorState);
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let mut ext = new_test_ext();
    ext.execute_with(|| {
      assert!(!Holds::<Runtime>::contains_key(&ALICE));
      assert!(!Reserves::<Runtime>::contains_key(&ALICE));
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let holds_key = Holds::<Runtime>::hashed_key_for(&ALICE);
    let reserves_key = Reserves::<Runtime>::hashed_key_for(&ALICE);
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_ok!(Balances::hold(&reason, &ALICE, ed));
      assert_ok!(Balances::reserve_named(b"reserve1", &ALICE, ed));
    });
    ext.execute_with(|| {
      assert!(Holds::<Runtime>::contains_key(&ALICE));
      assert!(Reserves::<Runtime>::contains_key(&ALICE));
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    let read =
      |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
    assert_eq!(read(&holds_key).unwrap(), None);
    assert_eq!(read(&reserves_key).unwrap(), None);
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_holds_and_reserves_updates_prove_original_side_tables() {
    use crate::tests::common::{ALICE, new_test_ext};
    use codec::Encode;
    use pallet_balances::{Holds, Reserves};
    use polkadot_sdk::{
      frame_support::{
        assert_ok,
        traits::{NamedReservableCurrency, StorageInfoTrait, fungible::MutateHold},
      },
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let reason_one = crate::RuntimeHoldReason::Actors(pallet_deos_actors::HoldReason::ActorState);
    let reason_two =
      crate::RuntimeHoldReason::Preimage(polkadot_sdk::pallet_preimage::HoldReason::Preimage);
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let mut ext = new_test_ext();
    ext.execute_with(|| {
      assert_ok!(Balances::hold(&reason_one, &ALICE, ed));
      assert_ok!(Balances::reserve_named(b"reserve1", &ALICE, ed));
    });
    ext.commit_all().unwrap();
    let (old_holds, old_reserves) = ext.execute_with(|| {
      (
        Holds::<Runtime>::get(&ALICE).encode(),
        Reserves::<Runtime>::get(&ALICE).encode(),
      )
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let holds_key = Holds::<Runtime>::hashed_key_for(&ALICE);
    let reserves_key = Reserves::<Runtime>::hashed_key_for(&ALICE);
    assert_eq!((holds_key.len(), reserves_key.len()), (80, 80));
    let info = <crate::AllPalletsWithSystem as StorageInfoTrait>::storage_info();
    let max_size = |name: &[u8]| {
      info
        .iter()
        .find(|info| info.pallet_name == b"Balances" && info.storage_name == name)
        .and_then(|info| info.max_size)
    };
    assert_eq!(max_size(b"Holds"), Some(121));
    assert_eq!(max_size(b"Reserves"), Some(1249));
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_ok!(Balances::hold(&reason_two, &ALICE, ed));
      assert_ok!(Balances::reserve_named(b"reserve2", &ALICE, ed));
    });
    ext.execute_with(|| {
      assert_ne!(Holds::<Runtime>::get(&ALICE).encode(), old_holds);
      assert_ne!(Reserves::<Runtime>::get(&ALICE).encode(), old_reserves);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    let read = |key: &[u8]| {
      read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None).unwrap()
    };
    assert_eq!(read(&holds_key), Some(old_holds));
    assert_eq!(read(&reserves_key), Some(old_reserves));
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_release_all_removes_hold_and_proves_original_domains() {
    use crate::tests::common::{ALICE, new_test_ext};
    use codec::Encode;
    use pallet_balances::Holds;
    use polkadot_sdk::{
      frame_support::{
        assert_ok,
        traits::{fungible::MutateHold, tokens::Precision},
      },
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let reason = crate::RuntimeHoldReason::Actors(pallet_deos_actors::HoldReason::ActorState);
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let mut ext = new_test_ext();
    let (old_account, old_holds) = ext.execute_with(|| {
      assert_ok!(Balances::hold(&reason, &ALICE, ed));
      (
        System::account(&ALICE).encode(),
        Holds::<Runtime>::get(&ALICE).encode(),
      )
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
    let holds_key = Holds::<Runtime>::hashed_key_for(&ALICE);
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_eq!(
        <Balances as MutateHold<crate::AccountId>>::release_all(&reason, &ALICE, Precision::Exact,),
        Ok(ed)
      );
    });
    ext.execute_with(|| {
      assert!(Holds::<Runtime>::get(&ALICE).is_empty());
      assert_ne!(System::account(&ALICE).encode(), old_account);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    let read =
      |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
    assert_eq!(read(&account_key).unwrap(), Some(old_account));
    assert_eq!(read(&holds_key).unwrap(), Some(old_holds));
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_release_all_actor_reason_preserves_preimage_hold_and_proves_original_domains() {
    use crate::tests::common::{ALICE, new_test_ext};
    use codec::Encode;
    use pallet_balances::Holds;
    use polkadot_sdk::{
      frame_support::{
        assert_ok,
        traits::{fungible::MutateHold, tokens::Precision},
      },
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let actor_reason = crate::RuntimeHoldReason::Actors(pallet_deos_actors::HoldReason::ActorState);
    let preimage_reason =
      crate::RuntimeHoldReason::Preimage(polkadot_sdk::pallet_preimage::HoldReason::Preimage);
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let mut ext = new_test_ext();
    let (old_account, old_holds) = ext.execute_with(|| {
      assert_ok!(Balances::hold(&actor_reason, &ALICE, ed));
      assert_ok!(Balances::hold(&preimage_reason, &ALICE, ed));
      (
        System::account(&ALICE).encode(),
        Holds::<Runtime>::get(&ALICE).encode(),
      )
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
    let holds_key = Holds::<Runtime>::hashed_key_for(&ALICE);
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_eq!(
        <Balances as MutateHold<crate::AccountId>>::release_all(
          &actor_reason,
          &ALICE,
          Precision::Exact,
        ),
        Ok(ed)
      );
    });
    ext.execute_with(|| {
      assert_eq!(Holds::<Runtime>::get(&ALICE).len(), 1);
      assert_eq!(Holds::<Runtime>::get(&ALICE)[0].id, preimage_reason);
      assert_eq!(Holds::<Runtime>::get(&ALICE)[0].amount, ed);
      assert_ne!(System::account(&ALICE).encode(), old_account);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    let read =
      |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
    assert_eq!(read(&account_key).unwrap(), Some(old_account));
    assert_eq!(read(&holds_key).unwrap(), Some(old_holds));
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_set_on_hold_increase_proves_original_account_and_holds_domains() {
    use crate::tests::common::{ALICE, new_test_ext};
    use codec::Encode;
    use pallet_balances::Holds;
    use polkadot_sdk::{
      frame_support::{assert_ok, traits::fungible::MutateHold},
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let reason = crate::RuntimeHoldReason::Actors(pallet_deos_actors::HoldReason::ActorState);
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let mut ext = new_test_ext();
    let (old_account, old_holds) = ext.execute_with(|| {
      assert_ok!(Balances::hold(&reason, &ALICE, ed));
      (
        System::account(&ALICE).encode(),
        Holds::<Runtime>::get(&ALICE).encode(),
      )
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
    let holds_key = Holds::<Runtime>::hashed_key_for(&ALICE);
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_ok!(<Balances as MutateHold<crate::AccountId>>::set_on_hold(
        &reason,
        &ALICE,
        2 * ed,
      ));
    });
    ext.execute_with(|| {
      let holds = Holds::<Runtime>::get(&ALICE);
      assert_eq!(holds.len(), 1);
      assert_eq!(holds[0].amount, 2 * ed);
      assert_ne!(System::account(&ALICE).encode(), old_account);
      assert_ne!(Holds::<Runtime>::get(&ALICE).encode(), old_holds);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    let read =
      |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
    assert_eq!(read(&account_key).unwrap(), Some(old_account));
    assert_eq!(read(&holds_key).unwrap(), Some(old_holds));
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_set_on_hold_increase_preserves_other_reason_and_proves_original_domains() {
    use crate::tests::common::{ALICE, new_test_ext};
    use codec::Encode;
    use pallet_balances::Holds;
    use polkadot_sdk::{
      frame_support::{assert_ok, traits::fungible::MutateHold},
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let actor_reason = crate::RuntimeHoldReason::Actors(pallet_deos_actors::HoldReason::ActorState);
    let preimage_reason =
      crate::RuntimeHoldReason::Preimage(polkadot_sdk::pallet_preimage::HoldReason::Preimage);
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let mut ext = new_test_ext();
    let (old_account, old_holds) = ext.execute_with(|| {
      assert_ok!(Balances::hold(&actor_reason, &ALICE, ed));
      assert_ok!(Balances::hold(&preimage_reason, &ALICE, ed));
      (
        System::account(&ALICE).encode(),
        Holds::<Runtime>::get(&ALICE).encode(),
      )
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
    let holds_key = Holds::<Runtime>::hashed_key_for(&ALICE);
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_ok!(<Balances as MutateHold<crate::AccountId>>::set_on_hold(
        &actor_reason,
        &ALICE,
        2 * ed,
      ));
    });
    ext.execute_with(|| {
      let holds = Holds::<Runtime>::get(&ALICE);
      assert_eq!(holds.len(), 2);
      assert_eq!(
        holds
          .iter()
          .find(|hold| hold.id == actor_reason)
          .expect("actor hold")
          .amount,
        2 * ed
      );
      assert_eq!(
        holds
          .iter()
          .find(|hold| hold.id == preimage_reason)
          .expect("preimage hold")
          .amount,
        ed
      );
      assert_ne!(System::account(&ALICE).encode(), old_account);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    let read =
      |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
    assert_eq!(read(&account_key).unwrap(), Some(old_account));
    assert_eq!(read(&holds_key).unwrap(), Some(old_holds));
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_set_on_hold_zero_removes_hold_and_proves_original_domains() {
    use crate::tests::common::{ALICE, new_test_ext};
    use codec::Encode;
    use pallet_balances::Holds;
    use polkadot_sdk::{
      frame_support::{assert_ok, traits::fungible::MutateHold},
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let reason = crate::RuntimeHoldReason::Actors(pallet_deos_actors::HoldReason::ActorState);
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let mut ext = new_test_ext();
    let (old_account, old_holds) = ext.execute_with(|| {
      assert_ok!(Balances::hold(&reason, &ALICE, ed));
      (
        System::account(&ALICE).encode(),
        Holds::<Runtime>::get(&ALICE).encode(),
      )
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
    let holds_key = Holds::<Runtime>::hashed_key_for(&ALICE);
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_ok!(<Balances as MutateHold<crate::AccountId>>::set_on_hold(
        &reason, &ALICE, 0
      ));
    });
    ext.execute_with(|| {
      assert!(Holds::<Runtime>::get(&ALICE).is_empty());
      assert_ne!(System::account(&ALICE).encode(), old_account);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    let read =
      |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
    assert_eq!(read(&account_key).unwrap(), Some(old_account));
    assert_eq!(read(&holds_key).unwrap(), Some(old_holds));
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_set_on_hold_zero_preserves_other_reason_and_proves_original_domains() {
    use crate::tests::common::{ALICE, new_test_ext};
    use codec::Encode;
    use pallet_balances::Holds;
    use polkadot_sdk::{
      frame_support::{assert_ok, traits::fungible::MutateHold},
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let actor_reason = crate::RuntimeHoldReason::Actors(pallet_deos_actors::HoldReason::ActorState);
    let preimage_reason =
      crate::RuntimeHoldReason::Preimage(polkadot_sdk::pallet_preimage::HoldReason::Preimage);
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let mut ext = new_test_ext();
    let (old_account, old_holds) = ext.execute_with(|| {
      assert_ok!(Balances::hold(&actor_reason, &ALICE, ed));
      assert_ok!(Balances::hold(&preimage_reason, &ALICE, ed));
      (
        System::account(&ALICE).encode(),
        Holds::<Runtime>::get(&ALICE).encode(),
      )
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
    let holds_key = Holds::<Runtime>::hashed_key_for(&ALICE);
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_ok!(<Balances as MutateHold<crate::AccountId>>::set_on_hold(
        &actor_reason,
        &ALICE,
        0,
      ));
    });
    ext.execute_with(|| {
      assert_eq!(Holds::<Runtime>::get(&ALICE).len(), 1);
      assert_eq!(Holds::<Runtime>::get(&ALICE)[0].id, preimage_reason);
      assert_eq!(Holds::<Runtime>::get(&ALICE)[0].amount, ed);
      assert_ne!(System::account(&ALICE).encode(), old_account);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    let read =
      |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
    assert_eq!(read(&account_key).unwrap(), Some(old_account));
    assert_eq!(read(&holds_key).unwrap(), Some(old_holds));
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_set_on_hold_reduction_preserves_other_reason_and_proves_original_domains() {
    use crate::tests::common::{ALICE, new_test_ext};
    use codec::Encode;
    use pallet_balances::Holds;
    use polkadot_sdk::{
      frame_support::{assert_ok, traits::fungible::MutateHold},
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let actor_reason = crate::RuntimeHoldReason::Actors(pallet_deos_actors::HoldReason::ActorState);
    let preimage_reason =
      crate::RuntimeHoldReason::Preimage(polkadot_sdk::pallet_preimage::HoldReason::Preimage);
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let mut ext = new_test_ext();
    let (old_account, old_holds) = ext.execute_with(|| {
      assert_ok!(Balances::hold(&actor_reason, &ALICE, 2 * ed));
      assert_ok!(Balances::hold(&preimage_reason, &ALICE, ed));
      (
        System::account(&ALICE).encode(),
        Holds::<Runtime>::get(&ALICE).encode(),
      )
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
    let holds_key = Holds::<Runtime>::hashed_key_for(&ALICE);
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_ok!(<Balances as MutateHold<crate::AccountId>>::set_on_hold(
        &actor_reason,
        &ALICE,
        ed,
      ));
    });
    ext.execute_with(|| {
      let holds = Holds::<Runtime>::get(&ALICE);
      assert_eq!(holds.len(), 2);
      assert_eq!(
        holds
          .iter()
          .find(|hold| hold.id == actor_reason)
          .expect("actor hold")
          .amount,
        ed
      );
      assert_eq!(
        holds
          .iter()
          .find(|hold| hold.id == preimage_reason)
          .expect("preimage hold")
          .amount,
        ed
      );
      assert_ne!(System::account(&ALICE).encode(), old_account);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    let read =
      |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
    assert_eq!(read(&account_key).unwrap(), Some(old_account));
    assert_eq!(read(&holds_key).unwrap(), Some(old_holds));
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_set_on_hold_reduction_proves_original_account_and_holds_domains() {
    use crate::tests::common::{ALICE, new_test_ext};
    use codec::Encode;
    use pallet_balances::Holds;
    use polkadot_sdk::{
      frame_support::{assert_ok, traits::fungible::MutateHold},
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let reason = crate::RuntimeHoldReason::Actors(pallet_deos_actors::HoldReason::ActorState);
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let mut ext = new_test_ext();
    let (old_account, old_holds) = ext.execute_with(|| {
      assert_ok!(Balances::hold(&reason, &ALICE, 2 * ed));
      (
        System::account(&ALICE).encode(),
        Holds::<Runtime>::get(&ALICE).encode(),
      )
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
    let holds_key = Holds::<Runtime>::hashed_key_for(&ALICE);
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_ok!(<Balances as MutateHold<crate::AccountId>>::set_on_hold(
        &reason, &ALICE, ed
      ));
    });
    ext.execute_with(|| {
      let holds = Holds::<Runtime>::get(&ALICE);
      assert_eq!(holds.len(), 1);
      assert_eq!(holds[0].amount, ed);
      assert_ne!(System::account(&ALICE).encode(), old_account);
      assert_ne!(Holds::<Runtime>::get(&ALICE).encode(), old_holds);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    let read =
      |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
    assert_eq!(read(&account_key).unwrap(), Some(old_account));
    assert_eq!(read(&holds_key).unwrap(), Some(old_holds));
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_burn_held_best_effort_caps_to_held_and_proves_original_domains() {
    use crate::tests::common::{ALICE, new_test_ext};
    use codec::Encode;
    use pallet_balances::{Holds, TotalIssuance};
    use polkadot_sdk::{
      frame_support::{
        assert_ok,
        traits::{
          fungible::MutateHold,
          tokens::{Fortitude, Precision},
        },
      },
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let reason = crate::RuntimeHoldReason::Actors(pallet_deos_actors::HoldReason::ActorState);
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let mut ext = new_test_ext();
    let (old_account, old_holds, old_total) = ext.execute_with(|| {
      assert_ok!(Balances::hold(&reason, &ALICE, ed));
      (
        System::account(&ALICE).encode(),
        Holds::<Runtime>::get(&ALICE).encode(),
        TotalIssuance::<Runtime>::get(),
      )
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
    let holds_key = Holds::<Runtime>::hashed_key_for(&ALICE);
    let total_key = TotalIssuance::<Runtime>::hashed_key();
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_eq!(
        <Balances as MutateHold<crate::AccountId>>::burn_held(
          &reason,
          &ALICE,
          2 * ed,
          Precision::BestEffort,
          Fortitude::Polite,
        ),
        Ok(ed)
      );
    });
    ext.execute_with(|| {
      assert!(Holds::<Runtime>::get(&ALICE).is_empty());
      assert_ne!(System::account(&ALICE).encode(), old_account);
      assert_eq!(Balances::total_issuance(), old_total - ed);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    let read =
      |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
    assert_eq!(read(&account_key).unwrap(), Some(old_account));
    assert_eq!(read(&holds_key).unwrap(), Some(old_holds));
    assert_eq!(read(&total_key).unwrap(), Some(old_total.encode()));
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_burn_held_proves_original_account_holds_and_issuance_domains() {
    use crate::tests::common::{ALICE, new_test_ext};
    use codec::Encode;
    use pallet_balances::{Holds, TotalIssuance};
    use polkadot_sdk::{
      frame_support::{
        assert_ok,
        traits::{
          fungible::MutateHold,
          tokens::{Fortitude, Precision},
        },
      },
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let reason = crate::RuntimeHoldReason::Actors(pallet_deos_actors::HoldReason::ActorState);
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let mut ext = new_test_ext();
    let (old_account, old_holds, old_total) = ext.execute_with(|| {
      assert_ok!(Balances::hold(&reason, &ALICE, ed));
      (
        System::account(&ALICE).encode(),
        Holds::<Runtime>::get(&ALICE).encode(),
        TotalIssuance::<Runtime>::get(),
      )
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
    let holds_key = Holds::<Runtime>::hashed_key_for(&ALICE);
    let total_key = TotalIssuance::<Runtime>::hashed_key();
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_eq!(
        <Balances as MutateHold<crate::AccountId>>::burn_held(
          &reason,
          &ALICE,
          ed,
          Precision::Exact,
          Fortitude::Polite,
        ),
        Ok(ed)
      );
    });
    ext.execute_with(|| {
      assert!(Holds::<Runtime>::get(&ALICE).is_empty());
      assert_ne!(System::account(&ALICE).encode(), old_account);
      assert_eq!(Balances::total_issuance(), old_total - ed);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    let read =
      |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
    assert_eq!(read(&account_key).unwrap(), Some(old_account));
    assert_eq!(read(&holds_key).unwrap(), Some(old_holds));
    assert_eq!(read(&total_key).unwrap(), Some(old_total.encode()));
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_partial_burn_held_preserves_hold_row_and_proves_original_domains() {
    use crate::tests::common::{ALICE, new_test_ext};
    use codec::Encode;
    use pallet_balances::{Holds, TotalIssuance};
    use polkadot_sdk::{
      frame_support::{
        assert_ok,
        traits::{
          fungible::MutateHold,
          tokens::{Fortitude, Precision},
        },
      },
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let reason = crate::RuntimeHoldReason::Actors(pallet_deos_actors::HoldReason::ActorState);
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let mut ext = new_test_ext();
    let (old_account, old_holds, old_total) = ext.execute_with(|| {
      assert_ok!(Balances::hold(&reason, &ALICE, 2 * ed));
      (
        System::account(&ALICE).encode(),
        Holds::<Runtime>::get(&ALICE).encode(),
        TotalIssuance::<Runtime>::get(),
      )
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
    let holds_key = Holds::<Runtime>::hashed_key_for(&ALICE);
    let total_key = TotalIssuance::<Runtime>::hashed_key();
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_eq!(
        <Balances as MutateHold<crate::AccountId>>::burn_held(
          &reason,
          &ALICE,
          ed,
          Precision::Exact,
          Fortitude::Polite,
        ),
        Ok(ed)
      );
    });
    ext.execute_with(|| {
      assert_eq!(Holds::<Runtime>::get(&ALICE).len(), 1);
      assert_eq!(Holds::<Runtime>::get(&ALICE)[0].amount, ed);
      assert_ne!(System::account(&ALICE).encode(), old_account);
      assert_eq!(Balances::total_issuance(), old_total - ed);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    let read =
      |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
    assert_eq!(read(&account_key).unwrap(), Some(old_account));
    assert_eq!(read(&holds_key).unwrap(), Some(old_holds));
    assert_eq!(read(&total_key).unwrap(), Some(old_total.encode()));
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_free_transfer_and_hold_proves_original_accounts_and_destination_holds() {
    use crate::tests::common::{ALICE, BOB, new_test_ext};
    use codec::Encode;
    use pallet_balances::Holds;
    use polkadot_sdk::{
      frame_support::traits::{
        fungible::MutateHold,
        tokens::{Fortitude, Precision, Preservation},
      },
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let reason = crate::RuntimeHoldReason::Actors(pallet_deos_actors::HoldReason::ActorState);
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let mut ext = new_test_ext();
    let (old_alice_account, old_bob_account) = ext.execute_with(|| {
      assert!(Holds::<Runtime>::get(&ALICE).is_empty());
      assert!(Holds::<Runtime>::get(&BOB).is_empty());
      (
        System::account(&ALICE).encode(),
        System::account(&BOB).encode(),
      )
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let alice_account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
    let bob_account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&BOB);
    let alice_holds_key = Holds::<Runtime>::hashed_key_for(&ALICE);
    let bob_holds_key = Holds::<Runtime>::hashed_key_for(&BOB);
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_eq!(
        <Balances as MutateHold<crate::AccountId>>::transfer_and_hold(
          &reason,
          &ALICE,
          &BOB,
          ed,
          Precision::Exact,
          Preservation::Preserve,
          Fortitude::Polite,
        ),
        Ok(ed)
      );
    });
    ext.execute_with(|| {
      assert!(Holds::<Runtime>::get(&ALICE).is_empty());
      assert_eq!(Holds::<Runtime>::get(&BOB).len(), 1);
      assert_eq!(Holds::<Runtime>::get(&BOB)[0].amount, ed);
      assert_ne!(System::account(&ALICE).encode(), old_alice_account);
      assert_ne!(System::account(&BOB).encode(), old_bob_account);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    let read =
      |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
    assert_eq!(read(&alice_account_key).unwrap(), Some(old_alice_account));
    assert_eq!(read(&bob_account_key).unwrap(), Some(old_bob_account));
    assert_eq!(read(&alice_holds_key).unwrap(), None);
    assert!(read(&bob_holds_key).unwrap().is_none());
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_transfer_and_hold_into_existing_destination_hold_proves_original_holds_domains() {
    use crate::tests::common::{ALICE, BOB, new_test_ext};
    use codec::Encode;
    use pallet_balances::Holds;
    use polkadot_sdk::{
      frame_support::traits::{
        fungible::MutateHold,
        tokens::{Fortitude, Precision, Preservation},
      },
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let reason = crate::RuntimeHoldReason::Actors(pallet_deos_actors::HoldReason::ActorState);
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let mut ext = new_test_ext();
    let (old_alice_account, old_bob_account, old_bob_holds) = ext.execute_with(|| {
      assert_eq!(<Balances as MutateHold<_>>::hold(&reason, &BOB, ed), Ok(()));
      assert_eq!(Holds::<Runtime>::get(&BOB).len(), 1);
      assert!(Holds::<Runtime>::get(&ALICE).is_empty());
      (
        System::account(&ALICE).encode(),
        System::account(&BOB).encode(),
        Holds::<Runtime>::get(&BOB).encode(),
      )
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let alice_account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
    let bob_account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&BOB);
    let alice_holds_key = Holds::<Runtime>::hashed_key_for(&ALICE);
    let bob_holds_key = Holds::<Runtime>::hashed_key_for(&BOB);
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_eq!(
        <Balances as MutateHold<crate::AccountId>>::transfer_and_hold(
          &reason,
          &ALICE,
          &BOB,
          ed,
          Precision::Exact,
          Preservation::Preserve,
          Fortitude::Polite,
        ),
        Ok(ed)
      );
    });
    ext.execute_with(|| {
      assert!(Holds::<Runtime>::get(&ALICE).is_empty());
      assert_eq!(Holds::<Runtime>::get(&BOB).len(), 1);
      assert_eq!(Holds::<Runtime>::get(&BOB)[0].amount, 2 * ed);
      assert_ne!(System::account(&ALICE).encode(), old_alice_account);
      assert_ne!(System::account(&BOB).encode(), old_bob_account);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    let read =
      |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
    assert_eq!(read(&alice_account_key).unwrap(), Some(old_alice_account));
    assert_eq!(read(&bob_account_key).unwrap(), Some(old_bob_account));
    assert_eq!(read(&alice_holds_key).unwrap(), None);
    assert_eq!(read(&bob_holds_key).unwrap(), Some(old_bob_holds));
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_hold_transfer_to_free_proves_original_accounts_and_source_holds() {
    use crate::tests::common::{ALICE, BOB, new_test_ext};
    use codec::Encode;
    use pallet_balances::Holds;
    use polkadot_sdk::{
      frame_support::{
        assert_ok,
        traits::{
          fungible::MutateHold,
          tokens::{Fortitude, Precision, Restriction},
        },
      },
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let reason = crate::RuntimeHoldReason::Actors(pallet_deos_actors::HoldReason::ActorState);
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let mut ext = new_test_ext();
    let (old_alice_account, old_bob_account, old_alice_holds) = ext.execute_with(|| {
      assert_ok!(Balances::hold(&reason, &ALICE, ed));
      (
        System::account(&ALICE).encode(),
        System::account(&BOB).encode(),
        Holds::<Runtime>::get(&ALICE).encode(),
      )
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let alice_account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
    let bob_account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&BOB);
    let alice_holds_key = Holds::<Runtime>::hashed_key_for(&ALICE);
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_eq!(
        <Balances as MutateHold<crate::AccountId>>::transfer_on_hold(
          &reason,
          &ALICE,
          &BOB,
          ed,
          Precision::Exact,
          Restriction::Free,
          Fortitude::Polite,
        ),
        Ok(ed)
      );
    });
    ext.execute_with(|| {
      assert!(Holds::<Runtime>::get(&ALICE).is_empty());
      assert!(Holds::<Runtime>::get(&BOB).is_empty());
      assert_ne!(System::account(&ALICE).encode(), old_alice_account);
      assert_ne!(System::account(&BOB).encode(), old_bob_account);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    let read =
      |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
    assert_eq!(read(&alice_account_key).unwrap(), Some(old_alice_account));
    assert_eq!(read(&bob_account_key).unwrap(), Some(old_bob_account));
    assert_eq!(read(&alice_holds_key).unwrap(), Some(old_alice_holds));
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_hold_transfer_moves_hold_between_accounts_and_proves_original_domains() {
    use crate::tests::common::{ALICE, BOB, new_test_ext};
    use codec::Encode;
    use pallet_balances::Holds;
    use polkadot_sdk::{
      frame_support::{
        assert_ok,
        traits::{
          fungible::MutateHold,
          tokens::{Fortitude, Precision, Restriction},
        },
      },
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let reason = crate::RuntimeHoldReason::Actors(pallet_deos_actors::HoldReason::ActorState);
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let mut ext = new_test_ext();
    let (old_alice_account, old_bob_account, old_alice_holds) = ext.execute_with(|| {
      assert_ok!(Balances::hold(&reason, &ALICE, ed));
      (
        System::account(&ALICE).encode(),
        System::account(&BOB).encode(),
        Holds::<Runtime>::get(&ALICE).encode(),
      )
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let alice_account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
    let bob_account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&BOB);
    let alice_holds_key = Holds::<Runtime>::hashed_key_for(&ALICE);
    let bob_holds_key = Holds::<Runtime>::hashed_key_for(&BOB);
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_eq!(
        <Balances as MutateHold<crate::AccountId>>::transfer_on_hold(
          &reason,
          &ALICE,
          &BOB,
          ed,
          Precision::Exact,
          Restriction::OnHold,
          Fortitude::Polite,
        ),
        Ok(ed)
      );
    });
    ext.execute_with(|| {
      assert!(Holds::<Runtime>::get(&ALICE).is_empty());
      assert_eq!(Holds::<Runtime>::get(&BOB).len(), 1);
      assert_eq!(Holds::<Runtime>::get(&BOB)[0].amount, ed);
      assert_ne!(System::account(&ALICE).encode(), old_alice_account);
      assert_ne!(System::account(&BOB).encode(), old_bob_account);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    let read =
      |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
    assert_eq!(read(&alice_account_key).unwrap(), Some(old_alice_account));
    assert_eq!(read(&bob_account_key).unwrap(), Some(old_bob_account));
    assert_eq!(read(&alice_holds_key).unwrap(), Some(old_alice_holds));
    assert_eq!(read(&bob_holds_key).unwrap(), None);
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_hold_transfer_into_existing_destination_hold_proves_original_holds_domains() {
    use crate::tests::common::{ALICE, BOB, new_test_ext};
    use codec::Encode;
    use pallet_balances::Holds;
    use polkadot_sdk::{
      frame_support::{
        assert_ok,
        traits::{
          fungible::MutateHold,
          tokens::{Fortitude, Precision, Restriction},
        },
      },
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let reason = crate::RuntimeHoldReason::Actors(pallet_deos_actors::HoldReason::ActorState);
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let mut ext = new_test_ext();
    let (old_alice_account, old_bob_account, old_alice_holds, old_bob_holds) =
      ext.execute_with(|| {
        assert_ok!(Balances::hold(&reason, &ALICE, ed));
        assert_ok!(Balances::hold(&reason, &BOB, ed));
        (
          System::account(&ALICE).encode(),
          System::account(&BOB).encode(),
          Holds::<Runtime>::get(&ALICE).encode(),
          Holds::<Runtime>::get(&BOB).encode(),
        )
      });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let alice_account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
    let bob_account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&BOB);
    let alice_holds_key = Holds::<Runtime>::hashed_key_for(&ALICE);
    let bob_holds_key = Holds::<Runtime>::hashed_key_for(&BOB);
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_eq!(
        <Balances as MutateHold<crate::AccountId>>::transfer_on_hold(
          &reason,
          &ALICE,
          &BOB,
          ed,
          Precision::Exact,
          Restriction::OnHold,
          Fortitude::Polite,
        ),
        Ok(ed)
      );
    });
    ext.execute_with(|| {
      assert!(Holds::<Runtime>::get(&ALICE).is_empty());
      assert_eq!(Holds::<Runtime>::get(&BOB).len(), 1);
      assert_eq!(Holds::<Runtime>::get(&BOB)[0].amount, 2 * ed);
      assert_ne!(System::account(&ALICE).encode(), old_alice_account);
      assert_ne!(System::account(&BOB).encode(), old_bob_account);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    let read =
      |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
    assert_eq!(read(&alice_account_key).unwrap(), Some(old_alice_account));
    assert_eq!(read(&bob_account_key).unwrap(), Some(old_bob_account));
    assert_eq!(read(&alice_holds_key).unwrap(), Some(old_alice_holds));
    assert_eq!(read(&bob_holds_key).unwrap(), Some(old_bob_holds));
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_hold_topup_proves_original_account_and_holds_domains() {
    use crate::tests::common::{ALICE, new_test_ext};
    use codec::Encode;
    use pallet_balances::Holds;
    use polkadot_sdk::{
      frame_support::{assert_ok, traits::fungible::MutateHold},
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let reason = crate::RuntimeHoldReason::Actors(pallet_deos_actors::HoldReason::ActorState);
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let mut ext = new_test_ext();
    let (old_holds, old_account) = ext.execute_with(|| {
      assert_ok!(Balances::hold(&reason, &ALICE, ed));
      (
        Holds::<Runtime>::get(&ALICE).encode(),
        System::account(&ALICE).encode(),
      )
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let holds_key = Holds::<Runtime>::hashed_key_for(&ALICE);
    let account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_ok!(Balances::hold(&reason, &ALICE, ed));
    });
    ext.execute_with(|| {
      let holds = Holds::<Runtime>::get(&ALICE);
      assert_eq!(holds.len(), 1);
      assert_eq!(holds[0].amount, 2 * ed);
      assert_ne!(Holds::<Runtime>::get(&ALICE).encode(), old_holds);
      assert_ne!(System::account(&ALICE).encode(), old_account);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    let read =
      |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
    assert_eq!(read(&holds_key).unwrap(), Some(old_holds));
    assert_eq!(read(&account_key).unwrap(), Some(old_account));
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_full_unnamed_reserved_repatriation_moves_reserve_and_proves_original_accounts() {
    use crate::tests::common::{ALICE, BOB, new_test_ext};
    use codec::Encode;
    use polkadot_sdk::{
      frame_support::{
        assert_ok,
        traits::{ReservableCurrency, tokens::BalanceStatus},
      },
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let mut ext = new_test_ext();
    let (old_alice, old_bob) = ext.execute_with(|| {
      assert_ok!(Balances::reserve(&ALICE, ed));
      (
        System::account(&ALICE).encode(),
        System::account(&BOB).encode(),
      )
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let alice_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
    let bob_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&BOB);
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_eq!(
        Balances::repatriate_reserved(&ALICE, &BOB, ed, BalanceStatus::Reserved),
        Ok(0)
      );
    });
    ext.execute_with(|| {
      assert_eq!(Balances::reserved_balance(&ALICE), 0);
      assert_eq!(Balances::reserved_balance(&BOB), ed);
      assert_ne!(System::account(&ALICE).encode(), old_alice);
      assert_ne!(System::account(&BOB).encode(), old_bob);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    let read =
      |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
    assert_eq!(read(&alice_key).unwrap(), Some(old_alice));
    assert_eq!(read(&bob_key).unwrap(), Some(old_bob));
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_full_unnamed_free_repatriation_removes_reserved_and_proves_original_accounts() {
    use crate::tests::common::{ALICE, BOB, new_test_ext};
    use codec::Encode;
    use polkadot_sdk::{
      frame_support::{
        assert_ok,
        traits::{ReservableCurrency, tokens::BalanceStatus},
      },
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let mut ext = new_test_ext();
    let (old_alice, old_bob) = ext.execute_with(|| {
      assert_ok!(Balances::reserve(&ALICE, ed));
      (
        System::account(&ALICE).encode(),
        System::account(&BOB).encode(),
      )
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let alice_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
    let bob_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&BOB);
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_eq!(
        Balances::repatriate_reserved(&ALICE, &BOB, ed, BalanceStatus::Free),
        Ok(0)
      );
    });
    ext.execute_with(|| {
      assert_eq!(Balances::reserved_balance(&ALICE), 0);
      assert_eq!(Balances::reserved_balance(&BOB), 0);
      assert_ne!(System::account(&ALICE).encode(), old_alice);
      assert_ne!(System::account(&BOB).encode(), old_bob);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    let read =
      |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
    assert_eq!(read(&alice_key).unwrap(), Some(old_alice));
    assert_eq!(read(&bob_key).unwrap(), Some(old_bob));
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_partial_unnamed_free_repatriation_proves_original_accounts() {
    use crate::tests::common::{ALICE, BOB, new_test_ext};
    use codec::Encode;
    use polkadot_sdk::{
      frame_support::{
        assert_ok,
        traits::{ReservableCurrency, tokens::BalanceStatus},
      },
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let mut ext = new_test_ext();
    let (old_alice, old_bob) = ext.execute_with(|| {
      assert_ok!(Balances::reserve(&ALICE, 2 * ed));
      (
        System::account(&ALICE).encode(),
        System::account(&BOB).encode(),
      )
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let alice_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
    let bob_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&BOB);
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_eq!(
        Balances::repatriate_reserved(&ALICE, &BOB, ed, BalanceStatus::Free),
        Ok(0)
      );
    });
    ext.execute_with(|| {
      assert_eq!(Balances::reserved_balance(&ALICE), ed);
      assert_eq!(Balances::reserved_balance(&BOB), 0);
      assert_ne!(System::account(&ALICE).encode(), old_alice);
      assert_ne!(System::account(&BOB).encode(), old_bob);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    let read =
      |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
    assert_eq!(read(&alice_key).unwrap(), Some(old_alice));
    assert_eq!(read(&bob_key).unwrap(), Some(old_bob));
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_partial_unnamed_reserved_repatriation_proves_original_accounts() {
    use crate::tests::common::{ALICE, BOB, new_test_ext};
    use codec::Encode;
    use polkadot_sdk::{
      frame_support::{
        assert_ok,
        traits::{ReservableCurrency, tokens::BalanceStatus},
      },
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let mut ext = new_test_ext();
    let (old_alice, old_bob) = ext.execute_with(|| {
      assert_ok!(Balances::reserve(&ALICE, 2 * ed));
      (
        System::account(&ALICE).encode(),
        System::account(&BOB).encode(),
      )
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let alice_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
    let bob_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&BOB);
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_eq!(
        Balances::repatriate_reserved(&ALICE, &BOB, ed, BalanceStatus::Reserved),
        Ok(0)
      );
    });
    ext.execute_with(|| {
      assert_eq!(Balances::reserved_balance(&ALICE), ed);
      assert_eq!(Balances::reserved_balance(&BOB), ed);
      assert_ne!(System::account(&ALICE).encode(), old_alice);
      assert_ne!(System::account(&BOB).encode(), old_bob);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    let read =
      |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
    assert_eq!(read(&alice_key).unwrap(), Some(old_alice));
    assert_eq!(read(&bob_key).unwrap(), Some(old_bob));
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_partial_unnamed_reserved_slash_proves_original_account_and_issuance() {
    use crate::tests::common::{ALICE, new_test_ext};
    use codec::Encode;
    use pallet_balances::TotalIssuance;
    use polkadot_sdk::{
      frame_support::{assert_ok, traits::ReservableCurrency},
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let mut ext = new_test_ext();
    let (old_account, old_total) = ext.execute_with(|| {
      assert_ok!(Balances::reserve(&ALICE, 2 * ed));
      (
        System::account(&ALICE).encode(),
        TotalIssuance::<Runtime>::get(),
      )
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
    let total_key = TotalIssuance::<Runtime>::hashed_key();
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      let (imbalance, remainder) = Balances::slash_reserved(&ALICE, ed);
      assert_eq!(remainder, 0);
      drop(imbalance);
    });
    ext.execute_with(|| {
      assert_eq!(Balances::reserved_balance(&ALICE), ed);
      assert_ne!(System::account(&ALICE).encode(), old_account);
      assert_eq!(Balances::total_issuance(), old_total - ed);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    let read =
      |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
    assert_eq!(read(&account_key).unwrap(), Some(old_account));
    assert_eq!(read(&total_key).unwrap(), Some(old_total.encode()));
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_full_unnamed_reserved_slash_removes_reserved_and_proves_original_domains() {
    use crate::tests::common::{ALICE, new_test_ext};
    use codec::Encode;
    use pallet_balances::TotalIssuance;
    use polkadot_sdk::{
      frame_support::{assert_ok, traits::ReservableCurrency},
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let mut ext = new_test_ext();
    let (old_account, old_total) = ext.execute_with(|| {
      assert_ok!(Balances::reserve(&ALICE, ed));
      (
        System::account(&ALICE).encode(),
        TotalIssuance::<Runtime>::get(),
      )
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
    let total_key = TotalIssuance::<Runtime>::hashed_key();
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      let (imbalance, remainder) = Balances::slash_reserved(&ALICE, ed);
      assert_eq!(remainder, 0);
      drop(imbalance);
    });
    ext.execute_with(|| {
      assert_eq!(Balances::reserved_balance(&ALICE), 0);
      assert_ne!(System::account(&ALICE).encode(), old_account);
      assert_eq!(Balances::total_issuance(), old_total - ed);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    let read =
      |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
    assert_eq!(read(&account_key).unwrap(), Some(old_account));
    assert_eq!(read(&total_key).unwrap(), Some(old_total.encode()));
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_named_reserve_topup_proves_original_account_and_reserves_domains() {
    use crate::tests::common::{ALICE, new_test_ext};
    use codec::Encode;
    use pallet_balances::Reserves;
    use polkadot_sdk::{
      frame_support::{assert_ok, traits::NamedReservableCurrency},
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let mut ext = new_test_ext();
    let (old_account, old_reserves) = ext.execute_with(|| {
      assert_ok!(Balances::reserve_named(b"reserve1", &ALICE, ed));
      (
        System::account(&ALICE).encode(),
        Reserves::<Runtime>::get(&ALICE).encode(),
      )
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
    let reserves_key = Reserves::<Runtime>::hashed_key_for(&ALICE);
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_ok!(Balances::reserve_named(b"reserve1", &ALICE, ed));
    });
    ext.execute_with(|| {
      let reserves = Reserves::<Runtime>::get(&ALICE);
      assert_eq!(reserves.len(), 1);
      assert_eq!(reserves[0].amount, 2 * ed);
      assert_ne!(System::account(&ALICE).encode(), old_account);
      assert_ne!(reserves.encode(), old_reserves);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    let read =
      |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
    assert_eq!(read(&account_key).unwrap(), Some(old_account));
    assert_eq!(read(&reserves_key).unwrap(), Some(old_reserves));
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_named_reserve_topup_preserves_other_name_and_proves_original_domains() {
    use crate::tests::common::{ALICE, new_test_ext};
    use codec::Encode;
    use pallet_balances::Reserves;
    use polkadot_sdk::{
      frame_support::{assert_ok, traits::NamedReservableCurrency},
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let mut ext = new_test_ext();
    let (old_account, old_reserves) = ext.execute_with(|| {
      assert_ok!(Balances::reserve_named(b"reserve1", &ALICE, ed));
      assert_ok!(Balances::reserve_named(b"reserve2", &ALICE, ed));
      (
        System::account(&ALICE).encode(),
        Reserves::<Runtime>::get(&ALICE).encode(),
      )
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
    let reserves_key = Reserves::<Runtime>::hashed_key_for(&ALICE);
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_ok!(Balances::reserve_named(b"reserve1", &ALICE, ed));
    });
    ext.execute_with(|| {
      let reserves = Reserves::<Runtime>::get(&ALICE);
      assert_eq!(reserves.len(), 2);
      assert_eq!(
        reserves
          .iter()
          .find(|reserve| reserve.id == *b"reserve1")
          .expect("reserve1 row")
          .amount,
        2 * ed
      );
      assert_eq!(
        reserves
          .iter()
          .find(|reserve| reserve.id == *b"reserve2")
          .expect("reserve2 row")
          .amount,
        ed
      );
      assert_ne!(System::account(&ALICE).encode(), old_account);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    let read =
      |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
    assert_eq!(read(&account_key).unwrap(), Some(old_account));
    assert_eq!(read(&reserves_key).unwrap(), Some(old_reserves));
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_nonlast_named_reserve_removal_preserves_second_reserve_and_proves_original_domains() {
    use crate::tests::common::{ALICE, new_test_ext};
    use codec::Encode;
    use pallet_balances::Reserves;
    use polkadot_sdk::{
      frame_support::{assert_ok, traits::NamedReservableCurrency},
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let mut ext = new_test_ext();
    let (old_account, old_reserves) = ext.execute_with(|| {
      assert_ok!(Balances::reserve_named(b"reserve1", &ALICE, ed));
      assert_ok!(Balances::reserve_named(b"reserve2", &ALICE, ed));
      (
        System::account(&ALICE).encode(),
        Reserves::<Runtime>::get(&ALICE).encode(),
      )
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
    let reserves_key = Reserves::<Runtime>::hashed_key_for(&ALICE);
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_eq!(Balances::unreserve_named(b"reserve1", &ALICE, ed), 0);
    });
    ext.execute_with(|| {
      let reserves = Reserves::<Runtime>::get(&ALICE);
      assert_eq!(reserves.len(), 1);
      assert_eq!(reserves[0].id, *b"reserve2");
      assert_eq!(reserves[0].amount, ed);
      assert_ne!(System::account(&ALICE).encode(), old_account);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    let read =
      |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
    assert_eq!(read(&account_key).unwrap(), Some(old_account));
    assert_eq!(read(&reserves_key).unwrap(), Some(old_reserves));
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_named_reserve_repatriation_preserves_second_name_and_proves_original_domains() {
    use crate::tests::common::{ALICE, BOB, new_test_ext};
    use codec::Encode;
    use pallet_balances::Reserves;
    use polkadot_sdk::{
      frame_support::{
        assert_ok,
        traits::{NamedReservableCurrency, tokens::BalanceStatus},
      },
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let mut ext = new_test_ext();
    let (old_alice_account, old_bob_account, old_alice_reserves) = ext.execute_with(|| {
      assert_ok!(Balances::reserve_named(b"reserve1", &ALICE, ed));
      assert_ok!(Balances::reserve_named(b"reserve2", &ALICE, ed));
      (
        System::account(&ALICE).encode(),
        System::account(&BOB).encode(),
        Reserves::<Runtime>::get(&ALICE).encode(),
      )
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let alice_account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
    let bob_account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&BOB);
    let alice_reserves_key = Reserves::<Runtime>::hashed_key_for(&ALICE);
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_eq!(
        Balances::repatriate_reserved_named(b"reserve1", &ALICE, &BOB, ed, BalanceStatus::Free),
        Ok(0)
      );
    });
    ext.execute_with(|| {
      let reserves = Reserves::<Runtime>::get(&ALICE);
      assert_eq!(reserves.len(), 1);
      assert_eq!(reserves[0].id, *b"reserve2");
      assert_eq!(reserves[0].amount, ed);
      assert_ne!(System::account(&ALICE).encode(), old_alice_account);
      assert_ne!(System::account(&BOB).encode(), old_bob_account);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    let read =
      |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
    assert_eq!(read(&alice_account_key).unwrap(), Some(old_alice_account));
    assert_eq!(read(&bob_account_key).unwrap(), Some(old_bob_account));
    assert_eq!(read(&alice_reserves_key).unwrap(), Some(old_alice_reserves));
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_partial_named_unreserve_proves_original_account_and_reserves_domains() {
    use crate::tests::common::{ALICE, new_test_ext};
    use codec::Encode;
    use pallet_balances::Reserves;
    use polkadot_sdk::{
      frame_support::{assert_ok, traits::NamedReservableCurrency},
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let mut ext = new_test_ext();
    let (old_account, old_reserves) = ext.execute_with(|| {
      assert_ok!(Balances::reserve_named(b"reserve1", &ALICE, 2 * ed));
      (
        System::account(&ALICE).encode(),
        Reserves::<Runtime>::get(&ALICE).encode(),
      )
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
    let reserves_key = Reserves::<Runtime>::hashed_key_for(&ALICE);
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_eq!(Balances::unreserve_named(b"reserve1", &ALICE, ed), 0);
    });
    ext.execute_with(|| {
      let reserves = Reserves::<Runtime>::get(&ALICE);
      assert_eq!(reserves.len(), 1);
      assert_eq!(reserves[0].amount, ed);
      assert_ne!(System::account(&ALICE).encode(), old_account);
      assert_ne!(reserves.encode(), old_reserves);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    let read =
      |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
    assert_eq!(read(&account_key).unwrap(), Some(old_account));
    assert_eq!(read(&reserves_key).unwrap(), Some(old_reserves));
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_partial_named_reserved_repatriation_proves_original_accounts_and_reserves() {
    use crate::tests::common::{ALICE, BOB, new_test_ext};
    use codec::Encode;
    use pallet_balances::Reserves;
    use polkadot_sdk::{
      frame_support::{
        assert_ok,
        traits::{NamedReservableCurrency, tokens::BalanceStatus},
      },
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let mut ext = new_test_ext();
    let (old_alice_account, old_bob_account, old_alice_reserves) = ext.execute_with(|| {
      assert_ok!(Balances::reserve_named(b"reserve1", &ALICE, 2 * ed));
      (
        System::account(&ALICE).encode(),
        System::account(&BOB).encode(),
        Reserves::<Runtime>::get(&ALICE).encode(),
      )
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let alice_account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
    let bob_account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&BOB);
    let alice_reserves_key = Reserves::<Runtime>::hashed_key_for(&ALICE);
    let bob_reserves_key = Reserves::<Runtime>::hashed_key_for(&BOB);
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_eq!(
        Balances::repatriate_reserved_named(
          b"reserve1",
          &ALICE,
          &BOB,
          ed,
          BalanceStatus::Reserved,
        ),
        Ok(0)
      );
    });
    ext.execute_with(|| {
      assert_eq!(Reserves::<Runtime>::get(&ALICE).len(), 1);
      assert_eq!(Reserves::<Runtime>::get(&ALICE)[0].amount, ed);
      assert_eq!(Reserves::<Runtime>::get(&BOB).len(), 1);
      assert_eq!(Reserves::<Runtime>::get(&BOB)[0].amount, ed);
      assert_ne!(System::account(&ALICE).encode(), old_alice_account);
      assert_ne!(System::account(&BOB).encode(), old_bob_account);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    let read =
      |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
    assert_eq!(read(&alice_account_key).unwrap(), Some(old_alice_account));
    assert_eq!(read(&bob_account_key).unwrap(), Some(old_bob_account));
    assert_eq!(read(&alice_reserves_key).unwrap(), Some(old_alice_reserves));
    assert_eq!(read(&bob_reserves_key).unwrap(), None);
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_named_reserved_repatriation_topups_existing_destination_reserve_and_proves_original_domains()
   {
    use crate::tests::common::{ALICE, BOB, new_test_ext};
    use codec::Encode;
    use pallet_balances::Reserves;
    use polkadot_sdk::{
      frame_support::{
        assert_ok,
        traits::{NamedReservableCurrency, tokens::BalanceStatus},
      },
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let mut ext = new_test_ext();
    let (old_alice_account, old_bob_account, old_alice_reserves, old_bob_reserves) = ext
      .execute_with(|| {
        assert_ok!(Balances::reserve_named(b"reserve1", &ALICE, 2 * ed));
        assert_ok!(Balances::reserve_named(b"reserve1", &BOB, ed));
        (
          System::account(&ALICE).encode(),
          System::account(&BOB).encode(),
          Reserves::<Runtime>::get(&ALICE).encode(),
          Reserves::<Runtime>::get(&BOB).encode(),
        )
      });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let alice_account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
    let bob_account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&BOB);
    let alice_reserves_key = Reserves::<Runtime>::hashed_key_for(&ALICE);
    let bob_reserves_key = Reserves::<Runtime>::hashed_key_for(&BOB);
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_eq!(
        Balances::repatriate_reserved_named(
          b"reserve1",
          &ALICE,
          &BOB,
          ed,
          BalanceStatus::Reserved,
        ),
        Ok(0)
      );
    });
    ext.execute_with(|| {
      let alice = Reserves::<Runtime>::get(&ALICE);
      let bob = Reserves::<Runtime>::get(&BOB);
      assert_eq!(alice.len(), 1);
      assert_eq!(alice[0].amount, ed);
      assert_eq!(bob.len(), 1);
      assert_eq!(bob[0].amount, 2 * ed);
      assert_ne!(System::account(&ALICE).encode(), old_alice_account);
      assert_ne!(System::account(&BOB).encode(), old_bob_account);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    let read =
      |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
    assert_eq!(read(&alice_account_key).unwrap(), Some(old_alice_account));
    assert_eq!(read(&bob_account_key).unwrap(), Some(old_bob_account));
    assert_eq!(read(&alice_reserves_key).unwrap(), Some(old_alice_reserves));
    assert_eq!(read(&bob_reserves_key).unwrap(), Some(old_bob_reserves));
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_full_named_reserved_repatriation_removes_source_and_proves_original_accounts() {
    use crate::tests::common::{ALICE, BOB, new_test_ext};
    use codec::Encode;
    use pallet_balances::Reserves;
    use polkadot_sdk::{
      frame_support::{
        assert_ok,
        traits::{NamedReservableCurrency, tokens::BalanceStatus},
      },
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let mut ext = new_test_ext();
    let (old_alice_account, old_bob_account, old_alice_reserves) = ext.execute_with(|| {
      assert_ok!(Balances::reserve_named(b"reserve1", &ALICE, ed));
      (
        System::account(&ALICE).encode(),
        System::account(&BOB).encode(),
        Reserves::<Runtime>::get(&ALICE).encode(),
      )
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let alice_account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
    let bob_account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&BOB);
    let alice_reserves_key = Reserves::<Runtime>::hashed_key_for(&ALICE);
    let bob_reserves_key = Reserves::<Runtime>::hashed_key_for(&BOB);
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_eq!(
        Balances::repatriate_reserved_named(
          b"reserve1",
          &ALICE,
          &BOB,
          ed,
          BalanceStatus::Reserved,
        ),
        Ok(0)
      );
    });
    ext.execute_with(|| {
      assert!(!Reserves::<Runtime>::contains_key(&ALICE));
      assert_eq!(Reserves::<Runtime>::get(&BOB).len(), 1);
      assert_eq!(Reserves::<Runtime>::get(&BOB)[0].amount, ed);
      assert_ne!(System::account(&ALICE).encode(), old_alice_account);
      assert_ne!(System::account(&BOB).encode(), old_bob_account);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    let read =
      |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
    assert_eq!(read(&alice_account_key).unwrap(), Some(old_alice_account));
    assert_eq!(read(&bob_account_key).unwrap(), Some(old_bob_account));
    assert_eq!(read(&alice_reserves_key).unwrap(), Some(old_alice_reserves));
    assert_eq!(read(&bob_reserves_key).unwrap(), None);
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_full_named_free_repatriation_removes_source_and_proves_original_accounts() {
    use crate::tests::common::{ALICE, BOB, new_test_ext};
    use codec::Encode;
    use pallet_balances::Reserves;
    use polkadot_sdk::{
      frame_support::{
        assert_ok,
        traits::{NamedReservableCurrency, tokens::BalanceStatus},
      },
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let mut ext = new_test_ext();
    let (old_alice_account, old_bob_account, old_alice_reserves) = ext.execute_with(|| {
      assert_ok!(Balances::reserve_named(b"reserve1", &ALICE, ed));
      (
        System::account(&ALICE).encode(),
        System::account(&BOB).encode(),
        Reserves::<Runtime>::get(&ALICE).encode(),
      )
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let alice_account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
    let bob_account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&BOB);
    let alice_reserves_key = Reserves::<Runtime>::hashed_key_for(&ALICE);
    let bob_reserves_key = Reserves::<Runtime>::hashed_key_for(&BOB);
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_eq!(
        Balances::repatriate_reserved_named(b"reserve1", &ALICE, &BOB, ed, BalanceStatus::Free,),
        Ok(0)
      );
    });
    ext.execute_with(|| {
      assert!(!Reserves::<Runtime>::contains_key(&ALICE));
      assert!(Reserves::<Runtime>::get(&BOB).is_empty());
      assert_ne!(System::account(&ALICE).encode(), old_alice_account);
      assert_ne!(System::account(&BOB).encode(), old_bob_account);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    let read =
      |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
    assert_eq!(read(&alice_account_key).unwrap(), Some(old_alice_account));
    assert_eq!(read(&bob_account_key).unwrap(), Some(old_bob_account));
    assert_eq!(read(&alice_reserves_key).unwrap(), Some(old_alice_reserves));
    assert_eq!(read(&bob_reserves_key).unwrap(), None);
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_partial_named_free_repatriation_proves_original_accounts_and_source_reserves() {
    use crate::tests::common::{ALICE, BOB, new_test_ext};
    use codec::Encode;
    use pallet_balances::Reserves;
    use polkadot_sdk::{
      frame_support::{
        assert_ok,
        traits::{NamedReservableCurrency, tokens::BalanceStatus},
      },
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let mut ext = new_test_ext();
    let (old_alice_account, old_bob_account, old_alice_reserves) = ext.execute_with(|| {
      assert_ok!(Balances::reserve_named(b"reserve1", &ALICE, 2 * ed));
      (
        System::account(&ALICE).encode(),
        System::account(&BOB).encode(),
        Reserves::<Runtime>::get(&ALICE).encode(),
      )
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let alice_account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
    let bob_account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&BOB);
    let alice_reserves_key = Reserves::<Runtime>::hashed_key_for(&ALICE);
    let bob_reserves_key = Reserves::<Runtime>::hashed_key_for(&BOB);
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_eq!(
        Balances::repatriate_reserved_named(b"reserve1", &ALICE, &BOB, ed, BalanceStatus::Free,),
        Ok(0)
      );
    });
    ext.execute_with(|| {
      assert_eq!(Reserves::<Runtime>::get(&ALICE).len(), 1);
      assert_eq!(Reserves::<Runtime>::get(&ALICE)[0].amount, ed);
      assert!(Reserves::<Runtime>::get(&BOB).is_empty());
      assert_ne!(System::account(&ALICE).encode(), old_alice_account);
      assert_ne!(System::account(&BOB).encode(), old_bob_account);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    let read =
      |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
    assert_eq!(read(&alice_account_key).unwrap(), Some(old_alice_account));
    assert_eq!(read(&bob_account_key).unwrap(), Some(old_bob_account));
    assert_eq!(read(&alice_reserves_key).unwrap(), Some(old_alice_reserves));
    assert_eq!(read(&bob_reserves_key).unwrap(), None);
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn assets_first_reserves_insertion_authenticates_prior_absence() {
    use crate::{
      Assets,
      tests::common::{ALICE, new_test_ext},
    };
    use polkadot_sdk::{
      frame_support::{BoundedVec, assert_ok, traits::ConstU32},
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let id = 901_546u32;
    let mut ext = new_test_ext();
    ext.execute_with(|| {
      assert_ok!(Assets::force_create(
        RuntimeOrigin::root(),
        id,
        ALICE.into(),
        true,
        1
      ));
      assert!(!pallet_assets::Reserves::<Runtime>::contains_key(id));
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let key = pallet_assets::Reserves::<Runtime>::hashed_key_for(id);
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_ok!(Assets::set_reserves(
        RuntimeOrigin::signed(ALICE),
        id,
        BoundedVec::<(), ConstU32<5>>::try_from(alloc::vec![()]).unwrap()
      ));
    });
    ext.execute_with(|| {
      assert_eq!(pallet_assets::Reserves::<Runtime>::get(id).len(), 1);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    assert_eq!(
      read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &key, None, None).unwrap(),
      None
    );
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn assets_set_reserves_overwrites_without_reading_prior_config() {
    use crate::{
      Assets,
      tests::common::{ALICE, new_test_ext},
    };
    use codec::Encode;
    use polkadot_sdk::{
      frame_support::{
        BoundedVec, assert_ok,
        traits::{ConstU32, StorageInfoTrait},
      },
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let id = 901_213u32;
    let mut ext = new_test_ext();
    ext.execute_with(|| {
      assert_ok!(Assets::force_create(
        RuntimeOrigin::root(),
        id,
        ALICE.into(),
        true,
        1
      ));
      assert_ok!(Assets::set_reserves(
        RuntimeOrigin::signed(ALICE),
        id,
        BoundedVec::<(), ConstU32<5>>::try_from(alloc::vec![()]).unwrap()
      ));
    });
    ext.commit_all().unwrap();
    let old_reserves = ext.execute_with(|| pallet_assets::Reserves::<Runtime>::get(id).encode());
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let key = pallet_assets::Reserves::<Runtime>::hashed_key_for(id);
    let info = <crate::AllPalletsWithSystem as StorageInfoTrait>::storage_info();
    let reserves_info = info
      .iter()
      .find(|info| info.pallet_name == b"Assets" && info.storage_name == b"Reserves")
      .expect("Assets.Reserves storage info is declared");
    assert_eq!(reserves_info.max_size, Some(21));
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_ok!(Assets::set_reserves(
        RuntimeOrigin::signed(ALICE),
        id,
        BoundedVec::<(), ConstU32<5>>::try_from(alloc::vec![(), ()]).unwrap()
      ));
    });
    ext.execute_with(|| {
      assert_ne!(
        pallet_assets::Reserves::<Runtime>::get(id).encode(),
        old_reserves
      );
      assert_eq!(pallet_assets::Reserves::<Runtime>::get(id).len(), 2);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    assert!(
      read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &key, None, None).is_err(),
      "set_reserves overwrote the map without proof coverage of its prior value"
    );
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_lock_removal_proves_original_locks_and_domain() {
    use crate::tests::common::{ALICE, new_test_ext};
    use codec::Encode;
    use pallet_balances::Locks;
    use polkadot_sdk::{
      frame_support::traits::{LockableCurrency, StorageInfoTrait, WithdrawReasons},
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let mut ext = new_test_ext();
    ext.execute_with(|| {
      Balances::set_lock(*b"lock-one", &ALICE, 10, WithdrawReasons::all());
      Balances::set_lock(*b"lock-two", &ALICE, 20, WithdrawReasons::all());
    });
    ext.commit_all().unwrap();
    let old_locks = ext.execute_with(|| Locks::<Runtime>::get(&ALICE).encode());
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let key = Locks::<Runtime>::hashed_key_for(&ALICE);
    assert_eq!(key.len(), 80);
    let info = <crate::AllPalletsWithSystem as StorageInfoTrait>::storage_info();
    let locks_info = info
      .iter()
      .find(|info| info.pallet_name == b"Balances" && info.storage_name == b"Locks")
      .expect("Balances.Locks storage info is declared");
    assert_eq!(locks_info.max_size, Some(1299));
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      Balances::remove_lock(*b"lock-one", &ALICE);
    });
    ext.execute_with(|| {
      assert_ne!(Locks::<Runtime>::get(&ALICE).encode(), old_locks);
      assert_eq!(Locks::<Runtime>::get(&ALICE).len(), 1);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    assert_eq!(
      read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &key, None, None).unwrap(),
      Some(old_locks)
    );
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_holds_and_reserves_removal_prove_original_side_tables() {
    use crate::tests::common::{ALICE, new_test_ext};
    use codec::Encode;
    use pallet_balances::{Holds, Reserves};
    use polkadot_sdk::{
      frame_support::{
        assert_ok,
        traits::{
          NamedReservableCurrency, StorageInfoTrait, fungible::MutateHold, tokens::Precision,
        },
      },
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let reason = crate::RuntimeHoldReason::Actors(pallet_deos_actors::HoldReason::ActorState);
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let mut ext = new_test_ext();
    ext.execute_with(|| {
      assert_ok!(Balances::hold(&reason, &ALICE, ed));
      assert_ok!(Balances::reserve_named(b"reserve1", &ALICE, ed));
    });
    ext.commit_all().unwrap();
    let (old_holds, old_reserves) = ext.execute_with(|| {
      (
        Holds::<Runtime>::get(&ALICE).encode(),
        Reserves::<Runtime>::get(&ALICE).encode(),
      )
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let holds_key = Holds::<Runtime>::hashed_key_for(&ALICE);
    let reserves_key = Reserves::<Runtime>::hashed_key_for(&ALICE);
    assert_eq!((holds_key.len(), reserves_key.len()), (80, 80));
    let info = <crate::AllPalletsWithSystem as StorageInfoTrait>::storage_info();
    let max_size = |name: &[u8]| {
      info
        .iter()
        .find(|info| info.pallet_name == b"Balances" && info.storage_name == name)
        .and_then(|info| info.max_size)
    };
    assert_eq!(max_size(b"Holds"), Some(121));
    assert_eq!(max_size(b"Reserves"), Some(1249));
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_ok!(Balances::release(&reason, &ALICE, ed, Precision::Exact));
      assert_eq!(Balances::unreserve_named(b"reserve1", &ALICE, ed), 0);
    });
    ext.execute_with(|| {
      assert_ne!(Holds::<Runtime>::get(&ALICE).encode(), old_holds);
      assert_ne!(Reserves::<Runtime>::get(&ALICE).encode(), old_reserves);
      assert!(Holds::<Runtime>::get(&ALICE).is_empty());
      assert!(Reserves::<Runtime>::get(&ALICE).is_empty());
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    let read = |key: &[u8]| {
      read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None).unwrap()
    };
    assert_eq!(read(&holds_key), Some(old_holds));
    assert_eq!(read(&reserves_key), Some(old_reserves));
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_nonlast_hold_release_preserves_other_reason_and_proves_original_domains() {
    use crate::tests::common::{ALICE, new_test_ext};
    use codec::Encode;
    use pallet_balances::Holds;
    use polkadot_sdk::{
      frame_support::{
        assert_ok,
        traits::{fungible::MutateHold, tokens::Precision},
      },
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let actor_reason = crate::RuntimeHoldReason::Actors(pallet_deos_actors::HoldReason::ActorState);
    let preimage_reason =
      crate::RuntimeHoldReason::Preimage(polkadot_sdk::pallet_preimage::HoldReason::Preimage);
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let mut ext = new_test_ext();
    let (old_account, old_holds) = ext.execute_with(|| {
      assert_ok!(Balances::hold(&actor_reason, &ALICE, ed));
      assert_ok!(Balances::hold(&preimage_reason, &ALICE, ed));
      assert_eq!(Holds::<Runtime>::get(&ALICE).len(), 2);
      (
        System::account(&ALICE).encode(),
        Holds::<Runtime>::get(&ALICE).encode(),
      )
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
    let holds_key = Holds::<Runtime>::hashed_key_for(&ALICE);
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_ok!(<Balances as MutateHold<crate::AccountId>>::release(
        &actor_reason,
        &ALICE,
        ed,
        Precision::Exact,
      ));
    });
    ext.execute_with(|| {
      assert_eq!(Holds::<Runtime>::get(&ALICE).len(), 1);
      assert_eq!(Holds::<Runtime>::get(&ALICE)[0].amount, ed);
      assert_eq!(Holds::<Runtime>::get(&ALICE)[0].id, preimage_reason);
      assert_ne!(System::account(&ALICE).encode(), old_account);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    let read =
      |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
    assert_eq!(read(&account_key).unwrap(), Some(old_account));
    assert_eq!(read(&holds_key).unwrap(), Some(old_holds));
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_partial_hold_release_proves_original_account_and_holds_domain() {
    use crate::tests::common::{ALICE, new_test_ext};
    use codec::Encode;
    use pallet_balances::Holds;
    use polkadot_sdk::{
      frame_support::{
        assert_ok,
        traits::{fungible::MutateHold, tokens::Precision},
      },
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let reason = crate::RuntimeHoldReason::Actors(pallet_deos_actors::HoldReason::ActorState);
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let mut ext = new_test_ext();
    let (old_account, old_holds) = ext.execute_with(|| {
      assert_ok!(Balances::hold(&reason, &ALICE, 2 * ed));
      (
        System::account(&ALICE).encode(),
        Holds::<Runtime>::get(&ALICE).encode(),
      )
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
    let holds_key = Holds::<Runtime>::hashed_key_for(&ALICE);
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_ok!(Balances::release(&reason, &ALICE, ed, Precision::Exact));
    });
    ext.execute_with(|| {
      let holds = Holds::<Runtime>::get(&ALICE);
      assert_eq!(holds.len(), 1);
      assert_eq!(holds[0].amount, ed);
      assert_ne!(System::account(&ALICE).encode(), old_account);
      assert_ne!(holds.encode(), old_holds);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    let read =
      |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
    assert_eq!(read(&account_key).unwrap(), Some(old_account));
    assert_eq!(read(&holds_key).unwrap(), Some(old_holds));
  }

  #[test]
  fn native_unnamed_release_preserves_full_named_reserves_and_holds() {
    use crate::tests::common::{ALICE, new_test_ext};
    use codec::Encode;
    use pallet_balances::{Holds, Reserves};
    use polkadot_sdk::frame_support::{
      assert_noop, assert_ok,
      traits::{
        NamedReservableCurrency, ReservableCurrency, fungible::MutateHold, tokens::Precision,
      },
    };
    new_test_ext().execute_with(|| {
      let reason = crate::RuntimeHoldReason::Actors(pallet_deos_actors::HoldReason::ActorState);
      let ed = crate::EXISTENTIAL_DEPOSIT;
      let free = Balances::free_balance(&ALICE);
      assert_ok!(Balances::hold(&reason, &ALICE, ed));
      for i in (0u64..50).rev() {
        assert_ok!(Balances::reserve_named(&i.to_le_bytes(), &ALICE, 1));
      }
      assert_noop!(
        Balances::reserve_named(&50u64.to_le_bytes(), &ALICE, 1),
        pallet_balances::Error::<Runtime>::TooManyReserves
      );
      let rows = || {
        (
          Holds::<Runtime>::get(ALICE).encode(),
          Reserves::<Runtime>::get(ALICE).encode(),
        )
      };
      let before = rows();
      assert_eq!((before.0.len(), before.1.len()), (19, 1201));
      assert_eq!(Holds::<Runtime>::hashed_key_for(ALICE).len(), 80);
      assert_eq!(Reserves::<Runtime>::hashed_key_for(ALICE).len(), 80);
      assert_ok!(Balances::reserve(&ALICE, ed));
      assert_eq!(rows(), before);
      assert_eq!(Balances::unreserve(&ALICE, 2 * ed + 50), ed + 50);
      assert_eq!(rows(), before);
      assert_eq!(Balances::reserved_balance(&ALICE), ed + 50);
      assert_eq!(System::consumers(&ALICE), 1);
      for i in 0u64..50 {
        assert_eq!(Balances::unreserve_named(&i.to_le_bytes(), &ALICE, 1), 0);
      }
      assert!(!Reserves::<Runtime>::contains_key(ALICE));
      assert_eq!(System::consumers(&ALICE), 1);
      assert_eq!(
        Balances::release(&reason, &ALICE, ed, Precision::Exact),
        Ok(ed)
      );
      assert!(!Holds::<Runtime>::contains_key(ALICE));
      assert_eq!(System::consumers(&ALICE), 0);
      assert_eq!(Balances::free_balance(&ALICE), free);
    });
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_partial_force_unreserve_named_preserves_row_and_proves_original_state() {
    use crate::tests::common::{ALICE, new_test_ext};
    use codec::Encode;
    use pallet_balances::Reserves;
    use polkadot_sdk::{
      frame_support::{assert_ok, traits::NamedReservableCurrency},
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let id = *b"partunrx";
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let mut ext = new_test_ext();
    let (old_account, old_reserves) = ext.execute_with(|| {
      assert_ok!(Balances::reserve_named(&id, &ALICE, 2 * ed));
      (
        System::account(&ALICE).encode(),
        Reserves::<Runtime>::get(&ALICE).encode(),
      )
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
    let reserves_key = Reserves::<Runtime>::hashed_key_for(&ALICE);
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_ok!(Balances::force_unreserve_named(
        RuntimeOrigin::root(),
        id,
        ALICE.into(),
        ed
      ));
    });
    ext.execute_with(|| {
      assert!(Reserves::<Runtime>::contains_key(&ALICE));
      assert_ne!(Reserves::<Runtime>::get(&ALICE).encode(), old_reserves);
      assert_ne!(System::account(&ALICE).encode(), old_account);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    assert_eq!(
      read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &account_key, None, None).unwrap(),
      Some(old_account)
    );
    assert_eq!(
      read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &reserves_key, None, None).unwrap(),
      Some(old_reserves)
    );
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_force_unreserve_proves_original_account_domain() {
    use crate::tests::common::{ALICE, new_test_ext};
    use codec::Encode;
    use polkadot_sdk::{
      frame_support::{assert_ok, traits::ReservableCurrency},
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let mut ext = new_test_ext();
    let old_account = ext.execute_with(|| {
      assert_ok!(Balances::reserve(&ALICE, ed));
      System::account(&ALICE).encode()
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_ok!(Balances::force_unreserve(
        RuntimeOrigin::root(),
        ALICE.into(),
        ed
      ));
    });
    ext.execute_with(|| {
      assert_eq!(Balances::reserved_balance(&ALICE), 0);
      assert_ne!(System::account(&ALICE).encode(), old_account);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    assert_eq!(
      read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &key, None, None).unwrap(),
      Some(old_account)
    );
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_force_unreserve_named_proves_original_account_and_reserves_domains() {
    use crate::tests::common::{ALICE, new_test_ext};
    use codec::Encode;
    use pallet_balances::Reserves;
    use polkadot_sdk::{
      frame_support::{assert_ok, traits::NamedReservableCurrency},
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let id = *b"forceunr";
    let amount = crate::EXISTENTIAL_DEPOSIT;
    let mut ext = new_test_ext();
    let (old_account, old_reserves) = ext.execute_with(|| {
      assert_ok!(Balances::reserve_named(&id, &ALICE, amount));
      (
        System::account(&ALICE).encode(),
        Reserves::<Runtime>::get(&ALICE).encode(),
      )
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
    let reserves_key = Reserves::<Runtime>::hashed_key_for(&ALICE);
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_ok!(Balances::force_unreserve_named(
        RuntimeOrigin::root(),
        id,
        ALICE.into(),
        amount
      ));
    });
    ext.execute_with(|| {
      assert!(!Reserves::<Runtime>::contains_key(&ALICE));
      assert_ne!(System::account(&ALICE).encode(), old_account);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    assert_eq!(
      read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &account_key, None, None).unwrap(),
      Some(old_account)
    );
    assert_eq!(
      read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &reserves_key, None, None).unwrap(),
      Some(old_reserves)
    );
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_nonlast_force_unreserve_named_preserves_second_reserve_and_proves_original_domains() {
    use crate::tests::common::{ALICE, new_test_ext};
    use codec::Encode;
    use pallet_balances::Reserves;
    use polkadot_sdk::{
      frame_support::{assert_ok, traits::NamedReservableCurrency},
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let id1 = *b"reserve1";
    let id2 = *b"reserve2";
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let mut ext = new_test_ext();
    let (old_account, old_reserves) = ext.execute_with(|| {
      assert_ok!(Balances::reserve_named(&id1, &ALICE, ed));
      assert_ok!(Balances::reserve_named(&id2, &ALICE, ed));
      (
        System::account(&ALICE).encode(),
        Reserves::<Runtime>::get(&ALICE).encode(),
      )
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
    let reserves_key = Reserves::<Runtime>::hashed_key_for(&ALICE);
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_ok!(Balances::force_unreserve_named(
        RuntimeOrigin::root(),
        id1,
        ALICE.into(),
        ed
      ));
    });
    ext.execute_with(|| {
      let reserves = Reserves::<Runtime>::get(&ALICE);
      assert_eq!(reserves.len(), 1);
      assert_eq!(reserves[0].id, id2);
      assert_eq!(reserves[0].amount, ed);
      assert_ne!(System::account(&ALICE).encode(), old_account);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    let read =
      |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
    assert_eq!(read(&account_key).unwrap(), Some(old_account));
    assert_eq!(read(&reserves_key).unwrap(), Some(old_reserves));
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_named_reserved_slash_proves_original_account_reserves_and_issuance_domains() {
    use crate::tests::common::{ALICE, new_test_ext};
    use codec::Encode;
    use pallet_balances::{Reserves, TotalIssuance};
    use polkadot_sdk::{
      frame_support::{assert_ok, traits::NamedReservableCurrency},
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let mut ext = new_test_ext();
    let (old_account, old_reserves, old_total) = ext.execute_with(|| {
      assert_ok!(Balances::reserve_named(b"reserve1", &ALICE, ed));
      (
        System::account(&ALICE).encode(),
        Reserves::<Runtime>::get(&ALICE).encode(),
        TotalIssuance::<Runtime>::get(),
      )
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
    let reserves_key = Reserves::<Runtime>::hashed_key_for(&ALICE);
    let total_key = TotalIssuance::<Runtime>::hashed_key();
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      let (imbalance, remainder) = Balances::slash_reserved_named(b"reserve1", &ALICE, ed);
      assert_eq!(remainder, 0);
      drop(imbalance);
    });
    ext.execute_with(|| {
      assert!(!Reserves::<Runtime>::contains_key(&ALICE));
      assert_ne!(System::account(&ALICE).encode(), old_account);
      assert_eq!(Balances::total_issuance(), old_total - ed);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    let read =
      |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
    assert_eq!(read(&account_key).unwrap(), Some(old_account));
    assert_eq!(read(&reserves_key).unwrap(), Some(old_reserves));
    assert_eq!(read(&total_key).unwrap(), Some(old_total.encode()));
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_nonlast_named_reserve_slash_preserves_second_name_and_proves_original_domains() {
    use crate::tests::common::{ALICE, new_test_ext};
    use codec::Encode;
    use pallet_balances::{Reserves, TotalIssuance};
    use polkadot_sdk::{
      frame_support::{assert_ok, traits::NamedReservableCurrency},
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let mut ext = new_test_ext();
    let (old_account, old_reserves, old_total) = ext.execute_with(|| {
      assert_ok!(Balances::reserve_named(b"reserve1", &ALICE, ed));
      assert_ok!(Balances::reserve_named(b"reserve2", &ALICE, ed));
      (
        System::account(&ALICE).encode(),
        Reserves::<Runtime>::get(&ALICE).encode(),
        TotalIssuance::<Runtime>::get(),
      )
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
    let reserves_key = Reserves::<Runtime>::hashed_key_for(&ALICE);
    let total_key = TotalIssuance::<Runtime>::hashed_key();
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      let (imbalance, remainder) = Balances::slash_reserved_named(b"reserve1", &ALICE, ed);
      assert_eq!(remainder, 0);
      drop(imbalance);
    });
    ext.execute_with(|| {
      let reserves = Reserves::<Runtime>::get(&ALICE);
      assert_eq!(reserves.len(), 1);
      assert_eq!(reserves[0].id, *b"reserve2");
      assert_eq!(reserves[0].amount, ed);
      assert_ne!(System::account(&ALICE).encode(), old_account);
      assert_eq!(Balances::total_issuance(), old_total - ed);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    let read =
      |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
    assert_eq!(read(&account_key).unwrap(), Some(old_account));
    assert_eq!(read(&reserves_key).unwrap(), Some(old_reserves));
    assert_eq!(read(&total_key).unwrap(), Some(old_total.encode()));
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_partial_named_reserve_slash_preserves_second_name_and_proves_original_domains() {
    use crate::tests::common::{ALICE, new_test_ext};
    use codec::Encode;
    use pallet_balances::{Reserves, TotalIssuance};
    use polkadot_sdk::{
      frame_support::{assert_ok, traits::NamedReservableCurrency},
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let mut ext = new_test_ext();
    let (old_account, old_reserves, old_total) = ext.execute_with(|| {
      assert_ok!(Balances::reserve_named(b"reserve1", &ALICE, 2 * ed));
      assert_ok!(Balances::reserve_named(b"reserve2", &ALICE, ed));
      (
        System::account(&ALICE).encode(),
        Reserves::<Runtime>::get(&ALICE).encode(),
        TotalIssuance::<Runtime>::get(),
      )
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
    let reserves_key = Reserves::<Runtime>::hashed_key_for(&ALICE);
    let total_key = TotalIssuance::<Runtime>::hashed_key();
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      let (imbalance, remainder) = Balances::slash_reserved_named(b"reserve1", &ALICE, ed);
      assert_eq!(remainder, 0);
      drop(imbalance);
    });
    ext.execute_with(|| {
      let reserves = Reserves::<Runtime>::get(&ALICE);
      assert_eq!(reserves.len(), 2);
      assert_eq!(
        reserves
          .iter()
          .find(|reserve| reserve.id == *b"reserve1")
          .expect("reserve1 row")
          .amount,
        ed
      );
      assert_eq!(
        reserves
          .iter()
          .find(|reserve| reserve.id == *b"reserve2")
          .expect("reserve2 row")
          .amount,
        ed
      );
      assert_ne!(System::account(&ALICE).encode(), old_account);
      assert_eq!(Balances::total_issuance(), old_total - ed);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    let read =
      |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
    assert_eq!(read(&account_key).unwrap(), Some(old_account));
    assert_eq!(read(&reserves_key).unwrap(), Some(old_reserves));
    assert_eq!(read(&total_key).unwrap(), Some(old_total.encode()));
  }

  #[test]
  #[cfg(not(feature = "runtime-benchmarks"))]
  fn native_partial_named_reserved_slash_preserves_row_and_proves_original_domains() {
    use crate::tests::common::{ALICE, new_test_ext};
    use codec::Encode;
    use pallet_balances::{Reserves, TotalIssuance};
    use polkadot_sdk::{
      frame_support::{assert_ok, traits::NamedReservableCurrency},
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let mut ext = new_test_ext();
    let (old_account, old_reserves, old_total) = ext.execute_with(|| {
      assert_ok!(Balances::reserve_named(b"reserve1", &ALICE, 2 * ed));
      (
        System::account(&ALICE).encode(),
        Reserves::<Runtime>::get(&ALICE).encode(),
        TotalIssuance::<Runtime>::get(),
      )
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
    let reserves_key = Reserves::<Runtime>::hashed_key_for(&ALICE);
    let total_key = TotalIssuance::<Runtime>::hashed_key();
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      let (imbalance, remainder) = Balances::slash_reserved_named(b"reserve1", &ALICE, ed);
      assert_eq!(remainder, 0);
      drop(imbalance);
    });
    ext.execute_with(|| {
      assert_eq!(Reserves::<Runtime>::get(&ALICE).len(), 1);
      assert_eq!(Reserves::<Runtime>::get(&ALICE)[0].amount, ed);
      assert_ne!(System::account(&ALICE).encode(), old_account);
      assert_eq!(Balances::total_issuance(), old_total - ed);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    let read =
      |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
    assert_eq!(read(&account_key).unwrap(), Some(old_account));
    assert_eq!(read(&reserves_key).unwrap(), Some(old_reserves));
    assert_eq!(read(&total_key).unwrap(), Some(old_total.encode()));
  }

  #[test]
  fn native_named_reserve_cleanup_has_one_slash_event_and_no_empty_source_row() {
    use crate::tests::common::{ALICE, BOB, new_test_ext};
    use polkadot_sdk::frame_support::{
      assert_ok,
      traits::{NamedReservableCurrency, tokens::BalanceStatus},
    };
    new_test_ext().execute_with(|| {
      let id = *b"sdkcheck";
      let amount = crate::EXISTENTIAL_DEPOSIT;
      assert_ok!(Balances::reserve_named(&id, &ALICE, amount));
      System::reset_events();
      let (imbalance, remainder) = Balances::slash_reserved_named(&id, &ALICE, amount);
      assert_eq!(remainder, 0);
      drop(imbalance);
      assert!(!pallet_balances::Reserves::<Runtime>::contains_key(ALICE));
      assert_eq!(
        System::events()
          .iter()
          .filter(|record| matches!(
            record.event,
            RuntimeEvent::Balances(pallet_balances::Event::Slashed { .. })
          ))
          .count(),
        1
      );
      assert_ok!(Balances::reserve_named(&id, &ALICE, amount));
      assert_eq!(
        Balances::repatriate_reserved_named(&id, &ALICE, &BOB, amount, BalanceStatus::Free),
        Ok(0)
      );
      assert!(!pallet_balances::Reserves::<Runtime>::contains_key(ALICE));
      assert!(!pallet_balances::Reserves::<Runtime>::contains_key(BOB));
    });
  }

  #[test]
  fn native_held_balance_prevents_total_overflow_and_final_release_removes_hold_row() {
    use crate::tests::common::{ALICE, new_test_ext};
    use polkadot_sdk::frame_support::{
      assert_noop, assert_ok,
      traits::{
        fungible::{Inspect, MutateHold, Unbalanced},
        tokens::Precision,
      },
    };
    new_test_ext().execute_with(|| {
      let reason = crate::RuntimeHoldReason::Actors(pallet_deos_actors::HoldReason::ActorState);
      let held = crate::EXISTENTIAL_DEPOSIT;
      assert_ok!(Balances::hold(&reason, &ALICE, held));
      let free = <Balances as Inspect<AccountId>>::balance(&ALICE);
      assert_noop!(
        <Balances as Unbalanced<AccountId>>::increase_balance(
          &ALICE,
          Balance::MAX - free,
          Precision::Exact
        ),
        polkadot_sdk::sp_runtime::ArithmeticError::Overflow
      );
      assert_eq!(
        Balances::release(&reason, &ALICE, held, Precision::Exact),
        Ok(held)
      );
      assert!(!pallet_balances::Holds::<Runtime>::contains_key(ALICE));
      assert_eq!(
        <Balances as Inspect<AccountId>>::balance(&ALICE),
        free + held
      );
    });
  }

  #[test]
  fn actor_asset_adapter_moves_existing_units_at_max_issuance() {
    use crate::{
      Assets,
      configs::actor_config::TmctolAssetOps,
      tests::common::{ALICE, BOB, new_test_ext},
    };
    use pallet_deos_actors::AssetOps;
    use polkadot_sdk::frame_support::assert_ok;

    new_test_ext().execute_with(|| {
      let id = 4_244;
      assert_ok!(Assets::force_create(
        RuntimeOrigin::root(),
        id,
        ALICE.into(),
        true,
        10
      ));
      for (who, amount) in [(ALICE, 100), (BOB, Balance::MAX - 100)] {
        assert_ok!(Assets::mint(
          RuntimeOrigin::signed(ALICE),
          id,
          who.into(),
          amount
        ));
      }
      // This exercises the transactional host port, not User admission or a scheduled Step.
      assert_ok!(TmctolAssetOps::transfer(
        &ALICE,
        &BOB,
        AssetKind::Local(id),
        95
      ));
      assert_eq!(Assets::maybe_balance(id, ALICE), None);
      assert_eq!(Assets::balance(id, BOB), Balance::MAX);
      assert_eq!(Assets::total_supply(id), Balance::MAX);
    });
  }

  #[test]
  fn approved_asset_transfer_bounds_the_complete_dust_sweeping_debit() {
    use crate::{
      Assets,
      tests::common::{ALICE, BOB, CHARLIE, new_test_ext},
    };
    use polkadot_sdk::frame_support::{assert_noop, assert_ok, traits::fungibles::Inspect};
    for (amount, approval, debit) in [(90, 90, Some(90)), (95, 95, None), (95, 100, Some(100))] {
      new_test_ext().execute_with(|| {
        assert_ok!(Assets::force_create(
          RuntimeOrigin::root(),
          12,
          ALICE.into(),
          true,
          10
        ));
        assert_ok!(Assets::mint(
          RuntimeOrigin::signed(ALICE),
          12,
          ALICE.into(),
          100
        ));
        assert_ok!(Assets::approve_transfer(
          RuntimeOrigin::signed(ALICE),
          12,
          BOB.into(),
          approval
        ));
        let transfer = || {
          Assets::transfer_approved(
            RuntimeOrigin::signed(BOB),
            12,
            ALICE.into(),
            CHARLIE.into(),
            amount,
          )
        };
        if let Some(debit) = debit {
          assert_ok!(transfer());
          assert_eq!(Assets::balance(12, &ALICE), 100 - debit);
          assert_eq!(Assets::balance(12, &CHARLIE), debit);
          assert!(!pallet_assets::Approvals::<Runtime>::contains_key((
            12, ALICE, BOB
          )));
        } else {
          assert_noop!(transfer(), pallet_assets::Error::<Runtime>::Unapproved);
          assert_eq!(Assets::balance(12, &ALICE), 100);
          assert_eq!(Assets::balance(12, &CHARLIE), 0);
        }
        assert_eq!(Assets::total_issuance(12), 100);
      });
    }
  }

  #[test]
  fn asset_sufficiency_is_forwarded_through_the_runtime_union() {
    use crate::{
      Assets,
      tests::common::{ALICE, new_test_ext},
    };
    use polkadot_sdk::frame_support::{assert_ok, traits::fungibles::Inspect};
    type RuntimeAssets = <Runtime as pallet_asset_conversion::Config>::Assets;
    new_test_ext().execute_with(|| {
      let foreign = primitives::assets::TYPE_FOREIGN | 7;
      for (id, sufficient) in [(12, true), (foreign, false)] {
        assert_ok!(Assets::force_create(
          RuntimeOrigin::root(),
          id,
          ALICE.into(),
          sufficient,
          10
        ));
        assert_eq!(Assets::is_sufficient(id), sufficient);
        let asset = if id == 12 {
          AssetKind::Local(id)
        } else {
          AssetKind::Foreign(id)
        };
        assert_eq!(RuntimeAssets::is_sufficient(asset), sufficient);
      }
      assert!(!RuntimeAssets::is_sufficient(AssetKind::Native));
      assert!(!RuntimeAssets::is_sufficient(AssetKind::Local(13)));
    });
  }

  #[test]
  fn reference_runtime_xyk_and_withdrawal_fees_are_independent_zero_parameters() {
    assert_eq!(XykLpFee::get(), polkadot_sdk::sp_runtime::Permill::zero());
    assert_eq!(
      LiquidityWithdrawalFee::get(),
      polkadot_sdk::sp_runtime::Permill::zero()
    );
    assert_eq!(
      <Runtime as pallet_asset_conversion::Config>::LPFee::get(),
      XykLpFee::get()
    );
    assert_eq!(
      <Runtime as pallet_asset_conversion::Config>::LiquidityWithdrawalFee::get(),
      LiquidityWithdrawalFee::get()
    );
    assert_eq!(
      super::super::deos_router_config::DeosRouterFee::get(),
      polkadot_sdk::sp_runtime::Perbill::from_rational(5u32, 1_000u32)
    );
  }

  #[test]
  fn canonical_pool_locator_rejects_same_ledger_and_noncanonical_pairs() {
    let id = primitives::TYPE_FOREIGN | 7;
    assert!(DeosPoolLocator::pool_id(&AssetKind::Local(id), &AssetKind::Foreign(id)).is_err());
    assert!(DeosPoolLocator::pool_id(&AssetKind::Native, &AssetKind::Local(id)).is_err());
    assert!(
      DeosPoolLocator::pool_id(
        &AssetKind::Native,
        &AssetKind::Foreign(primitives::TYPE_PROTOCOL | 7),
      )
      .is_err()
    );
  }

  #[test]
  fn canonical_pool_locator_orders_distinct_physical_assets_once() {
    let foreign = AssetKind::Foreign(primitives::TYPE_FOREIGN | 7);
    let expected = (AssetKind::Native, foreign);
    assert_eq!(
      DeosPoolLocator::pool_id(&foreign, &AssetKind::Native),
      Ok(expected)
    );
    assert_eq!(
      DeosPoolLocator::pool_id(&AssetKind::Native, &foreign),
      Ok(expected)
    );
    assert!(DeosPoolLocator::address(&expected).is_ok());
  }

  #[test]
  fn genesis_protocol_asset_policy_exposes_well_known_veto_asset() {
    let assets = genesis_protocol_assets();
    assert_eq!(assets.len(), 1);
    assert_eq!(
      assets[0],
      (
        primitives::ecosystem::protocol_tokens::VETO_ASSET_ID,
        AssetRegistryAccount::get(),
        true,
        1,
      )
    );
  }

  #[test]
  fn genesis_protocol_asset_metadata_matches_well_known_veto_definition() {
    let metadata = genesis_protocol_asset_metadata();
    assert_eq!(metadata.len(), 1);
    assert_eq!(
      metadata[0].0,
      primitives::ecosystem::protocol_tokens::VETO_ASSET_ID
    );
    assert_eq!(metadata[0].1, b"Veto Governance Token".to_vec());
    assert_eq!(metadata[0].2, b"VETO".to_vec());
    assert_eq!(metadata[0].3, 12);
  }
}
