#[cfg(all(test, not(feature = "runtime-benchmarks")))]
use super::close_binding::CloseBinding as SiblingRouter;
use super::{PriceForParentDelivery, RuntimeAddressEventIngress, RuntimeFeeCollector};
#[cfg(any(not(test), feature = "runtime-benchmarks"))]
use crate::XcmpQueue as SiblingRouter;
use crate::{
  AccountId, AllPalletsWithSystem, AssetRegistry, Assets, Balance, Balances, ParachainInfo,
  ParachainSystem, PolkadotXcm, Runtime, RuntimeCall, RuntimeEvent, RuntimeOrigin, WeightToFee,
};
#[cfg(any(test, feature = "runtime-benchmarks"))]
use alloc::boxed::Box;
use alloc::vec::Vec;

use polkadot_sdk::{
  staging_xcm as xcm, staging_xcm_builder as xcm_builder, staging_xcm_executor as xcm_executor, *,
};

#[cfg(any(test, feature = "runtime-benchmarks"))]
use frame_support::traits::tokens::imbalance::{ImbalanceAccounting, UnsafeConstructorDestructor};
use frame_support::{
  parameter_types,
  traits::{
    ConstU32, Contains, ContainsPair, Everything, Imbalance, Nothing, TryDrop, fungible, fungibles,
    tokens::{Precision, imbalance::UnsafeManualAccounting},
  },
  weights::Weight,
};
use frame_system::EnsureRoot;
use pallet_xcm::XcmPassthrough;
use polkadot_sdk::polkadot_parachain_primitives::primitives::Sibling;
use polkadot_sdk::polkadot_sdk_frame::traits::Disabled;
use primitives::AssetKind;
use xcm::latest::Error as XcmError;
use xcm::latest::prelude::*;
use xcm_builder::{
  AccountId32Aliases, AllowExplicitUnpaidExecutionFrom, AllowTopLevelPaidExecutionFrom,
  ConvertedConcreteId, DenyRecursively, DenyReserveTransferToRelayChain, DenyThenTry,
  EnsureXcmOrigin, FixedWeightBounds, FrameTransactionalProcessor, FungibleAdapter,
  FungiblesAdapter, IsConcrete, NativeAsset, NoChecking, ParentIsPreset, RelayChainAsNative,
  SiblingParachainAsNative, SiblingParachainConvertsVia, SignedAccountId32AsNative,
  SignedToAccountId32, SovereignSignedViaLocation, TakeWeightCredit, TrailingSetTopicAsId,
  UsingComponents, WithComputedOrigin, WithUniqueTopic,
};
use xcm_executor::{
  AssetsInHolding, XcmExecutor,
  traits::{ConvertLocation, TransactAsset},
};

parameter_types! {
  // The executor permits twice this count on checked ingress. FixedWeightBounds uses
  // a one-asset deposit weight, not a per-asset charge within DepositAsset.
  pub const MaxAssetsIntoHolding: u32 = 1;
  pub const MaxInstructions: u32 = 100;
  pub const NativeLocation: Location = Location::here();
  pub const RelayLocation: Location = Location::parent();
  pub const RelayNetwork: Option<NetworkId> = None;
  pub RelayChainOrigin: RuntimeOrigin = cumulus_pallet_xcm::Origin::Relay.into();
  // For the real deployment, it is recommended to set `RelayNetwork` according to the relay chain
  // and prepend `UniversalLocation` with `GlobalConsensus(RelayNetwork::get())`.
  pub UniversalLocation: InteriorLocation = Parachain(ParachainInfo::parachain_id().into()).into();
  pub UnitWeightCost: Weight =
    <crate::weights::pallet_deos_actors::SubstrateWeight<Runtime> as pallet_deos_actors::WeightInfo>::xcm_asset_deposit();
}

/// Type for specifying how a `Location` can be converted into an `AccountId`. This is used
/// when determining ownership of accounts for asset transacting and when attempting to use XCM
/// `Transact` in order to determine the dispatch Origin.
pub type LocationToAccountId = (
  // The parent (Relay-chain) origin converts to the parent `AccountId`.
  ParentIsPreset<AccountId>,
  // Sibling parachain origins convert to AccountId via the `ParaId::into`.
  SiblingParachainConvertsVia<Sibling, AccountId>,
  // Straight up local `AccountId32` origins just alias directly to `AccountId`.
  AccountId32Aliases<RelayNetwork, AccountId>,
);

/// Means for transacting assets on this chain.
pub type LocalAssetTransactor = FungibleAdapter<
  // Use this currency:
  Balances,
  // Use this currency when it is a fungible asset matching the given location or name:
  IsConcrete<NativeLocation>,
  // Do a simple punn to convert an AccountId32 Location into a native chain account ID:
  LocationToAccountId,
  // Our chain's account ID type (we can't get away without mentioning it explicitly):
  AccountId,
  // We don't track any teleports.
  (),
>;

/// This type generates a deterministic AssetId from a Location.
/// It is used by `pallet-asset-registry` to propose IDs for new assets.
pub struct LocationToAssetId;
impl polkadot_sdk::sp_runtime::traits::Convert<Location, u32> for LocationToAssetId {
  fn convert(location: Location) -> u32 {
    use codec::Encode;
    use polkadot_sdk::sp_io::hashing::blake2_256;
    use primitives::assets::{MASK_INDEX, TYPE_FOREIGN};

    let encoded = location.encode();
    let hash = blake2_256(&encoded);

    // Take first 4 bytes to form a u32
    let mut bytes = [0u8; 4];
    bytes.copy_from_slice(&hash[0..4]);
    let derived_id = u32::from_le_bytes(bytes);

    // Map to Foreign namespace (0xF...)
    // This ensures no collision with Native, Local, Stable, etc.
    let asset_id = TYPE_FOREIGN | (derived_id & MASK_INDEX);

    asset_id
  }
}

pub type ForeignAssetsTransactor = FungiblesAdapter<
  Assets,
  ConvertedConcreteId<
    u32,
    Balance,
    ForeignClassLookup,
    polkadot_sdk::sp_runtime::traits::TryConvertInto,
  >,
  LocationToAccountId,
  AccountId,
  NoChecking,
  CheckingAccount,
>;

pub struct CheckingAccount;
impl frame_support::traits::Get<AccountId> for CheckingAccount {
  fn get() -> AccountId {
    AccountId::from([0u8; 32])
  }
}

pub struct ForeignAssetsFromSibling;
impl ContainsPair<Asset, Location> for ForeignAssetsFromSibling {
  fn contains(asset: &Asset, origin: &Location) -> bool {
    let AssetId(location) = &asset.id;
    location.starts_with(origin)
  }
}

type BaseAssetTransactor = (LocalAssetTransactor, ForeignAssetsTransactor);

pub struct ActorAwareAssetTransactor;

impl ActorAwareAssetTransactor {
  fn to_asset_kind_and_amount(what: &Asset) -> Option<(AssetKind, Balance)> {
    let amount = match what.fun {
      Fungible(value) => value,
      _ => return None,
    };
    let AssetId(location) = &what.id;
    if location == &NativeLocation::get() {
      return Some((AssetKind::Native, amount));
    }
    let foreign_id = ForeignClassLookup::location_to_asset(location.clone())?;
    Some((AssetKind::Foreign(foreign_id), amount))
  }

  fn preflight_ingress(
    what: &Asset,
    who: &Location,
    context: Option<&XcmContext>,
  ) -> Result<(), XcmError> {
    let Some(recipient) =
      <LocationToAccountId as ConvertLocation<AccountId>>::convert_location(who)
    else {
      return Ok(());
    };
    let Some((asset, amount)) = Self::to_asset_kind_and_amount(what) else {
      return Ok(());
    };
    let source = context
      .and_then(|ctx| ctx.origin.as_ref())
      .and_then(|origin| {
        <LocationToAccountId as ConvertLocation<AccountId>>::convert_location(origin)
      });
    match source {
      Some(source) => {
        RuntimeAddressEventIngress::preflight_xcm_inbound(&recipient, asset, amount, &source)
      }
      None => {
        RuntimeAddressEventIngress::preflight_inbound_without_source(&recipient, asset, amount)
      }
    }
    .map_err(|_| XcmError::FailedToTransactAsset("Actors ingress preflight failed"))
  }

  /// Notify against the credited ledger before consuming the incoming holding.
  /// The transaction restores both ledger and consequence if notification refuses.
  fn precommit_ingress(
    what: &Asset,
    who: &Location,
    context: Option<&XcmContext>,
  ) -> Result<(), XcmError> {
    let Some(recipient) =
      <LocationToAccountId as ConvertLocation<AccountId>>::convert_location(who)
    else {
      return Ok(());
    };
    let Some((asset, amount)) = Self::to_asset_kind_and_amount(what) else {
      return Ok(());
    };
    let source = context
      .and_then(|ctx| ctx.origin.as_ref())
      .and_then(|origin| {
        <LocationToAccountId as ConvertLocation<AccountId>>::convert_location(origin)
      });
    if let Some(source) = source {
      return RuntimeAddressEventIngress::on_xcm_inbound(&recipient, asset, amount, &source)
        .map_err(|_| XcmError::FailedToTransactAsset("Actors funding precommit failed"));
    }
    RuntimeAddressEventIngress::on_inbound_without_source(&recipient, asset, amount)
      .map_err(|_| XcmError::FailedToTransactAsset("Actors ingress precommit failed"))
  }

  fn deposit_native(
    mut what: AssetsInHolding,
    asset: &Asset,
    recipient: &AccountId,
    who: &Location,
    context: Option<&XcmContext>,
    amount: Balance,
  ) -> Result<(), (AssetsInHolding, XcmError)> {
    let debt = match <Balances as fungible::Balanced<AccountId>>::deposit(
      recipient,
      amount,
      Precision::Exact,
    ) {
      Ok(debt) => debt,
      Err(_) => return Err((what, XcmError::FailedToTransactAsset(""))),
    };
    if let Err(error) = Self::precommit_ingress(asset, who, context) {
      // Debt must drop inside the caller's transaction, before its storage rollback.
      drop(debt);
      return Err((what, error));
    }
    let Some(incoming) = what.fungible.remove(&asset.id) else {
      drop(debt);
      return Err((
        what,
        XcmError::FailedToTransactAsset("Missing incoming credit"),
      ));
    };
    let mut credit = fungible::Credit::<AccountId, Balances>::zero();
    credit.saturating_subsume(incoming);
    let result = credit.offset(debt).try_drop();
    debug_assert!(
      result.is_ok(),
      "Exact deposit debt equals the incoming credit"
    );
    Ok(())
  }

  fn deposit_foreign(
    mut what: AssetsInHolding,
    asset: &Asset,
    recipient: &AccountId,
    who: &Location,
    context: Option<&XcmContext>,
    asset_id: u32,
    amount: Balance,
  ) -> Result<(), (AssetsInHolding, XcmError)> {
    let debt = match <Assets as fungibles::Balanced<AccountId>>::deposit(
      asset_id,
      recipient,
      amount,
      Precision::Exact,
    ) {
      Ok(debt) => debt,
      Err(_) => return Err((what, XcmError::FailedToTransactAsset(""))),
    };
    if let Err(error) = Self::precommit_ingress(asset, who, context) {
      drop(debt);
      return Err((what, error));
    }
    let Some(incoming) = what.fungible.remove(&asset.id) else {
      drop(debt);
      return Err((
        what,
        XcmError::FailedToTransactAsset("Missing incoming credit"),
      ));
    };
    let mut credit = fungibles::Credit::<AccountId, Assets>::zero(asset_id);
    credit.saturating_subsume(incoming);
    match credit.offset(debt) {
      Ok(result) => {
        let result = result.try_drop();
        debug_assert!(
          result.is_ok(),
          "Exact deposit debt equals the incoming credit"
        );
      }
      Err(_) => debug_assert!(false, "Deposit and credit use the same asset identity"),
    }
    Ok(())
  }
}

#[cfg(any(test, feature = "runtime-benchmarks"))]
#[derive(Clone)]
struct BenchmarkCredit(Balance);

#[cfg(any(test, feature = "runtime-benchmarks"))]
impl UnsafeConstructorDestructor<Balance> for BenchmarkCredit {
  fn unsafe_clone(&self) -> Box<dyn ImbalanceAccounting<Balance>> {
    Box::new(Self(self.0))
  }

  fn forget_imbalance(&mut self) -> Balance {
    core::mem::take(&mut self.0)
  }
}

#[cfg(any(test, feature = "runtime-benchmarks"))]
impl UnsafeManualAccounting<Balance> for BenchmarkCredit {
  fn saturating_subsume(&mut self, mut other: Box<dyn ImbalanceAccounting<Balance>>) {
    self.0 = self.0.saturating_add(other.amount());
    let _ = other.forget_imbalance();
  }
}

#[cfg(any(test, feature = "runtime-benchmarks"))]
impl ImbalanceAccounting<Balance> for BenchmarkCredit {
  fn amount(&self) -> Balance {
    self.0
  }

  fn saturating_take(&mut self, amount: Balance) -> Box<dyn ImbalanceAccounting<Balance>> {
    let taken = self.0.min(amount);
    self.0 = self.0.saturating_sub(taken);
    Box::new(Self(taken))
  }
}

#[cfg(feature = "runtime-benchmarks")]
fn benchmark_foreign_location() -> Location {
  Location::new(1, [Junction::Parachain(4_242)])
}

#[cfg(feature = "runtime-benchmarks")]
pub fn setup_benchmark_foreign_asset() -> polkadot_sdk::sp_runtime::DispatchResult {
  AssetRegistry::register_foreign_asset(
    RuntimeOrigin::root(),
    benchmark_foreign_location(),
    primitives::assets::CurrencyMetadata {
      name: b"Benchmark Foreign".to_vec(),
      symbol: b"BFRN".to_vec(),
      decimals: 12,
    },
    1,
    true,
  )
}

#[cfg(feature = "runtime-benchmarks")]
pub fn benchmark_foreign_asset_deposit(
  recipient: &AccountId,
  source: &AccountId,
  amount: Balance,
) -> polkadot_sdk::sp_runtime::DispatchResult {
  let account_location = |account: &AccountId| {
    let mut id = [0u8; 32];
    id.copy_from_slice(account.as_ref());
    Location::new(0, [Junction::AccountId32 { network: None, id }])
  };
  let mut holding = AssetsInHolding::new();
  holding.fungible.insert(
    AssetId(benchmark_foreign_location()),
    Box::new(BenchmarkCredit(amount)),
  );
  let context = XcmContext {
    origin: Some(account_location(source)),
    message_id: [0xAA; 32],
    topic: None,
  };
  <ActorAwareAssetTransactor as TransactAsset>::deposit_asset(
    holding,
    &account_location(recipient),
    Some(&context),
  )
  .map_err(|_| polkadot_sdk::sp_runtime::DispatchError::Other("XcmBenchmarkDepositFailed"))
}

impl TransactAsset for ActorAwareAssetTransactor {
  fn can_check_in(origin: &Location, what: &Asset, context: &XcmContext) -> XcmResult {
    BaseAssetTransactor::can_check_in(origin, what, context)
  }

  fn check_in(origin: &Location, what: &Asset, context: &XcmContext) {
    BaseAssetTransactor::check_in(origin, what, context)
  }

  fn can_check_out(dest: &Location, what: &Asset, context: &XcmContext) -> XcmResult {
    BaseAssetTransactor::can_check_out(dest, what, context)
  }

  fn check_out(dest: &Location, what: &Asset, context: &XcmContext) {
    BaseAssetTransactor::check_out(dest, what, context)
  }

  fn mint_asset(what: &Asset, context: &XcmContext) -> Result<AssetsInHolding, XcmError> {
    BaseAssetTransactor::mint_asset(what, context)
  }

  fn deposit_asset(
    what: AssetsInHolding,
    who: &Location,
    context: Option<&XcmContext>,
  ) -> Result<(), (AssetsInHolding, XcmError)> {
    if what.len() != 1 {
      return Err((
        what,
        XcmError::FailedToTransactAsset("Expected one held asset"),
      ));
    }
    let Some(asset) = what.assets_iter().next() else {
      return Err((what, XcmError::FailedToTransactAsset("Missing held asset")));
    };
    let Some((kind, amount)) = Self::to_asset_kind_and_amount(&asset) else {
      return BaseAssetTransactor::deposit_asset(what, who, context);
    };
    let Some(recipient) =
      <LocationToAccountId as ConvertLocation<AccountId>>::convert_location(who)
    else {
      return BaseAssetTransactor::deposit_asset(what, who, context);
    };
    if let Err(error) = Self::preflight_ingress(&asset, who, context) {
      return Err((what, error));
    }
    polkadot_sdk::frame_support::storage::with_transaction_unchecked(|| {
      let result = match kind {
        AssetKind::Native => Self::deposit_native(what, &asset, &recipient, who, context, amount),
        AssetKind::Foreign(asset_id) => {
          Self::deposit_foreign(what, &asset, &recipient, who, context, asset_id, amount)
        }
        _ => Err((
          what,
          XcmError::FailedToTransactAsset("Unsupported held asset"),
        )),
      };
      match result {
        Ok(()) => polkadot_sdk::frame_support::storage::TransactionOutcome::Commit(Ok(())),
        Err(error) => {
          polkadot_sdk::frame_support::storage::TransactionOutcome::Rollback(Err(error))
        }
      }
    })
  }

  fn withdraw_asset(
    what: &Asset,
    who: &Location,
    context: Option<&XcmContext>,
  ) -> Result<AssetsInHolding, XcmError> {
    BaseAssetTransactor::withdraw_asset(what, who, context)
  }

  fn withdraw_asset_with_surplus(
    what: &Asset,
    who: &Location,
    context: Option<&XcmContext>,
  ) -> Result<(AssetsInHolding, Weight), XcmError> {
    BaseAssetTransactor::withdraw_asset_with_surplus(what, who, context)
  }

  fn internal_transfer_asset(
    asset: &Asset,
    from: &Location,
    to: &Location,
    context: &XcmContext,
  ) -> Result<Asset, XcmError> {
    BaseAssetTransactor::internal_transfer_asset(asset, from, to, context)
  }

  fn internal_transfer_asset_with_surplus(
    asset: &Asset,
    from: &Location,
    to: &Location,
    context: &XcmContext,
  ) -> Result<(Asset, Weight), XcmError> {
    BaseAssetTransactor::internal_transfer_asset_with_surplus(asset, from, to, context)
  }
}

/// This is the type we use to convert an (incoming) XCM origin into a local `Origin` instance,
/// ready for dispatching a transaction with Xcm's `Transact`. There is an `OriginKind` which can
/// biases the kind of local `Origin` it will become.
pub type XcmOriginToTransactDispatchOrigin = (
  // Sovereign account converter; this attempts to derive an `AccountId` from the origin location
  // using `LocationToAccountId` and then turn that into the usual `Signed` origin. Useful for
  // foreign chains who want to have a local sovereign account on this chain which they control.
  SovereignSignedViaLocation<LocationToAccountId, RuntimeOrigin>,
  // Native converter for Relay-chain (Parent) location; will convert to a `Relay` origin when
  // recognized.
  RelayChainAsNative<RelayChainOrigin, RuntimeOrigin>,
  // Native converter for sibling Parachains; will convert to a `SiblingPara` origin when
  // recognized.
  SiblingParachainAsNative<cumulus_pallet_xcm::Origin, RuntimeOrigin>,
  // Native signed account converter; this just converts an `AccountId32` origin into a normal
  // `RuntimeOrigin::Signed` origin of the same 32-byte value.
  SignedAccountId32AsNative<RelayNetwork, RuntimeOrigin>,
  // Xcm origins can be represented natively under the Xcm pallet's Xcm origin.
  XcmPassthrough<RuntimeOrigin>,
);

pub struct ParentOrParentsExecutivePlurality;
impl Contains<Location> for ParentOrParentsExecutivePlurality {
  fn contains(location: &Location) -> bool {
    matches!(
      location.unpack(),
      (1, [])
        | (
          1,
          [Plurality {
            id: BodyId::Executive,
            ..
          }]
        )
    )
  }
}

/// Trust filter for reserve asset transfers.
/// Allows receiving reserve assets from:
/// - Parent (Relay Chain)
/// - Sibling Parachains
pub struct ReserveAssetsFrom;
impl Contains<(Location, Vec<Asset>)> for ReserveAssetsFrom {
  fn contains((location, _assets): &(Location, Vec<Asset>)) -> bool {
    matches!(
      location.unpack(),
      // Parent (Relay Chain)
      (1, []) |
      // Sibling Parachains
      (1, [Parachain(_)])
    )
  }
}

#[cfg(any(not(test), feature = "runtime-benchmarks"))]
pub type Barrier = MessageBarrier<TakeWeightCredit>;
#[cfg(all(test, not(feature = "runtime-benchmarks")))]
pub type Barrier = MessageBarrier<(TakeWeightCredit, super::close_binding::CloseBinding)>;

pub type MessageBarrier<Credit> = TrailingSetTopicAsId<
  DenyThenTry<
    DenyRecursively<DenyReserveTransferToRelayChain>,
    (
      Credit,
      WithComputedOrigin<
        (
          AllowTopLevelPaidExecutionFrom<Everything>,
          AllowExplicitUnpaidExecutionFrom<ParentOrParentsExecutivePlurality>,
          // ^^^ Parent and its exec plurality get free execution
        ),
        UniversalLocation,
        ConstU32<8>,
      >,
    ),
  >,
>;

/// Converts a local signed origin into an XCM location. Forms the basis for local origins
/// sending/executing XCMs.
pub type LocalOriginToLocation = SignedToAccountId32<RuntimeOrigin, AccountId, RelayNetwork>;

/// The means for routing XCM messages which are not for local execution into the right message
/// queues.
pub type XcmRouter = WithUniqueTopic<(
  // Two routers - use UMP to communicate with the relay chain:
  cumulus_primitives_utility::ParentAsUmp<ParachainSystem, PolkadotXcm, PriceForParentDelivery>,
  // ..and XCMP to communicate with the sibling chains.
  SiblingRouter,
)>;

#[cfg(any(not(test), feature = "runtime-benchmarks"))]
pub type XcmConfig = ConfigWithTrap<ExactClaims>;
#[cfg(all(test, not(feature = "runtime-benchmarks")))]
pub type XcmConfig = ConfigWithTrap<tests::ClaimProbe>;

type NativeTrader =
  UsingComponents<WeightToFee, NativeLocation, AccountId, Balances, RuntimeFeeCollector>;

pub struct ConfigWithTrap<Trap, Trader = NativeTrader>(core::marker::PhantomData<(Trap, Trader)>);
impl<Trap: xcm_executor::traits::TrapAndClaimAssets, Trader: xcm_executor::traits::WeightTrader>
  xcm_executor::Config for ConfigWithTrap<Trap, Trader>
{
  type Aliasers = Nothing;
  type AssetExchanger = ();
  type AssetLocker = ();
  type AssetTrap = Trap;
  type AssetTransactor = ActorAwareAssetTransactor;
  type Barrier = Barrier;
  type CallDispatcher = RuntimeCall;
  type FeeManager = ();
  type HrmpChannelAcceptedHandler = ();
  #[cfg(any(not(test), feature = "runtime-benchmarks"))]
  type HrmpChannelClosingHandler = ();
  #[cfg(all(test, not(feature = "runtime-benchmarks")))]
  type HrmpChannelClosingHandler = super::close_binding::CloseBinding;
  type HrmpNewChannelOpenRequestHandler = ();
  type IsReserve = (NativeAsset, ForeignAssetsFromSibling);
  type IsTeleporter = (); // Teleporting is disabled.
  type MaxAssetsIntoHolding = MaxAssetsIntoHolding;
  type MessageExporter = ();
  type OriginConverter = XcmOriginToTransactDispatchOrigin;
  type PalletInstancesInfo = AllPalletsWithSystem;
  type ResponseHandler = PolkadotXcm;
  type RuntimeCall = RuntimeCall;
  type SafeCallFilter = Nothing;
  type SubscriptionService = PolkadotXcm;
  type Trader = Trader;
  type TransactionalProcessor = FrameTransactionalProcessor;
  type UniversalAliases = Nothing;
  type UniversalLocation = UniversalLocation;
  type Weigher = FixedWeightBounds<UnitWeightCost, RuntimeCall, MaxInstructions>;
  type XcmEventEmitter = PolkadotXcm;
  type XcmRecorder = PolkadotXcm;
  type XcmSender = XcmRouter;
}

pub struct ExactClaims;

impl xcm_executor::traits::DropAssets for ExactClaims {
  fn drop_assets(origin: &Location, assets: AssetsInHolding, context: &XcmContext) -> Weight {
    <PolkadotXcm as xcm_executor::traits::DropAssets>::drop_assets(origin, assets, context)
  }
}

impl xcm_executor::traits::ClaimAssets for ExactClaims {
  fn claim_assets(
    origin: &Location,
    ticket: &Location,
    what: &xcm::latest::Assets,
    context: &XcmContext,
  ) -> Option<AssetsInHolding> {
    // Reject before merging into holding. Drop rejected credits while the executor's
    // ClaimAsset transaction can still roll back the count, supply and events.
    <PolkadotXcm as xcm_executor::traits::ClaimAssets>::claim_assets(origin, ticket, what, context)
      .filter(|held| held.assets_iter().eq(what.inner().iter().cloned()))
  }
}

impl pallet_xcm::Config for Runtime {
  type AdminOrigin = EnsureRoot<AccountId>;
  // ^ Override for AdvertisedXcmVersion default
  type AdvertisedXcmVersion = pallet_xcm::CurrentXcmVersion;
  // Aliasing is disabled: xcm_executor::Config::Aliasers is set to `Nothing`.
  type AuthorizedAliasConsideration = Disabled;
  type Currency = Balances;
  type CurrencyMatcher = ();
  type ExecuteXcmOrigin = EnsureXcmOrigin<RuntimeOrigin, LocalOriginToLocation>;
  type MaxLockers = ConstU32<8>;
  type MaxRemoteLockConsumers = ConstU32<0>;
  type RemoteLockConsumerIdentifier = ();
  type RuntimeCall = RuntimeCall;
  type RuntimeEvent = RuntimeEvent;
  type RuntimeOrigin = RuntimeOrigin;
  type SendXcmOrigin = EnsureXcmOrigin<RuntimeOrigin, LocalOriginToLocation>;
  type SovereignAccountOf = LocationToAccountId;
  type TrustedLockers = ();
  type UniversalLocation = UniversalLocation;
  type Weigher = FixedWeightBounds<UnitWeightCost, RuntimeCall, MaxInstructions>;
  type WeightInfo = crate::weights::pallet_xcm::SubstrateWeight<Runtime>;
  // ^ Disable dispatchable execute on the XCM pallet.
  // Needs to be `Everything` for local testing.
  type XcmExecuteFilter = Nothing;
  type XcmExecutor = RuntimeXcmExecutor;
  type XcmReserveTransferFilter = ReserveAssetsFrom;
  type XcmRouter = XcmRouter;
  type XcmTeleportFilter = Nothing;

  const VERSION_DISCOVERY_QUEUE_SIZE: u32 = 100;
}

impl cumulus_pallet_xcm::Config for Runtime {
  type RuntimeEvent = RuntimeEvent;
  type XcmExecutor = RuntimeXcmExecutor;
}

#[cfg(any(not(test), feature = "runtime-benchmarks"))]
pub(super) type RuntimeXcmExecutor = XcmExecutor<XcmConfig>;
#[cfg(all(test, not(feature = "runtime-benchmarks")))]
pub(super) type RuntimeXcmExecutor = tests::terminal_capacity::ScopedExecutor;

#[cfg(any(not(test), feature = "runtime-benchmarks"))]
type ForeignClassLookup = AssetRegistry;
#[cfg(all(test, not(feature = "runtime-benchmarks")))]
use tests::claim_identity::ForeignClassLookup;

#[cfg(any(test, feature = "runtime-benchmarks"))]
pub(crate) mod parent_split;

#[cfg(all(test, not(feature = "runtime-benchmarks")))]
pub(super) use tests::parent_fee::{deferred::process_deferred, process_split};
#[cfg(all(test, not(feature = "runtime-benchmarks")))]
pub(crate) use tests::parent_fee::{deferred::retained as retained_parent, with_split_cover};

#[cfg(test)]
mod tests {
  #[cfg(not(feature = "runtime-benchmarks"))]
  pub(super) mod claim_identity;
  #[cfg(not(feature = "runtime-benchmarks"))]
  pub(super) mod parent_fee;
  #[cfg(not(feature = "runtime-benchmarks"))]
  pub mod terminal_capacity;

  use super::*;
  use codec::Encode;
  use polkadot_sdk::{
    frame_support::{
      assert_noop,
      traits::{Contains, OriginTrait},
    },
    sp_runtime::DispatchError,
    staging_xcm::VersionedXcm,
    staging_xcm_executor::traits::{ConvertOrigin, Properties, ShouldExecute},
  };
  use primitives::assets::{AssetInspector, TYPE_FOREIGN};

  #[cfg(not(feature = "runtime-benchmarks"))]
  #[test]
  fn xcm_authorized_alias_insertion_is_refused_by_disabled_consideration() {
    use crate::tests::common::{ALICE, seeded_test_ext};
    let mut ext = seeded_test_ext();
    ext.execute_with(|| {
      let aliaser = Box::new(xcm::VersionedLocation::V5(xcm::v5::Location::new(
        1,
        [xcm::v5::Junction::Parachain(1000)],
      )));
      assert_noop!(
        PolkadotXcm::add_authorized_alias(RuntimeOrigin::signed(ALICE), aliaser, Some(100)),
        DispatchError::Other("Disabled")
      );
    });
  }

  #[cfg(not(feature = "runtime-benchmarks"))]
  #[test]
  fn xcm_asset_locker_unit_refuses_lock_preparation_before_storage_writes() {
    use polkadot_sdk::staging_xcm_executor::traits::{AssetLock, LockError};
    let asset = Asset {
      id: AssetId(Location::parent()),
      fun: Fungible(1),
    };
    let result =
      <<super::XcmConfig as xcm_executor::Config>::AssetLocker as AssetLock>::prepare_lock(
        Location::parent(),
        asset,
        Location::here(),
      );
    assert!(matches!(result, Err(LockError::NotApplicable)));
  }

  #[cfg(not(feature = "runtime-benchmarks"))]
  #[test]
  fn polkadot_xcm_first_safe_version_and_suspension_authenticate_prior_absence() {
    use crate::tests::common::seeded_test_ext;
    use polkadot_sdk::{
      frame_support::{assert_ok, storage::storage_prefix},
      sp_core::{Blake2Hasher, H256},
      sp_io::storage,
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let mut ext = seeded_test_ext();
    let safe_key = storage_prefix(b"PolkadotXcm", b"SafeXcmVersion");
    let suspension_key = storage_prefix(b"PolkadotXcm", b"XcmExecutionSuspended");
    ext.execute_with(|| {
      assert_eq!(storage::get(&safe_key), None);
      assert_eq!(storage::get(&suspension_key), None);
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_ok!(PolkadotXcm::force_default_xcm_version(
        RuntimeOrigin::root(),
        Some(4)
      ));
      assert_ok!(PolkadotXcm::force_suspension(RuntimeOrigin::root(), true));
    });
    ext.execute_with(|| {
      assert!(storage::get(&safe_key).is_some());
      assert_eq!(
        storage::get(&suspension_key).map(|b| b.to_vec()),
        Some(vec![1u8])
      );
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    let read =
      |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
    assert_eq!(read(&safe_key).unwrap(), None);
    assert_eq!(read(&suspension_key).unwrap(), None);
  }

  #[cfg(not(feature = "runtime-benchmarks"))]
  #[test]
  fn force_subscribe_version_notify_proves_original_absence_of_notifier_query_and_counter_domains()
  {
    use cumulus_test_relay_sproof_builder::RelayStateSproofBuilder;
    use polkadot_sdk::{
      cumulus_pallet_parachain_system::HostConfiguration,
      frame_support::assert_ok,
      sp_core::{Blake2Hasher, H256},
      sp_io::hashing::{blake2_128, twox_64, twox_128},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let mut ext = crate::tests::common::seeded_test_ext();
    ext.execute_with(|| {
      HostConfiguration::<Runtime>::put(RelayStateSproofBuilder::default().host_config);
      assert_ok!(PolkadotXcm::force_xcm_version(
        RuntimeOrigin::root(),
        Box::new(Location::parent()),
        4,
      ));
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let prefix = |storage: &[u8]| {
      let mut key = twox_128(b"PolkadotXcm").to_vec();
      key.extend_from_slice(&twox_128(storage));
      key
    };
    let version = 5u32.encode();
    let versioned_dest = xcm::VersionedLocation::V5(xcm::v5::Location::parent());
    let encoded_dest = versioned_dest.encode();
    let mut notifier_key = prefix(b"VersionNotifiers");
    notifier_key.extend_from_slice(&twox_64(&version));
    notifier_key.extend_from_slice(&version);
    notifier_key.extend_from_slice(&blake2_128(&encoded_dest));
    notifier_key.extend_from_slice(&encoded_dest);
    let query_id = 0u64;
    let encoded_id = query_id.encode();
    let mut query_key = prefix(b"Queries");
    query_key.extend_from_slice(&blake2_128(&encoded_id));
    query_key.extend_from_slice(&encoded_id);
    let counter_key = prefix(b"QueryCounter");
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_ok!(PolkadotXcm::force_subscribe_version_notify(
        RuntimeOrigin::root(),
        Box::new(versioned_dest.clone()),
      ));
    });
    ext.execute_with(|| {
      assert_eq!(
        polkadot_sdk::cumulus_pallet_parachain_system::PendingUpwardMessages::<Runtime>::get()
          .len(),
        1
      );
      assert!(crate::System::events().iter().any(|record| matches!(
        &record.event,
        crate::RuntimeEvent::PolkadotXcm(
          polkadot_sdk::pallet_xcm::Event::VersionNotifyRequested { .. }
        )
      )));
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    let read =
      |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
    assert_eq!(read(&notifier_key).unwrap(), None);
    assert_eq!(read(&query_key).unwrap(), None);
    assert_eq!(read(&counter_key).unwrap(), None);
  }

  #[cfg(not(feature = "runtime-benchmarks"))]
  #[test]
  fn force_unsubscribe_version_notify_proves_original_notifier_and_blind_query_removal() {
    use cumulus_test_relay_sproof_builder::RelayStateSproofBuilder;
    use polkadot_sdk::{
      cumulus_pallet_parachain_system::HostConfiguration,
      frame_support::assert_ok,
      sp_core::{Blake2Hasher, H256},
      sp_io::hashing::{blake2_128, twox_64, twox_128},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let mut ext = crate::tests::common::seeded_test_ext();
    ext.execute_with(|| {
      HostConfiguration::<Runtime>::put(RelayStateSproofBuilder::default().host_config);
      assert_ok!(PolkadotXcm::force_xcm_version(
        RuntimeOrigin::root(),
        Box::new(Location::parent()),
        4,
      ));
    });
    let versioned_dest = xcm::VersionedLocation::V5(xcm::v5::Location::parent());
    ext.execute_with(|| {
      assert_ok!(PolkadotXcm::force_subscribe_version_notify(
        RuntimeOrigin::root(),
        Box::new(versioned_dest.clone()),
      ));
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let prefix = |storage: &[u8]| {
      let mut key = twox_128(b"PolkadotXcm").to_vec();
      key.extend_from_slice(&twox_128(storage));
      key
    };
    let version = 5u32.encode();
    let encoded_dest = versioned_dest.encode();
    let mut notifier_key = prefix(b"VersionNotifiers");
    notifier_key.extend_from_slice(&twox_64(&version));
    notifier_key.extend_from_slice(&version);
    notifier_key.extend_from_slice(&blake2_128(&encoded_dest));
    notifier_key.extend_from_slice(&encoded_dest);
    let encoded_id = 0u64.encode();
    let mut query_key = prefix(b"Queries");
    query_key.extend_from_slice(&blake2_128(&encoded_id));
    query_key.extend_from_slice(&encoded_id);
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_ok!(PolkadotXcm::force_unsubscribe_version_notify(
        RuntimeOrigin::root(),
        Box::new(versioned_dest.clone()),
      ));
    });
    ext.execute_with(|| {
      assert_eq!(
        polkadot_sdk::cumulus_pallet_parachain_system::PendingUpwardMessages::<Runtime>::get()
          .len(),
        2
      );
      assert!(crate::System::events().iter().any(|record| matches!(
        &record.event,
        crate::RuntimeEvent::PolkadotXcm(
          polkadot_sdk::pallet_xcm::Event::VersionNotifyUnrequested { .. }
        )
      )));
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    let read =
      |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
    assert_eq!(
      read(&notifier_key).unwrap(),
      Some(0u64.encode()),
      "VersionNotifiers take reads the prior query id"
    );
    assert!(
      read(&query_key).is_err(),
      "Queries remove is blind and does not read the prior query record"
    );
  }

  #[cfg(not(feature = "runtime-benchmarks"))]
  #[test]
  fn version_notify_targets_start_authenticates_prior_absence_and_stop_blindly_removes() {
    use cumulus_test_relay_sproof_builder::RelayStateSproofBuilder;
    use polkadot_sdk::{
      cumulus_pallet_parachain_system::HostConfiguration,
      frame_support::assert_ok,
      sp_core::{Blake2Hasher, H256},
      sp_io::hashing::{blake2_128, twox_64, twox_128},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
      staging_xcm_executor::traits::VersionChangeNotifier,
    };
    let mut ext = crate::tests::common::seeded_test_ext();
    ext.execute_with(|| {
      HostConfiguration::<Runtime>::put(RelayStateSproofBuilder::default().host_config);
      assert_ok!(PolkadotXcm::force_xcm_version(
        RuntimeOrigin::root(),
        Box::new(Location::parent()),
        4,
      ));
    });
    ext.commit_all().unwrap();
    let prefix = |storage: &[u8]| {
      let mut key = twox_128(b"PolkadotXcm").to_vec();
      key.extend_from_slice(&twox_128(storage));
      key
    };
    let version = 5u32.encode();
    let encoded_dest = xcm::VersionedLocation::V5(xcm::v5::Location::parent()).encode();
    let mut target_key = prefix(b"VersionNotifyTargets");
    target_key.extend_from_slice(&twox_64(&version));
    target_key.extend_from_slice(&version);
    target_key.extend_from_slice(&blake2_128(&encoded_dest));
    target_key.extend_from_slice(&encoded_dest);
    let context = xcm::latest::XcmContext {
      origin: None,
      message_id: [0u8; 32],
      topic: None,
    };
    let root: H256 = *ext.as_backend().root();
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      let result = <PolkadotXcm as VersionChangeNotifier>::start(
        &Location::parent(),
        7,
        Weight::from_parts(1_000, 0),
        &context,
      );
      assert!(result.is_ok(), "{result:?}");
    });
    ext.execute_with(|| {
      assert_eq!(
        polkadot_sdk::cumulus_pallet_parachain_system::PendingUpwardMessages::<Runtime>::get()
          .len(),
        1
      );
      assert!(crate::System::events().iter().any(|record| matches!(
        &record.event,
        crate::RuntimeEvent::PolkadotXcm(
          polkadot_sdk::pallet_xcm::Event::VersionNotifyStarted { .. }
        )
      )));
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    assert_eq!(
      read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &target_key, None, None).unwrap(),
      None
    );
    ext.commit_all().unwrap();
    let after_start_root: H256 = *ext.as_backend().root();
    let stop_recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(stop_recorder.clone(), || {
      let result = <PolkadotXcm as VersionChangeNotifier>::stop(&Location::parent(), &context);
      assert!(result.is_ok(), "{result:?}");
    });
    let stop_proof = stop_recorder.to_storage_proof();
    let stop_db = stop_proof.to_memory_db::<Blake2Hasher>();
    assert!(
      read_trie_value::<LayoutV1<Blake2Hasher>, _>(
        &stop_db,
        &after_start_root,
        &target_key,
        None,
        None,
      )
      .is_err(),
      "stop blind-removes VersionNotifyTargets without reading the prior value"
    );
  }

  #[cfg(not(feature = "runtime-benchmarks"))]
  #[test]
  fn force_xcm_version_authenticates_prior_absence_and_blindly_overwrites_supported_version() {
    use polkadot_sdk::{
      frame_support::assert_ok,
      sp_core::{Blake2Hasher, H256},
      sp_io::hashing::{blake2_128, twox_64, twox_128},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let mut ext = crate::tests::common::seeded_test_ext();
    ext.commit_all().unwrap();
    let first_root: H256 = *ext.as_backend().root();
    let prefix = |storage: &[u8]| {
      let mut key = twox_128(b"PolkadotXcm").to_vec();
      key.extend_from_slice(&twox_128(storage));
      key
    };
    let version = 5u32.encode();
    let encoded_dest = xcm::VersionedLocation::V5(xcm::v5::Location::parent()).encode();
    let mut key = prefix(b"SupportedVersion");
    key.extend_from_slice(&twox_64(&version));
    key.extend_from_slice(&version);
    key.extend_from_slice(&blake2_128(&encoded_dest));
    key.extend_from_slice(&encoded_dest);
    let first_recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(first_recorder.clone(), || {
      assert_ok!(PolkadotXcm::force_xcm_version(
        RuntimeOrigin::root(),
        Box::new(Location::parent()),
        4,
      ));
    });
    let first_proof = first_recorder.to_storage_proof();
    let first_db = first_proof.to_memory_db::<Blake2Hasher>();
    let first_read =
      read_trie_value::<LayoutV1<Blake2Hasher>, _>(&first_db, &first_root, &key, None, None);
    assert_eq!(first_read.unwrap(), None);
    ext.commit_all().unwrap();
    let second_root: H256 = *ext.as_backend().root();
    let second_recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(second_recorder.clone(), || {
      assert_ok!(PolkadotXcm::force_xcm_version(
        RuntimeOrigin::root(),
        Box::new(Location::parent()),
        3,
      ));
    });
    let second_proof = second_recorder.to_storage_proof();
    let second_db = second_proof.to_memory_db::<Blake2Hasher>();
    assert!(
      read_trie_value::<LayoutV1<Blake2Hasher>, _>(&second_db, &second_root, &key, None, None,)
        .is_err(),
      "SupportedVersion overwrite does not read the prior value"
    );
  }

  #[cfg(not(feature = "runtime-benchmarks"))]
  #[test]
  fn version_notifier_response_proves_original_query_status_and_blind_supported_overwrite() {
    use cumulus_test_relay_sproof_builder::RelayStateSproofBuilder;
    use polkadot_sdk::{
      cumulus_pallet_parachain_system::HostConfiguration,
      frame_support::{assert_ok, storage::unhashed},
      sp_core::{Blake2Hasher, H256},
      sp_io::hashing::{blake2_128, twox_64, twox_128},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
      staging_xcm_executor::traits::OnResponse,
    };
    let mut ext = crate::tests::common::seeded_test_ext();
    let versioned_dest = xcm::VersionedLocation::V5(xcm::v5::Location::parent());
    ext.execute_with(|| {
      HostConfiguration::<Runtime>::put(RelayStateSproofBuilder::default().host_config);
      assert_ok!(PolkadotXcm::force_xcm_version(
        RuntimeOrigin::root(),
        Box::new(Location::parent()),
        4,
      ));
      assert_ok!(PolkadotXcm::force_subscribe_version_notify(
        RuntimeOrigin::root(),
        Box::new(versioned_dest.clone()),
      ));
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let prefix = |storage: &[u8]| {
      let mut key = twox_128(b"PolkadotXcm").to_vec();
      key.extend_from_slice(&twox_128(storage));
      key
    };
    let version = 5u32.encode();
    let encoded_id = 0u64.encode();
    let mut query_key = prefix(b"Queries");
    query_key.extend_from_slice(&blake2_128(&encoded_id));
    query_key.extend_from_slice(&encoded_id);
    let encoded_dest = versioned_dest.encode();
    let mut supported_key = prefix(b"SupportedVersion");
    supported_key.extend_from_slice(&twox_64(&version));
    supported_key.extend_from_slice(&version);
    supported_key.extend_from_slice(&blake2_128(&encoded_dest));
    supported_key.extend_from_slice(&encoded_dest);
    let old_query = ext.execute_with(|| {
      assert!(unhashed::get_raw(&supported_key).is_some());
      unhashed::get_raw(&query_key).expect("query status stored")
    });
    let context = xcm::latest::XcmContext {
      origin: None,
      message_id: [0u8; 32],
      topic: None,
    };
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      let weight = <PolkadotXcm as OnResponse>::on_response(
        &Location::parent(),
        0,
        None,
        xcm::latest::Response::Version(5),
        Weight::zero(),
        &context,
      );
      assert_eq!(weight, Weight::zero());
    });
    ext.execute_with(|| {
      assert_ne!(
        unhashed::get_raw(&query_key).expect("updated query status"),
        old_query
      );
      assert!(crate::System::events().iter().any(|record| matches!(
        &record.event,
        crate::RuntimeEvent::PolkadotXcm(
          polkadot_sdk::pallet_xcm::Event::SupportedVersionChanged { version: 5, .. }
        )
      )));
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    let read =
      |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
    assert_eq!(read(&query_key).unwrap(), Some(old_query));
    assert!(
      read(&supported_key).is_err(),
      "Version response SupportedVersion insert is blind to the prior value"
    );
  }

  #[cfg(not(feature = "runtime-benchmarks"))]
  #[test]
  fn safe_fallback_version_request_proves_original_discovery_queue_and_absent_supported_version() {
    use cumulus_test_relay_sproof_builder::RelayStateSproofBuilder;
    use polkadot_sdk::{
      cumulus_pallet_parachain_system::HostConfiguration,
      frame_support::assert_ok,
      sp_core::{Blake2Hasher, H256},
      sp_io::hashing::{blake2_128, twox_64, twox_128},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let mut ext = crate::tests::common::seeded_test_ext();
    let versioned_dest = xcm::VersionedLocation::V5(xcm::v5::Location::parent());
    ext.execute_with(|| {
      HostConfiguration::<Runtime>::put(RelayStateSproofBuilder::default().host_config);
      assert_ok!(PolkadotXcm::force_default_xcm_version(
        RuntimeOrigin::root(),
        Some(4),
      ));
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let prefix = |storage: &[u8]| {
      let mut key = twox_128(b"PolkadotXcm").to_vec();
      key.extend_from_slice(&twox_128(storage));
      key
    };
    let version = 5u32.encode();
    let encoded_dest = versioned_dest.encode();
    let mut supported_key = prefix(b"SupportedVersion");
    supported_key.extend_from_slice(&twox_64(&version));
    supported_key.extend_from_slice(&version);
    supported_key.extend_from_slice(&blake2_128(&encoded_dest));
    supported_key.extend_from_slice(&encoded_dest);
    let discovery_key = prefix(b"VersionDiscoveryQueue");
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_ok!(PolkadotXcm::force_subscribe_version_notify(
        RuntimeOrigin::root(),
        Box::new(versioned_dest.clone()),
      ));
    });
    ext.execute_with(|| {
      assert_eq!(
        polkadot_sdk::cumulus_pallet_parachain_system::PendingUpwardMessages::<Runtime>::get()
          .len(),
        1
      );
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    let read =
      |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
    assert_eq!(read(&discovery_key).unwrap(), None);
    assert_eq!(read(&supported_key).unwrap(), None);
  }

  #[cfg(not(feature = "runtime-benchmarks"))]
  #[test]
  fn polkadot_xcm_on_initialize_drains_discovery_queue_proves_original_queue_domain() {
    use cumulus_test_relay_sproof_builder::RelayStateSproofBuilder;
    use polkadot_sdk::{
      cumulus_pallet_parachain_system::HostConfiguration,
      frame_support::{assert_ok, storage::unhashed, traits::Hooks},
      sp_core::{Blake2Hasher, H256},
      sp_io::hashing::twox_128,
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let mut ext = crate::tests::common::seeded_test_ext();
    let versioned_dest = xcm::VersionedLocation::V5(xcm::v5::Location::parent());
    ext.execute_with(|| {
      HostConfiguration::<Runtime>::put(RelayStateSproofBuilder::default().host_config);
      assert_ok!(PolkadotXcm::force_default_xcm_version(
        RuntimeOrigin::root(),
        Some(4),
      ));
      assert_ok!(PolkadotXcm::force_subscribe_version_notify(
        RuntimeOrigin::root(),
        Box::new(versioned_dest),
      ));
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let discovery_key = {
      let mut key = twox_128(b"PolkadotXcm").to_vec();
      key.extend_from_slice(&twox_128(b"VersionDiscoveryQueue"));
      key
    };
    let old_queue =
      ext.execute_with(|| unhashed::get_raw(&discovery_key).expect("queue entry stored"));
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      let _ = <PolkadotXcm as Hooks<u32>>::on_initialize(2);
    });
    ext.execute_with(|| {
      assert_eq!(unhashed::get_raw(&discovery_key), Some(vec![0]));
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    assert_eq!(
      read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &discovery_key, None, None).unwrap(),
      Some(old_queue)
    );
  }

  #[cfg(not(feature = "runtime-benchmarks"))]
  #[test]
  fn polkadot_xcm_on_initialize_successful_discovery_drain_proves_original_queue_domain() {
    use codec::{Compact, Encode};
    use cumulus_test_relay_sproof_builder::RelayStateSproofBuilder;
    use polkadot_sdk::{
      cumulus_pallet_parachain_system::HostConfiguration,
      frame_support::{assert_ok, storage::unhashed, traits::Hooks},
      sp_core::{Blake2Hasher, H256},
      sp_io::hashing::{blake2_128, twox_64, twox_128},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let versioned_dest = xcm::VersionedLocation::V5(xcm::v5::Location::parent());
    let mut queue_raw = Compact(1u32).encode();
    queue_raw.extend_from_slice(&(versioned_dest.clone(), 1u32).encode());
    let mut ext = crate::tests::common::seeded_test_ext();
    ext.execute_with(|| {
      HostConfiguration::<Runtime>::put(RelayStateSproofBuilder::default().host_config);
      assert_ok!(PolkadotXcm::force_xcm_version(
        RuntimeOrigin::root(),
        Box::new(Location::parent()),
        4,
      ));
    });
    ext.commit_all().unwrap();
    let prefix = |storage: &[u8]| {
      let mut key = twox_128(b"PolkadotXcm").to_vec();
      key.extend_from_slice(&twox_128(storage));
      key
    };
    let discovery_key = prefix(b"VersionDiscoveryQueue");
    let version = 5u32.encode();
    let encoded_dest = versioned_dest.encode();
    let mut notifier_key = prefix(b"VersionNotifiers");
    notifier_key.extend_from_slice(&twox_64(&version));
    notifier_key.extend_from_slice(&version);
    notifier_key.extend_from_slice(&blake2_128(&encoded_dest));
    notifier_key.extend_from_slice(&encoded_dest);
    let encoded_id = 0u64.encode();
    let mut query_key = prefix(b"Queries");
    query_key.extend_from_slice(&blake2_128(&encoded_id));
    query_key.extend_from_slice(&encoded_id);
    let counter_key = prefix(b"QueryCounter");
    ext.execute_with(|| unhashed::put_raw(&discovery_key, &queue_raw));
    ext.commit_all().unwrap();
    let queue_root: H256 = *ext.as_backend().root();
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      let _ = <PolkadotXcm as Hooks<u32>>::on_initialize(2);
    });
    ext.execute_with(|| {
      assert_eq!(unhashed::get_raw(&discovery_key), Some(vec![0]));
      assert_eq!(
        polkadot_sdk::cumulus_pallet_parachain_system::PendingUpwardMessages::<Runtime>::get()
          .len(),
        1
      );
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    let read =
      |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &queue_root, key, None, None);
    assert_eq!(read(&discovery_key).unwrap(), Some(queue_raw));
    assert_eq!(read(&notifier_key).unwrap(), None);
    assert_eq!(read(&query_key).unwrap(), None);
    assert_eq!(read(&counter_key).unwrap(), None);
  }

  #[cfg(not(feature = "runtime-benchmarks"))]
  #[test]
  fn parent_native_trap_claim_preserves_custody_and_issuance() {
    check_parent_native_claim(false);
  }

  #[cfg(not(feature = "runtime-benchmarks"))]
  #[test]
  fn parent_native_trap_claim_with_exact_issue_headroom() {
    check_parent_native_claim(true);
  }

  #[cfg(not(feature = "runtime-benchmarks"))]
  fn process_parent(mut message: Xcm<RuntimeCall>, nonce: u8, complete: bool) -> Weight {
    use polkadot_sdk::{
      cumulus_primitives_core::AggregateMessageOrigin,
      frame_support::{traits::ProcessMessage, weights::WeightMeter},
      staging_xcm_executor::traits::WeightBounds,
    };

    let cap = crate::configs::MessageQueueServiceWeight::get();
    let required = <XcmConfig as xcm_executor::Config>::Weigher::weight(&mut message, cap)
      .expect("real FixedWeightBounds must fit the unchanged MQ service cap");
    assert!(required.all_lte(cap));
    message.0[0] = UnpaidExecution {
      weight_limit: Limited(required),
      check_origin: Some(Location::parent()),
    };
    assert_eq!(
      <XcmConfig as xcm_executor::Config>::Weigher::weight(&mut message, cap),
      Ok(required)
    );
    let encoded = VersionedXcm::<RuntimeCall>::from(message).encode();
    let mut meter = WeightMeter::with_limit(cap);
    let mut id = [nonce; 32];
    assert_eq!(
      <<Runtime as pallet_message_queue::Config>::MessageProcessor as ProcessMessage>::process_message(
        &encoded,
        AggregateMessageOrigin::Parent,
        &mut meter,
        &mut id,
      ),
      Ok(complete)
    );
    meter.consumed()
  }

  #[cfg(not(feature = "runtime-benchmarks"))]
  fn check_parent_native_claim(prepare_exact_headroom: bool) {
    use polkadot_sdk::frame_support::assert_ok;

    crate::tests::common::new_test_ext().execute_with(|| {
      let parent = Location::parent();
      let sovereign = LocationToAccountId::convert_location(&parent)
        .expect("ParentIsPreset supplies the Parent sovereign");
      let beneficiary = AccountId::new([79; 32]);
      let beneficiary_location = Location::new(
        0,
        [AccountId32 {
          network: None,
          id: beneficiary.clone().into(),
        }],
      );
      let q = crate::EXISTENTIAL_DEPOSIT;
      assert_eq!(Balances::free_balance(&sovereign), 0);
      assert_eq!(Balances::free_balance(&beneficiary), 0);
      assert_ok!(Balances::transfer_keep_alive(
        RuntimeOrigin::signed(crate::tests::common::ALICE),
        sovereign.clone().into(),
        2 * q,
      ));
      assert_eq!(Balances::free_balance(&sovereign), 2 * q);
      if prepare_exact_headroom {
        // Fund a separate account through the ledger; do not overwrite issuance or trap state.
        let extra = Balance::MAX - q - Balances::total_issuance();
        assert_eq!(
          <Balances as fungible::Mutate<AccountId>>::mint_into(&crate::tests::common::BOB, extra),
          Ok(extra)
        );
        assert_eq!(Balance::MAX - Balances::total_issuance(), q);
      }
      let issuance = Balances::total_issuance();
      let assets: xcm::latest::Assets = (Here, q).into();
      let versioned_assets = xcm::VersionedAssets::from(assets.clone());
      let trap_hash = polkadot_sdk::sp_core::H256::from(polkadot_sdk::sp_io::hashing::blake2_256(
        &(parent.clone(), versioned_assets.clone()).encode(),
      ));
      let unpaid = || UnpaidExecution {
        weight_limit: Limited(crate::configs::MessageQueueServiceWeight::get()),
        check_origin: Some(parent.clone()),
      };
      assert_eq!(PolkadotXcm::asset_trap(&trap_hash), 0);
      process_parent(
        Xcm(vec![unpaid(), WithdrawAsset(assets.clone()), Trap(0)]),
        1,
        false,
      );
      assert_eq!(PolkadotXcm::asset_trap(&trap_hash), 1);
      assert!(crate::System::events().iter().any(|record| matches!(
        &record.event,
        RuntimeEvent::PolkadotXcm(pallet_xcm::Event::AssetsTrapped {
          hash, origin, assets,
        }) if *hash == trap_hash && origin == &parent && assets == &versioned_assets
      )));
      assert_eq!(Balances::free_balance(&sovereign), q);
      assert_eq!(Balances::free_balance(&beneficiary), 0);
      assert_eq!(Balances::total_issuance(), issuance);

      let claim = |ticket: Location| {
        Xcm(vec![
          unpaid(),
          ClaimAsset {
            assets: assets.clone(),
            ticket,
          },
          DepositAsset {
            assets: AllCounted(1).into(),
            beneficiary: beneficiary_location.clone(),
          },
        ])
      };
      process_parent(claim(Location::new(0, [GeneralIndex(u128::MAX)])), 2, false);
      assert_eq!(PolkadotXcm::asset_trap(&trap_hash), 1);
      assert_eq!(Balances::free_balance(&sovereign), q);
      assert_eq!(Balances::free_balance(&beneficiary), 0);
      assert_eq!(Balances::total_issuance(), issuance);
      assert!(!crate::System::events().iter().any(|record| matches!(
        &record.event,
        RuntimeEvent::PolkadotXcm(pallet_xcm::Event::AssetsClaimed { .. })
      )));

      // Claim succeeds, but a sub-ED deposit into an absent account fails. The
      // instruction rollback must restore both halves before post-process traps.
      let mut partial = claim(Location::here());
      partial.0[2] = DepositAsset {
        assets: Definite((Here, q / 2).into()),
        beneficiary: beneficiary_location.clone(),
      };
      crate::System::reset_events();
      process_parent(partial, 3, false);
      assert_eq!(PolkadotXcm::asset_trap(&trap_hash), 1);
      assert!(!crate::System::account_exists(&beneficiary));
      assert_eq!(Balances::free_balance(&sovereign), q);
      assert_eq!(Balances::total_issuance(), issuance);
      let events: Vec<_> = crate::System::events()
        .into_iter()
        .map(|r| r.event)
        .collect();
      assert_eq!(
        events,
        vec![
          RuntimeEvent::Balances(polkadot_sdk::pallet_balances::Event::Issued { amount: q }),
          RuntimeEvent::Balances(polkadot_sdk::pallet_balances::Event::BurnedDebt { amount: q }),
          RuntimeEvent::PolkadotXcm(pallet_xcm::Event::AssetsClaimed {
            hash: trap_hash,
            origin: parent.clone(),
            assets: versioned_assets.clone(),
          }),
          RuntimeEvent::PolkadotXcm(pallet_xcm::Event::ProcessXcmError {
            origin: parent.clone(),
            error: XcmError::FailedToTransactAsset(""),
            message_id: [3; 32],
          }),
          RuntimeEvent::PolkadotXcm(pallet_xcm::Event::AssetsTrapped {
            hash: trap_hash,
            origin: parent.clone(),
            assets: versioned_assets.clone(),
          }),
        ]
      );
      crate::System::reset_events();
      process_parent(claim(Location::here()), 4, true);
      let supply_events: Vec<_> = crate::System::events()
        .into_iter()
        .filter_map(|record| match record.event {
          RuntimeEvent::Balances(
            event @ (polkadot_sdk::pallet_balances::Event::Issued { .. }
            | polkadot_sdk::pallet_balances::Event::BurnedDebt { .. }),
          ) => Some(event),
          _ => None,
        })
        .collect();
      assert_eq!(
        supply_events,
        vec![
          polkadot_sdk::pallet_balances::Event::Issued { amount: q },
          polkadot_sdk::pallet_balances::Event::BurnedDebt { amount: q },
        ]
      );
      assert_eq!(PolkadotXcm::asset_trap(&trap_hash), 0);
      assert!(crate::System::events().iter().any(|record| matches!(
        &record.event,
        RuntimeEvent::PolkadotXcm(pallet_xcm::Event::AssetsClaimed {
          hash, origin, assets,
        }) if *hash == trap_hash && origin == &parent && assets == &versioned_assets
      )));
      assert_eq!(Balances::free_balance(&sovereign), q);
      assert_eq!(Balances::total_issuance(), issuance);
      // A successful claim must restore custody, not merely consume the trap.
      assert_eq!(Balances::free_balance(&beneficiary), q);

      let claims_before = crate::System::events()
        .iter()
        .filter(|record| {
          matches!(
            &record.event,
            RuntimeEvent::PolkadotXcm(pallet_xcm::Event::AssetsClaimed { .. })
          )
        })
        .count();
      process_parent(claim(Location::here()), 5, false);
      assert_eq!(PolkadotXcm::asset_trap(&trap_hash), 0);
      assert_eq!(Balances::free_balance(&sovereign), q);
      assert_eq!(Balances::free_balance(&beneficiary), q);
      assert_eq!(Balances::total_issuance(), issuance);
      assert_eq!(
        crate::System::events()
          .iter()
          .filter(|record| matches!(
            &record.event,
            RuntimeEvent::PolkadotXcm(pallet_xcm::Event::AssetsClaimed { .. })
          ))
          .count(),
        claims_before
      );

      let unknown = Asset {
        id: AssetId(Location::new(1, [Parachain(9_999)])),
        fun: Fungibility::Fungible(q),
      };
      let context = XcmContext {
        origin: Some(parent),
        message_id: [5; 32],
        topic: None,
      };
      let base_error = BaseAssetTransactor::mint_asset(&unknown, &context)
        .err()
        .expect("Base rejects an unregistered asset");
      assert_eq!(
        ActorAwareAssetTransactor::mint_asset(&unknown, &context).err(),
        Some(base_error)
      );
      assert_eq!(Balances::total_issuance(), issuance);
    });
  }

  #[cfg(not(feature = "runtime-benchmarks"))]
  #[test]
  fn parent_deposit_limit_changes_delivery_but_not_instruction_weight() {
    use crate::tests::common::{ALICE, BOB, seeded_test_ext};
    use polkadot_sdk::{frame_support::assert_ok, staging_xcm_executor::traits::WeightBounds};

    for limit in [1, 2] {
      seeded_test_ext().execute_with(|| {
        let id = register_relay_asset();
        let parent = Location::parent();
        let sovereign = LocationToAccountId::convert_location(&parent).unwrap();
        let q = crate::EXISTENTIAL_DEPOSIT;
        assert_ok!(Balances::transfer_keep_alive(
          RuntimeOrigin::signed(ALICE),
          sovereign.into(),
          2 * q
        ));
        let before = Balances::free_balance(&BOB);
        let foreign: Asset = (parent.clone(), 100u128).into();
        let remaining = xcm::VersionedAssets::from(xcm::latest::Assets::from(foreign.clone()));
        let trap = polkadot_sdk::sp_core::H256::from(polkadot_sdk::sp_io::hashing::blake2_256(
          &(parent.clone(), remaining).encode(),
        ));
        let mut deposit = DepositAsset {
          assets: AllCounted(limit).into(),
          beneficiary: Location::new(
            0,
            [AccountId32 {
              network: None,
              id: BOB.into(),
            }],
          ),
        };
        let unit = UnitWeightCost::get();
        assert_eq!(
          <XcmConfig as xcm_executor::Config>::Weigher::instr_weight(&mut deposit),
          Ok(unit)
        );
        let message = Xcm(vec![
          UnpaidExecution {
            weight_limit: Limited(unit.saturating_mul(4)),
            check_origin: Some(parent),
          },
          WithdrawAsset((Here, q).into()),
          ReserveAssetDeposited(foreign.into()),
          deposit,
        ]);
        assert_eq!(process_parent(message, 1, true), unit.saturating_mul(4));
        assert_eq!(Balances::free_balance(&BOB), before + q);
        assert_eq!(Assets::balance(id, &BOB), if limit == 1 { 0 } else { 100 });
        assert_eq!(PolkadotXcm::asset_trap(&trap), u32::from(limit == 1));
      });
    }
  }

  #[test]
  fn xcm_fixed_instruction_weight_binds_single_asset_actor_deposit_benchmark() {
    assert_eq!(MaxAssetsIntoHolding::get(), 1);
    assert_eq!(
      <<XcmConfig as xcm_executor::Config>::MaxAssetsIntoHolding as frame_support::traits::Get<
        u32,
      >>::get(),
      1
    );
    assert_eq!(
      UnitWeightCost::get(),
      <crate::weights::pallet_deos_actors::SubstrateWeight<Runtime> as pallet_deos_actors::WeightInfo>::xcm_asset_deposit()
    );
    assert!(UnitWeightCost::get().proof_size() > 0);
  }

  #[cfg(feature = "runtime-benchmarks")]
  #[test]
  fn xcm_byte_benchmark_without_batching_does_not_attain_its_input_domain() {
    use pallet_xcm::benchmarking::{Config, helpers};

    let smallest = helpers::worst_case_weighable_message::<Runtime>(0);
    // The SDK's private benchmark endpoint is 8 KiB, not a DEOS production bound.
    for target_bytes in [1, 1_024, 8 * 1_024] {
      let bytes = helpers::worst_case_weighable_message::<Runtime>(target_bytes);
      assert_eq!(bytes, smallest);
      assert!(
        VersionedXcm::<RuntimeCall>::decode_all_with_mem_and_depth_limit(&mut &bytes[..]).is_ok(),
        "the fallback is decodable but does not scale with the target"
      );
    }
    assert!(smallest.len() < 8 * 1_024);
    assert!(<Runtime as Config>::batch_call(vec![]).is_none());
  }

  #[test]
  fn xcm_payment_query_uses_instruction_weight_not_precompile_byte_tariff() {
    crate::tests::common::seeded_test_ext().execute_with(|| {
      let query = VersionedXcm::from(Xcm::<()>(vec![ClearOrigin, ClearError]));
      assert_eq!(
        crate::PolkadotXcm::query_xcm_weight(query),
        Ok(UnitWeightCost::get().saturating_mul(2))
      );
    });
  }

  #[test]
  fn xcm_asset_identity_and_teleport_policy_fail_closed() {
    assert_eq!(NativeLocation::get(), Location::here());
    assert_eq!(RelayLocation::get(), Location::parent());
    assert_eq!(crate::configs::FeeAssetId::get(), AssetId(Location::here()));
    assert!(
      !<<Runtime as pallet_xcm::Config>::XcmTeleportFilter as Contains<(
        Location,
        Vec<Asset>,
      )>>::contains(&(Location::parent(), vec![]))
    );
    assert!(
      !<<Runtime as pallet_xcm::Config>::XcmExecuteFilter as Contains<(
        Location,
        Xcm<RuntimeCall>,
      )>>::contains(&(Location::here(), Xcm(vec![])))
    );
  }

  #[test]
  fn native_relay_and_sibling_locations_have_non_aliasing_ledger_identities() {
    crate::tests::common::seeded_test_ext().execute_with(|| {
      let metadata = primitives::assets::CurrencyMetadata {
        name: b"Reserve".to_vec(),
        symbol: b"RSV".to_vec(),
        decimals: 12,
      };
      assert_noop!(
        crate::AssetRegistry::register_foreign_asset(
          RuntimeOrigin::root(),
          Location::here(),
          metadata.clone(),
          1,
          true,
        ),
        pallet_asset_registry::Error::<Runtime>::ReservedLocation
      );
      let locations = [
        Location::parent(),
        Location::new(1, [Parachain(1_000)]),
        Location::new(1, [Parachain(2_000)]),
      ];
      let mut ids = Vec::new();
      for location in locations {
        crate::AssetRegistry::register_foreign_asset(
          RuntimeOrigin::root(),
          location.clone(),
          metadata.clone(),
          1,
          true,
        )
        .expect("distinct reserve location registration succeeds"); // deos-bypass: panic-owner — test-only fixture assertion
        let id = crate::AssetRegistry::location_to_asset(location)
          .expect("registered reserve identity resolves"); // deos-bypass: panic-owner — test-only fixture assertion
        assert_eq!(id & primitives::assets::MASK_TYPE, TYPE_FOREIGN);
        ids.push(id);
      }
      ids.sort_unstable();
      ids.dedup();
      assert_eq!(ids.len(), 3);
      assert_eq!(
        ActorAwareAssetTransactor::to_asset_kind_and_amount(&Asset {
          id: AssetId(Location::here()),
          fun: Fungibility::Fungible(1),
        }),
        Some((AssetKind::Native, 1))
      );
    });
  }

  fn register_relay_asset() -> u32 {
    register_relay_asset_with_minimum(1)
  }

  fn register_relay_asset_with_minimum(minimum: Balance) -> u32 {
    let relay_location = Location::parent();
    crate::AssetRegistry::register_foreign_asset(
      RuntimeOrigin::root(),
      relay_location.clone(),
      primitives::assets::CurrencyMetadata {
        name: b"Relay Reserve".to_vec(),
        symbol: b"RLY".to_vec(),
        decimals: 12,
      },
      minimum,
      true,
    )
    .expect("relay reserve asset registration must succeed");
    crate::AssetRegistry::location_to_asset(relay_location)
      .expect("registered relay reserve must resolve")
  }

  #[test]
  fn mixed_ledger_refusals_return_reusable_credits_until_accounts_exist() {
    use crate::{System, tests::common::ALICE};
    use polkadot_sdk::frame_support::{assert_ok, traits::fungibles::Mutate};
    crate::tests::common::new_test_ext().execute_with(|| {
      let id = register_relay_asset_with_minimum(101);
      let ed = crate::EXISTENTIAL_DEPOSIT;
      let recipient = AccountId::new([76; 32]);
      let destination = Location::new(
        0,
        [AccountId32 {
          network: None,
          id: recipient.clone().into(),
        }],
      );
      let context = XcmContext {
        origin: Some(Location::parent()),
        message_id: [1; 32],
        topic: None,
      };
      let native: Asset = (Here, ed - 1).into();
      let foreign: Asset = (Location::parent(), 100u128).into();
      let mut holding = ActorAwareAssetTransactor::mint_asset(&native, &context).unwrap();
      holding.subsume_assets(ActorAwareAssetTransactor::mint_asset(&foreign, &context).unwrap());
      let issuance = Balances::total_issuance();
      let supply = || {
        crate::pallet_assets::Asset::<Runtime>::get(id)
          .unwrap()
          .supply
      };
      assert_eq!(supply(), 100);
      assert!(!System::account_exists(&recipient));
      let root = || polkadot_sdk::sp_io::storage::root(crate::VERSION.state_version());
      let before = root();
      // Retry the same credits directly, independent of the executor's early exit.
      for _ in 0..2 {
        let mut failed = AssetsInHolding::new();
        for single in holding.into_per_asset_holdings() {
          let (returned, error) = ActorAwareAssetTransactor::deposit_asset_with_surplus(
            single,
            &destination,
            Some(&context),
          )
          .unwrap_err();
          assert_eq!(error, XcmError::FailedToTransactAsset(""));
          assert_eq!(root(), before);
          failed.subsume_assets(returned);
        }
        assert_eq!(
          failed.assets_iter().collect::<Vec<_>>(),
          vec![native.clone(), foreign.clone()]
        );
        holding = failed;
      }
      assert_ok!(Balances::transfer_keep_alive(
        RuntimeOrigin::signed(ALICE),
        recipient.clone().into(),
        ed
      ));
      assert_eq!(Assets::mint_into(id, &recipient, 101), Ok(101));
      for single in holding.into_per_asset_holdings() {
        assert_ok!(ActorAwareAssetTransactor::deposit_asset_with_surplus(
          single,
          &destination,
          Some(&context)
        ));
      }
      assert_eq!(Balances::free_balance(&recipient), 2 * ed - 1);
      assert_eq!(Assets::balance(id, &recipient), 201);
      assert_eq!(Balances::total_issuance(), issuance);
      assert_eq!(supply(), 201);
      let account = System::account(&recipient);
      assert_eq!((account.providers, account.sufficients), (1, 1));
    });
  }

  #[cfg(not(feature = "runtime-benchmarks"))]
  #[test]
  fn parent_registry_and_class_do_not_identify_outstanding_foreign_traps() {
    use crate::{pallet_assets::Asset as Class, tests::common::new_test_ext};
    use polkadot_sdk::frame_support::{
      assert_ok,
      storage::{storage_prefix, unhashed::contains_prefixed_key},
    };

    let mut ext = new_test_ext();
    let relay = Location::parent();
    let recipient = AccountId::new([77; 32]);
    let beneficiary = Location::new(
      0,
      [AccountId32 {
        network: None,
        id: recipient.clone().into(),
      }],
    );
    let unpaid = || UnpaidExecution {
      weight_limit: Limited(crate::configs::MessageQueueServiceWeight::get()),
      check_origin: Some(relay.clone()),
    };
    let assets = |amount: u128| xcm::latest::Assets::from((relay.clone(), amount));
    let count = |amount| {
      let versioned = xcm::VersionedAssets::from(assets(amount));
      let hash = polkadot_sdk::sp_io::hashing::blake2_256(&(relay.clone(), versioned).encode());
      PolkadotXcm::asset_trap(&hash.into())
    };
    let any_trap = || contains_prefixed_key(&storage_prefix(b"PolkadotXcm", b"AssetTraps"));
    let claim = |amount, nonce| {
      process_parent(
        Xcm(vec![
          unpaid(),
          ClaimAsset {
            assets: assets(amount),
            ticket: Location::here(),
          },
          DepositAsset {
            assets: AllCounted(1).into(),
            beneficiary: beneficiary.clone(),
          },
        ]),
        nonce,
        true,
      );
    };
    let id = ext.execute_with(|| {
      let id = register_relay_asset();
      assert!(!any_trap());
      for (nonce, amount) in [(1, 100), (2, 101)] {
        process_parent(
          Xcm(vec![
            unpaid(),
            ReserveAssetDeposited(assets(amount)),
            Trap(0),
          ]),
          nonce,
          false,
        );
        assert_eq!(count(amount), 1);
      }
      // Settle one ticket first so the final delivery does not create an account.
      claim(100, 3);
      assert_eq!(Assets::balance(id, &recipient), 100);
      id
    });
    ext.commit_all().unwrap();
    ext.execute_with(|| {
      let registry_and_class = || {
        (
          AssetRegistry::location_to_asset(relay.clone()),
          AssetRegistry::asset_to_location(id),
          Class::<Runtime>::get(id).unwrap().encode(),
        )
      };
      let before = registry_and_class();
      assert_eq!(Class::<Runtime>::get(id).unwrap().supply, 201);
      assert_eq!((count(100), count(101), any_trap()), (0, 1, true));
      claim(101, 4);
      assert_eq!((count(100), count(101), any_trap()), (0, 0, false));
      assert_eq!(Assets::balance(id, &recipient), 201);
      assert_eq!(registry_and_class(), before);
      let moved = Location::new(1, [Parachain(7001)]);
      assert_ok!(crate::configs::assets_config::fixture_migrate(
        relay.clone(),
        moved.clone()
      ));
      assert_eq!(AssetRegistry::location_to_asset(moved), Some(id));
      assert_eq!(Assets::balance(id, &recipient), 201);
    });
  }

  #[cfg(not(feature = "runtime-benchmarks"))]
  #[test]
  fn parent_foreign_trap_claim_restores_real_credit_once() {
    check_foreign_claim(None);
  }

  #[cfg(not(feature = "runtime-benchmarks"))]
  #[test]
  fn parent_foreign_trap_claim_depends_on_mapping_at_claim_time() {
    for restore_before_claim in [true, false] {
      check_foreign_claim(Some(restore_before_claim));
    }
  }

  #[cfg(not(feature = "runtime-benchmarks"))]
  #[test]
  fn parent_mixed_claim_consumes_both_assets_even_when_only_native_is_restored() {
    check_parent_mixed_claim(false);
  }

  #[cfg(not(feature = "runtime-benchmarks"))]
  #[test]
  fn parent_exact_mixed_claim_rolls_back_missing_second_leg_and_retries_once() {
    claim_probe::with_exact_claim(|| check_parent_mixed_claim(true));
  }

  #[cfg(not(feature = "runtime-benchmarks"))]
  fn check_parent_mixed_claim(exact: bool) {
    use polkadot_sdk::frame_support::assert_ok;
    for migrate in [false, true] {
      crate::tests::common::new_test_ext().execute_with(|| {
        let parent = Location::parent();
        let sovereign = LocationToAccountId::convert_location(&parent).unwrap();
        let recipient = AccountId::new([77; 32]);
        let beneficiary = Location::new(
          0,
          [AccountId32 {
            network: None,
            id: recipient.clone().into(),
          }],
        );
        let id = register_relay_asset();
        let q = crate::EXISTENTIAL_DEPOSIT;
        assert_ok!(Balances::transfer_keep_alive(
          RuntimeOrigin::signed(crate::tests::common::ALICE),
          sovereign.clone().into(),
          2 * q
        ));
        let issuance = Balances::total_issuance();
        let native: Asset = (Here, q).into();
        let foreign: Asset = (parent.clone(), 100u128).into();
        let both: xcm::latest::Assets = vec![native.clone(), foreign.clone()].into();
        let versioned = xcm::VersionedAssets::from(both.clone());
        let hash = polkadot_sdk::sp_core::H256::from(polkadot_sdk::sp_io::hashing::blake2_256(
          &(parent.clone(), versioned.clone()).encode(),
        ));
        let unpaid = || UnpaidExecution {
          weight_limit: Limited(crate::configs::MessageQueueServiceWeight::get()),
          check_origin: Some(parent.clone()),
        };
        let invalid = Location::new(0, [GeneralIndex(7)]);
        assert!(LocationToAccountId::convert_location(&invalid).is_none());
        // Both credits reach the Base fallback. Destination conversion refuses before
        // either credit can be consumed; retry sees the same invalid destination.
        crate::System::reset_events();
        process_parent(
          Xcm(vec![
            unpaid(),
            WithdrawAsset(native.into()),
            ReserveAssetDeposited(foreign.into()),
            DepositAsset {
              assets: AllCounted(2).into(),
              beneficiary: invalid,
            },
          ]),
          1,
          false,
        );
        crate::System::assert_has_event(RuntimeEvent::PolkadotXcm(
          pallet_xcm::Event::ProcessXcmError {
            origin: parent.clone(),
            error: XcmError::FailedToTransactAsset(""),
            message_id: [1; 32],
          },
        ));
        crate::System::assert_has_event(RuntimeEvent::PolkadotXcm(
          pallet_xcm::Event::AssetsTrapped {
            origin: parent.clone(),
            hash,
            assets: versioned.clone(),
          },
        ));
        assert_eq!(PolkadotXcm::asset_trap(&hash), 1);
        assert_eq!(Balances::free_balance(&sovereign), q);
        assert_eq!(Balances::free_balance(&recipient), 0);
        assert_eq!(Assets::balance(id, &recipient), 0);
        let moved = Location::new(1, [Parachain(7001)]);
        if migrate {
          assert_ok!(crate::configs::assets_config::fixture_migrate(
            parent.clone(),
            moved.clone()
          ));
        }
        let supply = || {
          crate::pallet_assets::Asset::<Runtime>::get(id)
            .unwrap()
            .supply
        };
        let restore = || {
          assert_ok!(crate::configs::assets_config::fixture_migrate(
            moved.clone(),
            parent.clone()
          ));
        };
        assert_eq!(both.inner()[0].id, xcm::latest::AssetId(Location::here()));
        assert_eq!(both.inner()[1].id, xcm::latest::AssetId(parent.clone()));
        let claim = || {
          Xcm(vec![
            unpaid(),
            ClaimAsset {
              assets: both.clone(),
              ticket: Location::here(),
            },
            DepositAsset {
              assets: AllCounted(2).into(),
              beneficiary: beneficiary.clone(),
            },
          ])
        };
        if exact && migrate {
          crate::System::reset_events();
          process_parent(claim(), 2, false);
          crate::System::assert_has_event(RuntimeEvent::PolkadotXcm(
            pallet_xcm::Event::ProcessXcmError {
              origin: parent.clone(),
              error: XcmError::UnknownClaim,
              message_id: [2; 32],
            },
          ));
          assert!(!crate::System::events().iter().any(|r| matches!(
            &r.event,
            RuntimeEvent::PolkadotXcm(
              pallet_xcm::Event::AssetsClaimed { .. } | pallet_xcm::Event::AssetsTrapped { .. }
            ) | RuntimeEvent::Balances(_)
          )));
          assert_eq!(PolkadotXcm::asset_trap(&hash), 1);
          assert_eq!(Balances::free_balance(&sovereign), q);
          assert_eq!(Balances::free_balance(&recipient), 0);
          assert_eq!(Balances::total_issuance(), issuance);
          assert_eq!(Assets::balance(id, &recipient), 0);
          assert_eq!(supply(), 100);
          restore();
        }
        let missing = migrate && !exact;
        let first = if exact && migrate { 3 } else { 2 };
        for (nonce, complete) in [(first, true), (first + 1, false)] {
          crate::System::reset_events();
          process_parent(claim(), nonce, complete);
          let claimed = crate::System::events().iter().any(|r| matches!(
            &r.event,
            RuntimeEvent::PolkadotXcm(pallet_xcm::Event::AssetsClaimed { hash: h, origin, assets })
              if *h == hash && origin == &parent && assets == &versioned
          ));
          assert_eq!(claimed, complete);
          assert_eq!(PolkadotXcm::asset_trap(&hash), 0);
          assert_eq!(Balances::free_balance(&recipient), q);
          assert_eq!(Balances::total_issuance(), issuance);
          assert_eq!(
            Assets::balance(id, &recipient),
            if missing { 0 } else { 100 }
          );
          assert_eq!(supply(), 100);
          if missing && complete {
            restore();
          }
        }
      });
    }
  }

  #[cfg(not(feature = "runtime-benchmarks"))]
  #[test]
  fn parent_mixed_deposit_rolls_back_native_on_foreign_actor_refusal() {
    check_mixed_refusal(true);
  }

  #[cfg(not(feature = "runtime-benchmarks"))]
  #[test]
  fn parent_mixed_deposit_rejects_both_before_retry() {
    check_mixed_refusal(false);
  }

  #[cfg(not(feature = "runtime-benchmarks"))]
  fn check_mixed_refusal(foreign_only: bool) {
    use crate::{
      Actors,
      tests::{actors_integration_tests::mixed_xcm_recipient, common::ALICE},
    };
    use pallet_deos_actors::{ServiceHeader, ServiceNodes};
    use polkadot_sdk::frame_support::assert_ok;
    crate::tests::common::seeded_test_ext().execute_with(|| {
      let id = register_relay_asset();
      let (actor, recipient, _) = mixed_xcm_recipient(
        foreign_only.then_some(id),
        pallet_deos_actors::ActorType::System,
      );
      let beneficiary = Location::new(
        0,
        [AccountId32 {
          network: None,
          id: recipient.clone().into(),
        }],
      );
      let parent = Location::parent();
      let sovereign = LocationToAccountId::convert_location(&parent).unwrap();
      let q = crate::EXISTENTIAL_DEPOSIT;
      assert_ok!(Balances::transfer_keep_alive(
        RuntimeOrigin::signed(ALICE),
        sovereign.clone().into(),
        2 * q
      ));
      let initial = Balances::free_balance(&recipient);
      let issuance = Balances::total_issuance();
      let native: Asset = (Here, q).into();
      let foreign: Asset = (parent.clone(), 100u128).into();
      let both: xcm::latest::Assets = vec![native.clone(), foreign.clone()].into();
      let versioned = xcm::VersionedAssets::from(both.clone());
      let hash = polkadot_sdk::sp_core::H256::from(polkadot_sdk::sp_io::hashing::blake2_256(
        &(parent.clone(), versioned).encode(),
      ));
      let unpaid = || UnpaidExecution {
        weight_limit: Limited(crate::configs::MessageQueueServiceWeight::get()),
        check_origin: Some(parent.clone()),
      };
      let deposit = || DepositAsset {
        assets: AllCounted(2).into(),
        beneficiary: beneficiary.clone(),
      };
      let header = ServiceHeader::<Runtime>::get();
      assert!(!Actors::pending_signal(actor));
      assert!(!ServiceNodes::<Runtime>::contains_key(actor));
      // Inject late placement refusal for the foreign leg alone or both legs.
      ServiceHeader::<Runtime>::mutate(|h| h.count = u32::MAX);
      if !foreign_only {
        // Independent adapter control, not a trace of executor calls. Keep the two
        // real credits alive across refusals, then discard the whole preparation.
        use polkadot_sdk::frame_support::storage::{
          TransactionOutcome, with_transaction_unchecked,
        };
        with_transaction_unchecked(|| {
          let context = XcmContext {
            origin: Some(parent.clone()),
            message_id: [1; 32],
            topic: None,
          };
          let mut holding =
            ActorAwareAssetTransactor::withdraw_asset(&native, &parent, Some(&context)).unwrap();
          holding
            .subsume_assets(ActorAwareAssetTransactor::mint_asset(&foreign, &context).unwrap());
          let before = polkadot_sdk::sp_io::storage::root(crate::VERSION.state_version());
          let refuse = |single: AssetsInHolding, expected: &Asset| {
            let (returned, error) = ActorAwareAssetTransactor::deposit_asset_with_surplus(
              single,
              &beneficiary,
              Some(&context),
            )
            .unwrap_err();
            assert_eq!(
              error,
              XcmError::FailedToTransactAsset("Actors funding precommit failed")
            );
            assert_eq!(
              returned.assets_iter().collect::<Vec<_>>(),
              vec![expected.clone()]
            );
            assert_eq!(
              polkadot_sdk::sp_io::storage::root(crate::VERSION.state_version()),
              before
            );
            returned
          };
          let mut failed = AssetsInHolding::new();
          for (single, expected) in holding.into_per_asset_holdings().zip([&native, &foreign]) {
            failed.subsume_assets(refuse(single, expected));
          }
          assert_eq!(failed.len(), 2);
          let mut retry = failed.into_per_asset_holdings();
          let first = refuse(retry.next().unwrap(), &native);
          assert_eq!(
            retry.next().unwrap().assets_iter().collect::<Vec<_>>(),
            vec![foreign.clone()]
          );
          drop(first);
          TransactionOutcome::Rollback(())
        });
      }
      let consumed = process_parent(
        Xcm(vec![
          unpaid(),
          WithdrawAsset(native.into()),
          ReserveAssetDeposited(foreign.into()),
          deposit(),
        ]),
        1,
        false,
      );
      assert_eq!(consumed, UnitWeightCost::get().saturating_mul(4));
      crate::System::assert_has_event(RuntimeEvent::PolkadotXcm(
        pallet_xcm::Event::ProcessXcmError {
          origin: parent.clone(),
          error: XcmError::FailedToTransactAsset(""),
          message_id: [1; 32],
        },
      ));
      let supply = || {
        crate::pallet_assets::Asset::<Runtime>::get(id)
          .unwrap()
          .supply
      };
      assert_eq!(supply(), 100);
      assert_eq!(Balances::total_issuance(), issuance);
      assert_eq!(Balances::free_balance(&recipient), initial);
      assert_eq!(Assets::balance(id, &recipient), 0);
      assert_eq!(PolkadotXcm::asset_trap(&hash), 1);
      assert!(!Actors::pending_signal(actor));
      assert!(!ServiceNodes::<Runtime>::contains_key(actor));
      assert_eq!(ServiceHeader::<Runtime>::get().count, u32::MAX);
      ServiceHeader::<Runtime>::put(&header);
      process_parent(
        Xcm(vec![
          unpaid(),
          ClaimAsset {
            assets: both,
            ticket: Location::here(),
          },
          deposit(),
        ]),
        2,
        true,
      );
      assert_eq!(Balances::free_balance(&recipient), initial + q);
      assert_eq!(Assets::balance(id, &recipient), 100);
      assert_eq!(PolkadotXcm::asset_trap(&hash), 0);
      assert!(Actors::pending_signal(actor));
      assert!(ServiceNodes::<Runtime>::contains_key(actor));
      assert_eq!(ServiceHeader::<Runtime>::get().count, header.count + 1);
      assert_eq!(supply(), 100);
      assert_eq!(Balances::total_issuance(), issuance);
    });
  }

  #[cfg(not(feature = "runtime-benchmarks"))]
  #[test]
  fn parent_mixed_deposit_latches_system_once() {
    check_mixed_latch(pallet_deos_actors::ActorType::System);
  }

  #[cfg(all(
    not(feature = "runtime-benchmarks"),
    feature = "benchmark-authority-scaffolding"
  ))]
  #[test]
  fn parent_mixed_deposit_charges_user_once() {
    check_mixed_latch(pallet_deos_actors::ActorType::User);
  }

  #[cfg(not(feature = "runtime-benchmarks"))]
  fn check_mixed_latch(actor_type: pallet_deos_actors::ActorType) {
    use crate::{
      Actors,
      tests::{actors_integration_tests::mixed_xcm_recipient, common::ALICE},
    };
    use pallet_deos_actors::{ActorType, ServiceHeader, ServiceNodes};
    use polkadot_sdk::frame_support::{assert_ok, traits::Get};
    crate::tests::common::seeded_test_ext().execute_with(|| {
      let id = register_relay_asset();
      let (actor, recipient, fee) = mixed_xcm_recipient(None, actor_type);
      assert_eq!(fee > 0, actor_type == ActorType::User);
      let beneficiary = Location::new(
        0,
        [AccountId32 {
          network: None,
          id: recipient.clone().into(),
        }],
      );
      let parent = Location::parent();
      let sovereign = LocationToAccountId::convert_location(&parent).unwrap();
      let q = crate::EXISTENTIAL_DEPOSIT;
      assert_ok!(Balances::transfer_keep_alive(
        RuntimeOrigin::signed(ALICE),
        sovereign.clone().into(),
        3 * q
      ));
      let sink = <Runtime as pallet_deos_actors::Config>::FeeSink::get();
      let sink_before = Balances::free_balance(&sink);
      let initial = Balances::free_balance(&recipient);
      let issuance = Balances::total_issuance();
      let count = ServiceHeader::<Runtime>::get().count;
      assert!(!Actors::pending_signal(actor));
      assert!(!ServiceNodes::<Runtime>::contains_key(actor));
      let mut publication = None;
      for nonce in [1u8, 2] {
        process_parent(
          Xcm(vec![
            UnpaidExecution {
              weight_limit: Limited(crate::configs::MessageQueueServiceWeight::get()),
              check_origin: Some(parent.clone()),
            },
            WithdrawAsset((Here, q).into()),
            ReserveAssetDeposited((parent.clone(), 100u128).into()),
            DepositAsset {
              assets: AllCounted(2).into(),
              beneficiary: beneficiary.clone(),
            },
          ]),
          nonce,
          true,
        );
        assert_eq!(
          Balances::free_balance(&recipient),
          initial + u128::from(nonce) * q - fee
        );
        assert_eq!(Assets::balance(id, &recipient), 100 * u128::from(nonce));
        assert_eq!(Balances::free_balance(&sink), sink_before + fee);
        assert_eq!(Balances::total_issuance(), issuance);
        assert!(Actors::pending_signal(actor));
        let header = ServiceHeader::<Runtime>::get();
        assert_eq!(header.count, count + 1);
        let node = ServiceNodes::<Runtime>::get(actor).unwrap();
        assert_eq!(node.eligible_from, crate::System::block_number() + 1);
        let current = (header, node).encode();
        assert_eq!(publication.get_or_insert_with(|| current.clone()), &current);
      }
    });
  }

  #[cfg(not(feature = "runtime-benchmarks"))]
  #[test]
  fn parent_foreign_supply_separates_issue_deposit_and_claim_headroom() {
    use crate::{
      pallet_assets::{Asset as Class, Event as AssetEvent},
      tests::common::ALICE,
    };
    use polkadot_sdk::frame_support::traits::fungibles::Mutate;
    // A pre-existing trap precedes the large mint. Otherwise the mint precedes ingress.
    for (room, preexisting) in [200u128, 199, 101, 100, 99]
      .into_iter()
      .map(|room| (room, false))
      .chain([100, 99, 1, 0].map(|room| (room, true)))
    {
      crate::tests::common::new_test_ext().execute_with(|| {
        let id = register_relay_asset();
        let parent = Location::parent();
        let recipient = AccountId::new([77; 32]);
        let funding = Balance::MAX - room - if preexisting { 100 } else { 0 };
        if !preexisting {
          assert_eq!(Assets::mint_into(id, &ALICE, funding), Ok(funding));
        }
        let supply = || Class::<Runtime>::get(id).unwrap().supply;
        let native = Balances::total_issuance();
        let requested: Asset = (parent.clone(), 100u128).into();
        if !preexisting && room < 100 {
          // Direct mint control: no deposit, trap or retry can affect this amount.
          let context = XcmContext {
            origin: Some(parent.clone()),
            message_id: [1; 32],
            topic: None,
          };
          let holding = ActorAwareAssetTransactor::mint_asset(&requested, &context).unwrap();
          assert_eq!(
            holding.assets_iter().collect::<Vec<_>>(),
            vec![Asset::from((parent, room))]
          );
          assert_eq!(supply(), Balance::MAX);
          drop(holding);
          assert_eq!(supply(), funding);
          return;
        }
        let assets: xcm::latest::Assets = requested.into();
        let versioned = xcm::VersionedAssets::from(assets.clone());
        let hash = polkadot_sdk::sp_core::H256::from(polkadot_sdk::sp_io::hashing::blake2_256(
          &(parent.clone(), versioned.clone()).encode(),
        ));
        let unpaid = || UnpaidExecution {
          weight_limit: Limited(crate::configs::MessageQueueServiceWeight::get()),
          check_origin: Some(parent.clone()),
        };
        let deposit = || DepositAsset {
          assets: AllCounted(1).into(),
          beneficiary: Location::new(
            0,
            [AccountId32 {
              network: None,
              id: recipient.clone().into(),
            }],
          ),
        };
        let fits = !preexisting && room >= 200;
        crate::System::reset_events();
        process_parent(
          Xcm(vec![
            unpaid(),
            ReserveAssetDeposited(assets.clone()),
            if preexisting { Trap(0) } else { deposit() },
          ]),
          1,
          fits,
        );
        crate::System::assert_has_event(RuntimeEvent::Assets(AssetEvent::IssuedCredit {
          asset_id: id,
          amount: 100,
        }));
        assert_eq!(Assets::balance(id, &recipient), if fits { 100 } else { 0 });
        assert_eq!(PolkadotXcm::asset_trap(&hash), u32::from(!fits));
        if preexisting {
          assert_eq!(supply(), 100);
          assert_eq!(Assets::mint_into(id, &ALICE, funding), Ok(funding));
        }
        assert_eq!(supply(), funding + 100);
        if !fits {
          let delivered = if preexisting { room } else { room - 100 };
          let claim = || {
            Xcm(vec![
              unpaid(),
              ClaimAsset {
                assets: assets.clone(),
                ticket: Location::here(),
              },
              deposit(),
            ])
          };
          crate::System::reset_events();
          process_parent(claim(), 2, true);
          crate::System::assert_has_event(RuntimeEvent::PolkadotXcm(
            pallet_xcm::Event::AssetsClaimed {
              hash,
              origin: parent.clone(),
              assets: versioned,
            },
          ));
          let mut expected = vec![AssetEvent::IssuedCredit {
            asset_id: id,
            amount: delivered,
          }];
          if delivered != 0 {
            expected.push(AssetEvent::BurnedCredit {
              asset_id: id,
              amount: delivered,
            });
          }
          expected.push(AssetEvent::Deposited {
            asset_id: id,
            who: recipient.clone(),
            amount: delivered,
          });
          let actual: Vec<_> = crate::System::events()
            .into_iter()
            .filter_map(|record| match record.event {
              RuntimeEvent::Assets(event) => Some(event),
              _ => None,
            })
            .collect();
          assert_eq!(actual, expected);
          assert_eq!(
            crate::pallet_assets::Account::<Runtime>::contains_key(id, &recipient),
            delivered != 0
          );
          assert_eq!(PolkadotXcm::asset_trap(&hash), 0);
          assert_eq!(Assets::balance(id, &recipient), delivered);
          process_parent(claim(), 3, false);
          assert_eq!(Assets::balance(id, &recipient), delivered);
        }
        assert_eq!(supply(), funding + 100);
        assert_eq!(Assets::balance(id, &ALICE), funding);
        assert_eq!(Balances::total_issuance(), native);
      });
    }
  }

  #[cfg(not(feature = "runtime-benchmarks"))]
  #[test]
  fn parent_foreign_subminimum_claim_retraps_only_the_reconstructed_amount() {
    use crate::{System, pallet_assets::Asset as Class, tests::common::ALICE};
    use polkadot_sdk::frame_support::traits::fungibles::Mutate;
    for (room, prior) in [(0u128, 0u32), (1, 0), (99, 0), (100, 0), (1, 1), (99, 1)] {
      crate::tests::common::new_test_ext().execute_with(|| {
        let id = register_relay_asset_with_minimum(100);
        let parent = Location::parent();
        let recipient = AccountId::new([77; 32]);
        let assets = |amount: Balance| -> xcm::latest::Assets { (parent.clone(), amount).into() };
        let ticket_hash = |amount| {
          polkadot_sdk::sp_core::H256::from(polkadot_sdk::sp_io::hashing::blake2_256(
            &(parent.clone(), xcm::VersionedAssets::from(assets(amount))).encode(),
          ))
        };
        let unpaid = || UnpaidExecution {
          weight_limit: Limited(crate::configs::MessageQueueServiceWeight::get()),
          check_origin: Some(parent.clone()),
        };
        let claim = |amount, who: AccountId| {
          Xcm(vec![
            unpaid(),
            ClaimAsset {
              assets: assets(amount),
              ticket: Location::here(),
            },
            DepositAsset {
              assets: AllCounted(1).into(),
              beneficiary: Location::new(
                0,
                [AccountId32 {
                  network: None,
                  id: who.into(),
                }],
              ),
            },
          ])
        };
        let original = ticket_hash(100);
        let native = Balances::total_issuance();
        process_parent(
          Xcm(vec![unpaid(), ReserveAssetDeposited(assets(100)), Trap(0)]),
          1,
          false,
        );
        assert_eq!(PolkadotXcm::asset_trap(&original), 1);
        if prior == 1 {
          process_parent(
            Xcm(vec![unpaid(), ReserveAssetDeposited(assets(room)), Trap(0)]),
            2,
            false,
          );
          assert_eq!(PolkadotXcm::asset_trap(&ticket_hash(room)), prior);
        }
        let outstanding = 100 + Balance::from(prior) * room;
        let funding = Balance::MAX - outstanding - room;
        assert_eq!(Assets::mint_into(id, &ALICE, funding), Ok(funding));
        let supply = || Class::<Runtime>::get(id).unwrap().supply;
        assert_eq!(supply() - Assets::balance(id, &ALICE), outstanding);
        let refused = (1..100).contains(&room);
        System::reset_events();
        process_parent(claim(100, recipient.clone()), 3, !refused);
        System::assert_has_event(RuntimeEvent::PolkadotXcm(
          pallet_xcm::Event::AssetsClaimed {
            hash: original,
            origin: parent.clone(),
            assets: xcm::VersionedAssets::from(assets(100)),
          },
        ));
        assert_eq!(PolkadotXcm::asset_trap(&original), 0);
        assert_eq!(
          Assets::balance(id, &recipient),
          if room == 100 { 100 } else { 0 }
        );
        assert_eq!(
          crate::pallet_assets::Account::<Runtime>::contains_key(id, &recipient),
          room == 100
        );
        let traps: Vec<_> = System::events()
          .into_iter()
          .filter_map(|record| match record.event {
            RuntimeEvent::PolkadotXcm(pallet_xcm::Event::AssetsTrapped {
              hash,
              origin,
              assets,
            }) => Some((hash, origin, assets)),
            _ => None,
          })
          .collect();
        if refused {
          let reduced = ticket_hash(room);
          assert_ne!(original, reduced);
          assert_eq!(
            traps,
            vec![(
              reduced,
              parent.clone(),
              xcm::VersionedAssets::from(assets(room))
            )]
          );
          let count = prior + 1;
          assert_eq!(PolkadotXcm::asset_trap(&reduced), count);
          assert_eq!(outstanding - Balance::from(count) * room, 100 - room);
          // The old ticket cannot spend a reduced occurrence. Another failed deposit
          // of the reduced amount consumes and re-traps one under the same key.
          process_parent(claim(100, ALICE), 4, false);
          assert_eq!(PolkadotXcm::asset_trap(&reduced), count);
          System::reset_events();
          process_parent(claim(room, recipient.clone()), 5, false);
          for event in [
            pallet_xcm::Event::AssetsClaimed {
              hash: reduced,
              origin: parent.clone(),
              assets: xcm::VersionedAssets::from(assets(room)),
            },
            pallet_xcm::Event::AssetsTrapped {
              hash: reduced,
              origin: parent.clone(),
              assets: xcm::VersionedAssets::from(assets(room)),
            },
          ] {
            System::assert_has_event(RuntimeEvent::PolkadotXcm(event));
          }
          assert_eq!(PolkadotXcm::asset_trap(&reduced), count);
          assert_eq!(Assets::balance(id, &recipient), 0);
          assert_eq!(Assets::balance(id, &ALICE), funding);
          for paid in 1..=count {
            process_parent(claim(room, ALICE), 5 + paid as u8, true);
            let remaining = PolkadotXcm::asset_trap(&reduced);
            assert_eq!(remaining, count - paid);
            let balance = Assets::balance(id, &ALICE);
            assert_eq!(balance, funding + Balance::from(paid) * room);
            assert_eq!(
              supply() - balance - Balance::from(remaining) * room,
              100 - room
            );
          }
          process_parent(claim(room, ALICE), 8, false);
          assert_eq!(
            Assets::balance(id, &ALICE),
            funding + Balance::from(count) * room
          );
        } else {
          assert!(traps.is_empty());
          assert_eq!(Assets::balance(id, &ALICE), funding);
        }
        assert_eq!(supply(), funding + outstanding);
        assert_eq!(Balances::total_issuance(), native);
      });
    }
  }

  #[cfg(not(feature = "runtime-benchmarks"))]
  #[test]
  fn parent_first_trap_authenticates_prior_absence() {
    use crate::tests::common::{ALICE, new_test_ext};
    use codec::Encode;
    use polkadot_sdk::{
      frame_support::assert_ok,
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let parent = Location::parent();
    let q = crate::EXISTENTIAL_DEPOSIT;
    let assets: xcm::latest::Assets = (Here, q).into();
    let versioned_assets = xcm::VersionedAssets::from(assets.clone());
    let trap_hash = H256::from(polkadot_sdk::sp_io::hashing::blake2_256(
      &(parent.clone(), versioned_assets).encode(),
    ));
    let unpaid = UnpaidExecution {
      weight_limit: Limited(crate::configs::MessageQueueServiceWeight::get()),
      check_origin: Some(parent.clone()),
    };
    let mut ext = new_test_ext();
    ext.execute_with(|| {
      let sovereign = LocationToAccountId::convert_location(&parent)
        .expect("ParentIsPreset supplies the Parent sovereign");
      assert_ok!(Balances::transfer_keep_alive(
        RuntimeOrigin::signed(ALICE),
        sovereign.into(),
        2 * q,
      ));
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let mut trap_key =
      polkadot_sdk::frame_support::storage::storage_prefix(b"PolkadotXcm", b"AssetTraps").to_vec();
    trap_key.extend_from_slice(trap_hash.as_bytes());
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      process_parent(Xcm(vec![unpaid, WithdrawAsset(assets), Trap(0)]), 1, false);
    });
    ext.execute_with(|| assert_eq!(PolkadotXcm::asset_trap(&trap_hash), 1));
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    let read = read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &trap_key, None, None);
    assert_eq!(read.unwrap(), None);
  }

  #[cfg(not(feature = "runtime-benchmarks"))]
  #[test]
  fn parent_second_claim_proves_original_remaining_trap_count_domain() {
    use crate::tests::common::{ALICE, new_test_ext};
    use codec::Encode;
    use polkadot_sdk::{
      frame_support::assert_ok,
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let parent = Location::parent();
    let beneficiary = AccountId::new([80; 32]);
    let beneficiary_location = Location::new(
      0,
      [AccountId32 {
        network: None,
        id: beneficiary.clone().into(),
      }],
    );
    let q = crate::EXISTENTIAL_DEPOSIT;
    let assets: xcm::latest::Assets = (Here, q).into();
    let versioned_assets = xcm::VersionedAssets::from(assets.clone());
    let trap_hash = H256::from(polkadot_sdk::sp_io::hashing::blake2_256(
      &(parent.clone(), versioned_assets.clone()).encode(),
    ));
    let unpaid = || UnpaidExecution {
      weight_limit: Limited(crate::configs::MessageQueueServiceWeight::get()),
      check_origin: Some(parent.clone()),
    };
    let trap = || Xcm(vec![unpaid(), WithdrawAsset(assets.clone()), Trap(0)]);
    let claim = Xcm(vec![
      unpaid(),
      ClaimAsset {
        assets: assets.clone(),
        ticket: Location::here(),
      },
      DepositAsset {
        assets: AllCounted(1).into(),
        beneficiary: beneficiary_location.clone(),
      },
    ]);
    let mut ext = new_test_ext();
    ext.execute_with(|| {
      let sovereign = LocationToAccountId::convert_location(&parent)
        .expect("ParentIsPreset supplies the Parent sovereign");
      assert_ok!(Balances::transfer_keep_alive(
        RuntimeOrigin::signed(ALICE),
        sovereign.into(),
        4 * q,
      ));
      process_parent(trap(), 1, false);
      process_parent(trap(), 2, false);
      assert_eq!(PolkadotXcm::asset_trap(&trap_hash), 2);
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let mut trap_key =
      polkadot_sdk::frame_support::storage::storage_prefix(b"PolkadotXcm", b"AssetTraps").to_vec();
    trap_key.extend_from_slice(trap_hash.as_bytes());
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      process_parent(claim, 3, true);
    });
    ext.execute_with(|| {
      assert_eq!(PolkadotXcm::asset_trap(&trap_hash), 1);
      assert_eq!(Balances::free_balance(&beneficiary), q);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    let read = read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &trap_key, None, None);
    assert_eq!(read.unwrap(), Some(2u32.encode()));
  }

  #[cfg(not(feature = "runtime-benchmarks"))]
  #[test]
  fn parent_native_claim_removal_proves_original_trap_count_domain() {
    use crate::tests::common::{ALICE, new_test_ext};
    use codec::Encode;
    use polkadot_sdk::{
      frame_support::assert_ok,
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let parent = Location::parent();
    let beneficiary = AccountId::new([79; 32]);
    let beneficiary_location = Location::new(
      0,
      [AccountId32 {
        network: None,
        id: beneficiary.clone().into(),
      }],
    );
    let q = crate::EXISTENTIAL_DEPOSIT;
    let assets: xcm::latest::Assets = (Here, q).into();
    let versioned_assets = xcm::VersionedAssets::from(assets.clone());
    let trap_hash = H256::from(polkadot_sdk::sp_io::hashing::blake2_256(
      &(parent.clone(), versioned_assets.clone()).encode(),
    ));
    let unpaid = || UnpaidExecution {
      weight_limit: Limited(crate::configs::MessageQueueServiceWeight::get()),
      check_origin: Some(parent.clone()),
    };
    let claim = Xcm(vec![
      unpaid(),
      ClaimAsset {
        assets: assets.clone(),
        ticket: Location::here(),
      },
      DepositAsset {
        assets: AllCounted(1).into(),
        beneficiary: beneficiary_location.clone(),
      },
    ]);
    let mut ext = new_test_ext();
    ext.execute_with(|| {
      let sovereign = LocationToAccountId::convert_location(&parent)
        .expect("ParentIsPreset supplies the Parent sovereign");
      assert_ok!(Balances::transfer_keep_alive(
        RuntimeOrigin::signed(ALICE),
        sovereign.into(),
        2 * q,
      ));
      process_parent(
        Xcm(vec![unpaid(), WithdrawAsset(assets.clone()), Trap(0)]),
        1,
        false,
      );
      assert_eq!(PolkadotXcm::asset_trap(&trap_hash), 1);
    });
    ext.commit_all().unwrap();
    let root: H256 = *ext.as_backend().root();
    let mut trap_key =
      polkadot_sdk::frame_support::storage::storage_prefix(b"PolkadotXcm", b"AssetTraps").to_vec();
    trap_key.extend_from_slice(trap_hash.as_bytes());
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      process_parent(claim, 2, true);
    });
    ext.execute_with(|| {
      assert_eq!(PolkadotXcm::asset_trap(&trap_hash), 0);
      assert_eq!(Balances::free_balance(&beneficiary), q);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    let read = read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &trap_key, None, None);
    assert_eq!(read.unwrap(), Some(1u32.encode()));
  }

  #[cfg(not(feature = "runtime-benchmarks"))]
  #[test]
  fn parent_trap_increment_proves_original_count_and_storage_domain() {
    use crate::tests::common::seeded_test_ext;
    use polkadot_sdk::{
      frame_support::traits::StorageInfoTrait,
      sp_core::{Blake2Hasher, H256},
      sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
    };
    let mut ext = seeded_test_ext();
    let relay = Location::parent();
    let assets: xcm::latest::Assets = (relay.clone(), 100u128).into();
    let versioned = xcm::VersionedAssets::from(assets.clone());
    let hash = H256::from(polkadot_sdk::sp_io::hashing::blake2_256(
      &(relay.clone(), versioned).encode(),
    ));
    let unpaid = || UnpaidExecution {
      weight_limit: Limited(crate::configs::MessageQueueServiceWeight::get()),
      check_origin: Some(relay.clone()),
    };
    let message = || {
      Xcm(vec![
        unpaid(),
        ReserveAssetDeposited(assets.clone()),
        Trap(0),
      ])
    };
    ext.execute_with(|| {
      let _ = register_relay_asset();
      process_parent(message(), 1, false);
      assert_eq!(PolkadotXcm::asset_trap(&hash), 1);
    });
    ext.commit_all().unwrap();
    let parent_root = *ext.as_backend().root();
    let mut trap_key =
      polkadot_sdk::frame_support::storage::storage_prefix(b"PolkadotXcm", b"AssetTraps").to_vec();
    trap_key.extend_from_slice(hash.as_bytes());
    assert_eq!(trap_key.len(), 64);
    let info = <crate::AllPalletsWithSystem as StorageInfoTrait>::storage_info();
    let trap_info = info
      .iter()
      .find(|info| info.pallet_name == b"PolkadotXcm" && info.storage_name == b"AssetTraps")
      .expect("AssetTraps storage info is declared");
    // pallet-xcm is `#[pallet::without_storage_info]`, so the source domain is asserted here.
    assert_eq!(trap_info.max_size, None);
    let recorder = Recorder::<Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      process_parent(message(), 2, false);
    });
    ext.execute_with(|| {
      assert_eq!(PolkadotXcm::asset_trap(&hash), 2);
    });
    let proof = recorder.to_storage_proof();
    let db = proof.to_memory_db::<Blake2Hasher>();
    assert_eq!(
      read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &parent_root, &trap_key, None, None)
        .unwrap(),
      Some(1u32.encode())
    );
  }

  #[cfg(not(feature = "runtime-benchmarks"))]
  mod claim_probe {
    use super::*;
    use std::cell::Cell;
    use xcm_executor::traits::{ClaimAssets, DropAssets};

    thread_local! {
      static REQUIRE_EXACT: Cell<bool> = const { Cell::new(false) };
    }

    pub(super) fn with_exact_claim<T>(test: impl FnOnce() -> T) -> T {
      struct Restore(bool);
      impl Drop for Restore {
        fn drop(&mut self) {
          REQUIRE_EXACT.set(self.0);
        }
      }
      let _restore = Restore(REQUIRE_EXACT.replace(true));
      test()
    }

    pub struct ClaimProbe;

    impl DropAssets for ClaimProbe {
      fn drop_assets(origin: &Location, assets: AssetsInHolding, context: &XcmContext) -> Weight {
        super::terminal_capacity::observe_drop(context);
        <PolkadotXcm as DropAssets>::drop_assets(origin, assets, context)
      }
    }

    impl ClaimAssets for ClaimProbe {
      fn claim_assets(
        origin: &Location,
        ticket: &Location,
        what: &xcm::latest::Assets,
        context: &XcmContext,
      ) -> Option<AssetsInHolding> {
        if REQUIRE_EXACT.get() {
          ExactClaims::claim_assets(origin, ticket, what, context)
        } else {
          <PolkadotXcm as ClaimAssets>::claim_assets(origin, ticket, what, context)
        }
      }
    }
  }

  #[cfg(not(feature = "runtime-benchmarks"))]
  pub use claim_probe::ClaimProbe;

  #[cfg(not(feature = "runtime-benchmarks"))]
  #[test]
  fn parent_queue_commits_fresh_reserve_and_short_claim_in_one_payload() {
    check_parent_queue_claim(false);
  }

  #[cfg(not(feature = "runtime-benchmarks"))]
  #[test]
  fn parent_exact_reconstruction_refuses_short_claim_without_reverting_reserve_credit() {
    claim_probe::with_exact_claim(|| check_parent_queue_claim(true));
  }

  #[cfg(not(feature = "runtime-benchmarks"))]
  fn check_parent_queue_claim(require_exact: bool) {
    use crate::{
      MessageQueue, System,
      tests::common::{ALICE, BOB, new_test_ext},
    };
    use polkadot_sdk::{
      cumulus_primitives_core::AggregateMessageOrigin,
      frame_support::{
        storage::{TransactionOutcome, with_transaction},
        traits::{
          EnqueueMessage, ProcessMessage, QueueFootprintQuery, ServiceQueues,
          fungibles::{Inspect, Mutate},
        },
        weights::WeightMeter,
      },
      pallet_message_queue::Event as QueueEvent,
      sp_io::{hashing::blake2_256, storage},
    };

    for existing in [false, true] {
      let complete = existing && !require_exact;
      new_test_ext().execute_with(|| {
        let id = register_relay_asset_with_minimum(100);
        let funding = Balance::MAX - 300;
        assert_eq!(Assets::mint_into(id, &ALICE, funding), Ok(funding));
        assert_eq!(Assets::mint_into(id, &BOB, 100), Ok(100));
        let relay = Location::parent();
        let assets = |n: Balance| xcm::latest::Assets::from((relay.clone(), n));
        let count = |n| {
          let key = (relay.clone(), xcm::VersionedAssets::from(assets(n)));
          PolkadotXcm::asset_trap(&blake2_256(&key.encode()).into())
        };
        let unpaid = UnpaidExecution { weight_limit: Unlimited, check_origin: Some(relay.clone()) };
        process_parent(Xcm(vec![unpaid.clone(), ReserveAssetDeposited(assets(100)), Trap(0)]), 1, false);
        assert_eq!((count(100), count(99)), (1, 0));
        assert_eq!(Assets::total_issuance(id), Balance::MAX - 100);

        // The reserve deposit succeeds first. Only 99 units of issuance headroom
        // remain for reconstructing the old claim. Vary only its destination.
        let absent = AccountId::new([77; 32]);
        let deposit = |who: AccountId| DepositAsset {
          assets: AllCounted(1).into(),
          beneficiary: Location::new(0, [AccountId32 { network: None, id: who.into() }]),
        };
        let payload = VersionedXcm::<RuntimeCall>::from(Xcm(vec![
          unpaid, ReserveAssetDeposited(assets(1)), deposit(BOB),
          ClaimAsset { assets: assets(100), ticket: Location::here() },
          deposit(if existing { ALICE } else { absent.clone() }),
        ])).encode();
        let origin = AggregateMessageOrigin::Parent;
        let limit = crate::configs::MessageQueueServiceWeight::get();
        let check_effects = || {
          assert_eq!(Assets::total_issuance(id), Balance::MAX - 99);
          assert_eq!(Assets::balance(id, &BOB), 101);
          assert_eq!(Assets::balance(id, &ALICE), funding + if complete { 99 } else { 0 });
          assert_eq!(Assets::balance(id, &absent), 0);
          if require_exact {
            assert_eq!((count(100), count(99)), (1, 0));
            assert!(System::events().iter().any(|r| matches!(
              &r.event,
              RuntimeEvent::PolkadotXcm(pallet_xcm::Event::ProcessXcmError {
                error: XcmError::UnknownClaim, ..
              })
            )));
            assert!(!System::events().iter().any(|r| matches!(
              &r.event,
              RuntimeEvent::PolkadotXcm(
                pallet_xcm::Event::AssetsClaimed { .. } | pallet_xcm::Event::AssetsTrapped { .. }
              )
            )));
          } else {
            assert_eq!((count(100), count(99)), (0, u32::from(!complete)));
          }
        };
        System::reset_events();
        MessageQueue::enqueue_message(payload.as_slice().try_into().unwrap(), origin.clone());
        // Counterfactual: discard the entire processor result, not the queue item.
        let root = storage::root(crate::VERSION.state_version());
        let rollback: Result<(), DispatchError> = with_transaction(|| {
          let mut message_id = blake2_256(&payload);
          let outcome = <Runtime as pallet_message_queue::Config>::MessageProcessor::process_message(
            &payload, origin.clone(), &mut WeightMeter::with_limit(limit), &mut message_id,
          );
          assert_eq!(outcome, Ok(complete));
          check_effects();
          TransactionOutcome::Rollback(Ok(()))
        });
        rollback.unwrap();
        assert_eq!(storage::root(crate::VERSION.state_version()), root);
        assert_eq!(count(100), 1);
        assert_eq!(Assets::balance(id, &BOB), 100);

        MessageQueue::service_queues(limit);
        check_effects();
        assert_eq!(MessageQueue::footprint(origin), Default::default());
        assert!(System::events().iter().any(|r| matches!(
          &r.event,
          RuntimeEvent::MessageQueue(QueueEvent::Processed { origin: AggregateMessageOrigin::Parent, success, .. })
          if *success == complete
        )));
        if require_exact {
          use frame_support::traits::tokens::{Fortitude, Preservation};
          // Restore just enough headroom, then retry only the retained claim.
          assert_eq!(
            Assets::burn_from(id, &ALICE, 1, Preservation::Preserve, Precision::Exact, Fortitude::Polite),
            Ok(1)
          );
          let retry = |delivery| Xcm(vec![
            UnpaidExecution { weight_limit: Unlimited, check_origin: Some(relay.clone()) },
            ClaimAsset { assets: assets(100), ticket: Location::here() },
            delivery,
          ]);
          // Exact reconstruction commits before a later deposit can fail. The
          // unchanged count now comes from a new trap, not claim rollback.
          System::reset_events();
          process_parent(retry(DepositAsset {
            assets: AllCounted(1).into(),
            beneficiary: Location::new(0, [GeneralIndex(7)]),
          }), 2, false);
          let events: Vec<_> = System::events().into_iter().filter_map(|r| match r.event {
            RuntimeEvent::PolkadotXcm(event) => Some(event),
            _ => None,
          }).collect();
          assert!(matches!(events.as_slice(), [
            pallet_xcm::Event::AssetsClaimed { hash: claimed, .. },
            pallet_xcm::Event::ProcessXcmError { error: XcmError::FailedToTransactAsset(_), .. },
            pallet_xcm::Event::AssetsTrapped { hash: trapped, .. },
          ] if claimed == trapped));
          assert_eq!((count(100), count(99)), (1, 0));
          process_parent(retry(deposit(absent.clone())), 3, true);
          process_parent(retry(deposit(absent.clone())), 4, false);
          assert_eq!((count(100), count(99)), (0, 0));
          assert_eq!(Assets::balance(id, &absent), 100);
          assert_eq!(Assets::balance(id, &BOB), 101);
          assert_eq!(Assets::total_issuance(id), Balance::MAX - 100);
        }
      });
    }
  }

  #[cfg(not(feature = "runtime-benchmarks"))]
  #[test]
  fn direct_signed_claim_requires_matching_claimer_and_version() {
    check_direct_claim(None);
  }

  #[cfg(not(feature = "runtime-benchmarks"))]
  #[test]
  fn direct_signed_claim_rolls_back_incomplete_but_commits_short_delivery() {
    for room in [99, 0] {
      check_direct_claim(Some(room));
    }
  }

  #[cfg(not(feature = "runtime-benchmarks"))]
  fn check_direct_claim(headroom: Option<Balance>) {
    use crate::tests::common::{ALICE, BOB};
    use polkadot_sdk::frame_support::assert_ok;
    use xcm::IntoVersion;
    crate::tests::common::new_test_ext().execute_with(|| {
      let id = register_relay_asset_with_minimum(100);
      let parent = Location::parent();
      let local = |who: AccountId| {
        Location::new(
          0,
          [AccountId32 {
            network: None,
            id: who.into(),
          }],
        )
      };
      let assets: xcm::latest::Assets = (parent.clone(), 100u128).into();
      let current = xcm::VersionedAssets::from(assets.clone());
      let hash = |origin: Location| {
        polkadot_sdk::sp_core::H256::from(polkadot_sdk::sp_io::hashing::blake2_256(
          &(origin, current.clone()).encode(),
        ))
      };
      let relay = hash(parent.clone());
      let signed = hash(local(ALICE));
      assert_ne!(relay, signed);
      let dispatch = |who, versioned, beneficiary| {
        PolkadotXcm::claim_assets(
          RuntimeOrigin::signed(who),
          Box::new(versioned),
          Box::new(xcm::VersionedLocation::from(local(beneficiary))),
        )
      };
      let claim = |who, versioned| dispatch(who, versioned, BOB);
      let unknown = || {
        DispatchError::from(
          pallet_xcm::Error::<Runtime>::LocalExecutionIncompleteWithError {
            index: 0,
            error: XcmError::UnknownClaim.into(),
          },
        )
      };
      for hinted in [false, true] {
        let mut instructions = vec![
          UnpaidExecution {
            weight_limit: Limited(crate::configs::MessageQueueServiceWeight::get()),
            check_origin: Some(parent.clone()),
          },
          ReserveAssetDeposited(assets.clone()),
        ];
        if hinted {
          instructions.push(SetHints {
            hints: vec![xcm::latest::Hint::AssetClaimer {
              location: local(ALICE),
            }]
            .try_into()
            .unwrap(),
          });
        }
        instructions.push(Trap(0));
        process_parent(Xcm(instructions), 1 + u8::from(hinted), false);
        assert_eq!(PolkadotXcm::asset_trap(&relay), 1);
        assert_eq!(PolkadotXcm::asset_trap(&signed), u32::from(hinted));
        let before = polkadot_sdk::sp_io::storage::root(crate::VERSION.state_version());
        if !hinted {
          assert_eq!(claim(ALICE, current.clone()), Err(unknown()));
        } else {
          assert_eq!(claim(BOB, current.clone()), Err(unknown()));
          assert_eq!(
            claim(ALICE, current.clone().into_version(4).unwrap()),
            Err(unknown())
          );
        }
        assert_eq!(
          polkadot_sdk::sp_io::storage::root(crate::VERSION.state_version()),
          before
        );
      }
      assert_eq!(Assets::balance(id, &BOB), 0);
      if let Some(room) = headroom {
        use polkadot_sdk::frame_support::traits::fungibles::Mutate;
        let funding = Balance::MAX - 200 - room;
        assert_eq!(Assets::mint_into(id, &ALICE, funding), Ok(funding));
        let native = Balances::total_issuance();
        crate::System::reset_events();
        if room > 0 {
          let before = polkadot_sdk::sp_io::storage::root(crate::VERSION.state_version());
          assert_eq!(
            claim(ALICE, current.clone()),
            Err(
              pallet_xcm::Error::<Runtime>::LocalExecutionIncompleteWithError {
                index: 1,
                error: XcmError::FailedToTransactAsset("").into(),
              }
              .into()
            )
          );
          assert_eq!(
            polkadot_sdk::sp_io::storage::root(crate::VERSION.state_version()),
            before
          );
          assert_eq!(crate::System::event_count(), 0);
          assert_eq!(PolkadotXcm::asset_trap(&signed), 1);
          // Same original ticket, now targeting an existing holding.
          assert_ok!(dispatch(ALICE, current.clone(), ALICE));
        } else {
          assert_ok!(claim(ALICE, current.clone()));
        }
        crate::System::assert_has_event(RuntimeEvent::PolkadotXcm(
          pallet_xcm::Event::AssetsClaimed {
            hash: signed,
            origin: local(ALICE),
            assets: current.clone(),
          },
        ));
        assert_eq!(PolkadotXcm::asset_trap(&signed), 0);
        assert_eq!(PolkadotXcm::asset_trap(&relay), 1);
        assert_eq!(Assets::balance(id, &ALICE), funding + room);
        assert!(!crate::pallet_assets::Account::<Runtime>::contains_key(
          id, &BOB
        ));
        assert_eq!(
          crate::pallet_assets::Asset::<Runtime>::get(id)
            .unwrap()
            .supply,
          funding + 200
        );
        assert_eq!(Balances::total_issuance(), native);
        assert_eq!(claim(ALICE, current), Err(unknown()));
        return;
      }
      assert_ok!(claim(ALICE, current.clone()));
      assert_eq!(Assets::balance(id, &BOB), 100);
      assert_eq!(PolkadotXcm::asset_trap(&signed), 0);
      assert_eq!(PolkadotXcm::asset_trap(&relay), 1);
      assert_eq!(claim(ALICE, current), Err(unknown()));
      assert_eq!(Assets::balance(id, &BOB), 100);
    });
  }

  #[cfg(not(feature = "runtime-benchmarks"))]
  fn check_foreign_claim(restore_before_claim: Option<bool>) {
    use crate::pallet_assets::{Asset as Class, Event as AssetEvent};

    crate::tests::common::seeded_test_ext().execute_with(|| {
      let id = register_relay_asset();
      let parent = Location::parent();
      let recipient = AccountId::new([77; 32]);
      let beneficiary = Location::new(
        0,
        [AccountId32 {
          network: None,
          id: recipient.clone().into(),
        }],
      );
      let assets: xcm::latest::Assets = (parent.clone(), 100u128).into();
      let versioned = xcm::VersionedAssets::from(assets.clone());
      let hash = polkadot_sdk::sp_core::H256::from(polkadot_sdk::sp_io::hashing::blake2_256(
        &(parent.clone(), versioned.clone()).encode(),
      ));
      let unpaid = || UnpaidExecution {
        weight_limit: Limited(crate::configs::MessageQueueServiceWeight::get()),
        check_origin: Some(parent.clone()),
      };
      let native = Balances::total_issuance();
      let supply = || Class::<Runtime>::get(id).unwrap().supply;
      assert_eq!(supply(), 0);
      assert_eq!(PolkadotXcm::asset_trap(&hash), 0);
      process_parent(
        Xcm(vec![
          unpaid(),
          ReserveAssetDeposited(assets.clone()),
          Trap(0),
        ]),
        1,
        false,
      );
      assert_eq!(PolkadotXcm::asset_trap(&hash), 1);
      assert_eq!(supply(), 100);
      assert_eq!(Assets::balance(id, &recipient), 0);
      assert_eq!(Balances::total_issuance(), native);

      let moved = Location::new(1, [Parachain(7001)]);
      let migrate = |from: &Location, to: &Location| {
        polkadot_sdk::frame_support::assert_ok!(crate::configs::assets_config::fixture_migrate(
          from.clone(),
          to.clone()
        ));
        assert_eq!(crate::AssetRegistry::location_to_asset(from.clone()), None);
        assert_eq!(
          crate::AssetRegistry::location_to_asset(to.clone()),
          Some(id)
        );
        assert_eq!(
          crate::AssetRegistry::asset_to_location(id).as_ref(),
          Some(to)
        );
        assert_eq!(supply(), 100);
      };
      if let Some(restore) = restore_before_claim {
        migrate(&parent, &moved);
        if restore {
          migrate(&moved, &parent);
        }
        assert_eq!(PolkadotXcm::asset_trap(&hash), 1);
      }
      let claim = || {
        Xcm(vec![
          unpaid(),
          ClaimAsset {
            assets: assets.clone(),
            ticket: Location::here(),
          },
          DepositAsset {
            assets: AllCounted(1).into(),
            beneficiary: beneficiary.clone(),
          },
        ])
      };
      let supported = restore_before_claim != Some(false);
      for (nonce, complete) in [(2, true), (3, false)] {
        crate::System::reset_events();
        process_parent(claim(), nonce, complete);
        assert_eq!(
          crate::System::events().iter().any(|r| matches!(
            &r.event,
            RuntimeEvent::PolkadotXcm(pallet_xcm::Event::AssetsClaimed { hash: h, origin, assets })
              if *h == hash && origin == &parent && assets == &versioned
          )),
          complete
        );
        let changes: Vec<_> = crate::System::events()
          .into_iter()
          .filter_map(|r| match r.event {
            RuntimeEvent::Assets(event) => Some(event),
            _ => None,
          })
          .collect();
        let expected = if complete && supported {
          vec![
            AssetEvent::IssuedCredit {
              asset_id: id,
              amount: 100,
            },
            AssetEvent::BurnedCredit {
              asset_id: id,
              amount: 100,
            },
            AssetEvent::Deposited {
              asset_id: id,
              who: recipient.clone(),
              amount: 100,
            },
          ]
        } else {
          Vec::new()
        };
        assert_eq!(changes, expected);
        assert_eq!(PolkadotXcm::asset_trap(&hash), 0);
        assert_eq!(supply(), 100);
        assert_eq!(
          Assets::balance(id, &recipient),
          if supported { 100 } else { 0 }
        );
        assert_eq!(Balances::free_balance(&recipient), 0);
        assert_eq!(Balances::total_issuance(), native);
        if complete && !supported {
          // Restoring the mapping after consumption cannot restore the claim ticket.
          migrate(&moved, &parent);
          assert_eq!(PolkadotXcm::asset_trap(&hash), 0);
        }
      }
    });
  }

  #[test]
  fn relay_reserve_deposit_uses_registered_foreign_ledger_not_native_supply() {
    crate::tests::common::seeded_test_ext().execute_with(|| {
      let relay_location = Location::parent();
      let asset_id = register_relay_asset();
      let recipient = AccountId::new([77u8; 32]);
      let recipient_location = Location::new(
        0,
        [AccountId32 {
          network: None,
          id: recipient.clone().into(),
        }],
      );
      let native_before = crate::Balances::free_balance(&recipient);
      let mut holding = AssetsInHolding::new();
      holding
        .fungible
        .insert(AssetId(relay_location), Box::new(BenchmarkCredit(100)));

      <ActorAwareAssetTransactor as TransactAsset>::deposit_asset(
        holding,
        &recipient_location,
        None,
      )
      .expect("registered relay reserve deposit must succeed");

      assert_eq!(crate::Balances::free_balance(&recipient), native_before);
      assert_eq!(
        <crate::Assets as frame_support::traits::fungibles::Inspect<AccountId>>::balance(
          asset_id, &recipient,
        ),
        100
      );
      assert_eq!(
        ActorAwareAssetTransactor::to_asset_kind_and_amount(&Asset {
          id: AssetId(Location::here()),
          fun: Fungibility::Fungible(100),
        }),
        Some((AssetKind::Native, 100))
      );
    });
  }

  #[test]
  fn ordinary_and_surplus_deposits_preserve_unknown_mapping_and_destination_failures() {
    crate::tests::common::seeded_test_ext().execute_with(|| {
      let recipient = AccountId::new([78u8; 32]);
      let recipient_location = Location::new(
        0,
        [AccountId32 {
          network: None,
          id: recipient.clone().into(),
        }],
      );
      let root_before =
        polkadot_sdk::sp_io::storage::root(polkadot_sdk::sp_runtime::StateVersion::V1);
      let unknown_asset = Asset {
        id: AssetId(Location::new(1, [Parachain(9_999)])),
        fun: Fungibility::Fungible(100),
      };
      let mut unknown_holding = AssetsInHolding::new();
      unknown_holding
        .fungible
        .insert(unknown_asset.id.clone(), Box::new(BenchmarkCredit(100)));
      for _ in 0..2 {
        let (returned, error) =
          ActorAwareAssetTransactor::deposit_asset(unknown_holding, &recipient_location, None)
            .unwrap_err();
        assert_eq!(error, XcmError::AssetNotFound);
        assert_eq!(
          returned.assets_iter().collect::<Vec<_>>(),
          vec![unknown_asset.clone()]
        );
        unknown_holding = returned;
      }

      let invalid_destination = Location::new(0, [GeneralIndex(7)]);
      let native_asset = Asset {
        id: AssetId(Location::here()),
        fun: Fungibility::Fungible(1_000_000_000_000),
      };
      let mut invalid_holding = AssetsInHolding::new();
      invalid_holding.fungible.insert(
        native_asset.id.clone(),
        Box::new(BenchmarkCredit(1_000_000_000_000)),
      );
      for _ in 0..2 {
        let (returned, error) = ActorAwareAssetTransactor::deposit_asset_with_surplus(
          invalid_holding,
          &invalid_destination,
          None,
        )
        .unwrap_err();
        assert_eq!(
          error,
          XcmError::FailedToTransactAsset("AccountIdConversionFailed")
        );
        assert_eq!(
          returned.assets_iter().collect::<Vec<_>>(),
          vec![native_asset.clone()]
        );
        invalid_holding = returned;
      }
      assert_eq!(crate::Balances::free_balance(&recipient), 0);
      assert_eq!(
        polkadot_sdk::sp_io::storage::root(polkadot_sdk::sp_runtime::StateVersion::V1),
        root_before,
        "unknown mappings and destinations preserve exact runtime state"
      );
    });
  }

  #[test]
  fn surplus_deposit_credits_the_same_native_ledger_as_ordinary_deposit() {
    crate::tests::common::seeded_test_ext().execute_with(|| {
      let recipient = AccountId::new([79u8; 32]);
      let recipient_location = Location::new(
        0,
        [AccountId32 {
          network: None,
          id: recipient.clone().into(),
        }],
      );
      let amount = 2_000_000_000_000u128;
      let mut holding = AssetsInHolding::new();
      holding
        .fungible
        .insert(AssetId(Location::here()), Box::new(BenchmarkCredit(amount)));
      <ActorAwareAssetTransactor as TransactAsset>::deposit_asset_with_surplus(
        holding,
        &recipient_location,
        None,
      )
      .expect("native surplus deposit succeeds"); // deos-bypass: panic-owner — test-only fixture assertion
      assert_eq!(crate::Balances::free_balance(&recipient), amount);
    });
  }

  #[test]
  fn test_location_to_asset_id_relay_token() {
    use polkadot_sdk::sp_runtime::traits::Convert;
    // Relay chain native token (parent)
    let relay_location = Location::parent();

    let asset_id = LocationToAssetId::convert(relay_location);
    // Should return ID directly
    let asset_kind = primitives::AssetKind::Foreign(asset_id);
    assert!(asset_kind.is_canonical());
    assert!(asset_kind.is_foreign());
  }

  #[test]
  fn test_location_to_asset_id_sibling_parachain() {
    use polkadot_sdk::sp_runtime::traits::Convert;
    // Sibling parachain asset (e.g., from parachain 1000)
    let sibling_location = Location::new(1, [Parachain(1000)]);

    let asset_id = LocationToAssetId::convert(sibling_location);

    let asset_kind = primitives::AssetKind::Foreign(asset_id);
    assert!(asset_kind.is_canonical());
    assert!(asset_kind.is_foreign());
  }

  #[test]
  fn test_location_to_asset_id_deterministic() {
    use polkadot_sdk::sp_runtime::traits::Convert;
    // Same location should always produce same asset ID
    let location = Location::new(1, [Parachain(2000)]);

    let id1 = LocationToAssetId::convert(location.clone());
    let id2 = LocationToAssetId::convert(location);

    assert_eq!(id1, id2, "Same location must produce same asset ID");
  }

  #[test]
  fn test_location_to_asset_id_different_parachains() {
    use polkadot_sdk::sp_runtime::traits::Convert;
    // Different parachains should produce different asset IDs
    let para_1000 = Location::new(1, [Parachain(1000)]);
    let para_2000 = Location::new(1, [Parachain(2000)]);

    let id1 = LocationToAssetId::convert(para_1000);
    let id2 = LocationToAssetId::convert(para_2000);

    assert_ne!(
      id1, id2,
      "Different parachains must produce different asset IDs"
    );

    // Both should be in Foreign namespace
    assert_eq!(id1 & primitives::assets::MASK_TYPE, TYPE_FOREIGN);
    assert_eq!(id2 & primitives::assets::MASK_TYPE, TYPE_FOREIGN);
  }

  #[test]
  fn test_location_to_asset_id_complex_location() {
    use polkadot_sdk::sp_runtime::traits::Convert;
    // Asset from sibling parachain with additional context
    let complex_location =
      Location::new(1, [Parachain(1000), PalletInstance(50), GeneralIndex(42)]);

    let asset_id = LocationToAssetId::convert(complex_location);

    assert_eq!(asset_id & primitives::assets::MASK_TYPE, TYPE_FOREIGN);
  }

  #[test]
  fn test_reserve_assets_from_relay() {
    // Relay chain should be trusted for reserve transfers
    let relay_location = Location::parent();
    let assets = vec![];
    assert!(
      ReserveAssetsFrom::contains(&(relay_location, assets)),
      "Relay chain should be trusted"
    );
  }

  #[test]
  fn test_reserve_assets_from_sibling() {
    // Sibling parachains should be trusted
    let sibling_location = Location::new(1, [Parachain(1000)]);
    let assets = vec![];
    assert!(
      ReserveAssetsFrom::contains(&(sibling_location, assets)),
      "Sibling should be trusted"
    );
  }

  #[test]
  fn test_reserve_assets_from_untrusted() {
    // Random locations should not be trusted
    let untrusted_location =
      Location::new(2, [GlobalConsensus(NetworkId::Ethereum { chain_id: 1 })]);
    let assets = vec![];
    assert!(
      !ReserveAssetsFrom::contains(&(untrusted_location, assets)),
      "External network should not be trusted"
    );
  }

  #[test]
  fn test_foreign_assets_from_sibling_filter() {
    // Asset from sibling parachain
    let sibling_origin = Location::new(1, [Parachain(1000)]);
    let asset_location = Location::new(1, [Parachain(1000), PalletInstance(50)]);
    let asset = Asset {
      id: AssetId(asset_location),
      fun: Fungibility::Fungible(1000),
    };

    assert!(
      ForeignAssetsFromSibling::contains(&asset, &sibling_origin),
      "Asset from sibling should be accepted"
    );
  }

  #[test]
  fn test_foreign_assets_from_sibling_rejects_mismatch() {
    // Asset claims to be from para 1000 but origin is para 2000
    let origin = Location::new(1, [Parachain(2000)]);
    let asset_location = Location::new(1, [Parachain(1000)]);
    let asset = Asset {
      id: AssetId(asset_location),
      fun: Fungibility::Fungible(1000),
    };

    assert!(
      !ForeignAssetsFromSibling::contains(&asset, &origin),
      "Asset from different parachain should be rejected"
    );
  }

  #[test]
  fn test_xcm_origin_converter_maps_parent_to_relay_origin() {
    let converted =
      <XcmOriginToTransactDispatchOrigin as ConvertOrigin<RuntimeOrigin>>::convert_origin(
        Location::parent(),
        xcm::latest::OriginKind::Native,
      )
      .expect("parent origin should convert");
    assert_eq!(
      converted.into_caller().encode(),
      RuntimeOrigin::from(cumulus_pallet_xcm::Origin::Relay)
        .into_caller()
        .encode()
    );
  }

  #[test]
  fn test_xcm_origin_converter_maps_sibling_to_sibling_origin() {
    let converted =
      <XcmOriginToTransactDispatchOrigin as ConvertOrigin<RuntimeOrigin>>::convert_origin(
        Location::new(1, [Parachain(2000)]),
        xcm::latest::OriginKind::Native,
      )
      .expect("sibling origin should convert");
    assert_eq!(
      converted.into_caller().encode(),
      RuntimeOrigin::from(cumulus_pallet_xcm::Origin::SiblingParachain(2000u32.into()))
        .into_caller()
        .encode()
    );
  }

  #[test]
  fn test_xcm_origin_converter_maps_account_id32_to_signed_origin() {
    let who = AccountId::new([7u8; 32]);
    let converted =
      <XcmOriginToTransactDispatchOrigin as ConvertOrigin<RuntimeOrigin>>::convert_origin(
        Location::new(
          0,
          [AccountId32 {
            network: None,
            id: who.clone().into(),
          }],
        ),
        xcm::latest::OriginKind::Native,
      )
      .expect("account id32 origin should convert");
    assert_eq!(
      converted.into_caller().encode(),
      RuntimeOrigin::signed(who).into_caller().encode()
    );
  }

  #[test]
  fn test_xcm_origin_converter_maps_xcm_passthrough_origin() {
    let location = Location::new(1, [Parachain(3000), PalletInstance(42)]);
    let converted =
      <XcmOriginToTransactDispatchOrigin as ConvertOrigin<RuntimeOrigin>>::convert_origin(
        location.clone(),
        xcm::latest::OriginKind::Xcm,
      )
      .expect("xcm passthrough origin should convert");
    assert_eq!(
      converted.into_caller().encode(),
      RuntimeOrigin::from(pallet_xcm::Origin::Xcm(location))
        .into_caller()
        .encode()
    );
  }

  #[test]
  fn test_safe_call_filter_now_denies_representative_runtime_calls() {
    let calls = [
      RuntimeCall::System(frame_system::Call::remark { remark: Vec::new() }),
      RuntimeCall::Staking(pallet_staking::Call::register_staking_asset { asset_id: 1 }),
      RuntimeCall::XcmpQueue(cumulus_pallet_xcmp_queue::Call::suspend_xcm_execution {}),
      RuntimeCall::System(frame_system::Call::set_storage {
        items: vec![(vec![0xfe; 713], vec![7])],
      }),
      RuntimeCall::Governance(pallet_governance::Call::cast_vote {
        domain: 101,
        item_id: 110,
        vote: pallet_governance::ProposalVoteKind::Veto,
      }),
      RuntimeCall::Governance(pallet_governance::Call::resolve_proposal_from_votes {
        domain: 101,
        item_id: 110,
      }),
      RuntimeCall::Governance(pallet_governance::Call::force_resolve_proposal_from_votes {
        domain: 101,
        item_id: 110,
      }),
      RuntimeCall::Governance(pallet_governance::Call::reject_proposal {
        domain: 101,
        item_id: 110,
      }),
    ];
    for call in calls {
      assert!(
        !<<XcmConfig as xcm_executor::Config>::SafeCallFilter as Contains<RuntimeCall>>::contains(
          &call
        )
      );
    }
  }

  #[test]
  fn test_barrier_allows_paid_execution_from_sibling() {
    let sibling_origin = Location::new(1, [Parachain(2000)]);
    let max_weight = Weight::from_parts(10, 10);
    let mut message = Xcm::<RuntimeCall>(vec![
      WithdrawAsset((Parent, 100).into()),
      BuyExecution {
        fees: (Parent, 100).into(),
        weight_limit: Limited(max_weight),
      },
    ]);
    let mut properties = Properties {
      weight_credit: Weight::zero(),
      message_id: None,
    };
    assert!(
      Barrier::should_execute(
        &sibling_origin,
        message.inner_mut(),
        max_weight,
        &mut properties,
      )
      .is_ok()
    );
  }

  #[test]
  fn test_barrier_allows_explicit_unpaid_execution_from_parent() {
    let max_weight = Weight::from_parts(10, 10);
    let mut message = Xcm::<RuntimeCall>(vec![
      UnpaidExecution {
        weight_limit: Limited(max_weight),
        check_origin: Some(Location::parent()),
      },
      ClearTopic,
    ]);
    let mut properties = Properties {
      weight_credit: Weight::zero(),
      message_id: None,
    };
    assert!(
      Barrier::should_execute(
        &Location::parent(),
        message.inner_mut(),
        max_weight,
        &mut properties,
      )
      .is_ok()
    );
  }

  #[test]
  fn test_barrier_rejects_explicit_unpaid_execution_from_sibling() {
    let sibling_origin = Location::new(1, [Parachain(2000)]);
    let max_weight = Weight::from_parts(10, 10);
    let mut message = Xcm::<RuntimeCall>(vec![
      UnpaidExecution {
        weight_limit: Limited(max_weight),
        check_origin: Some(sibling_origin.clone()),
      },
      ClearTopic,
    ]);
    let mut properties = Properties {
      weight_credit: Weight::zero(),
      message_id: None,
    };
    assert!(
      Barrier::should_execute(
        &sibling_origin,
        message.inner_mut(),
        max_weight,
        &mut properties,
      )
      .is_err()
    );
  }

  #[test]
  fn test_barrier_allows_explicit_unpaid_execution_from_parent_executive_plurality() {
    let executive_origin = Location::new(
      1,
      [Plurality {
        id: BodyId::Executive,
        part: BodyPart::Voice,
      }],
    );
    let max_weight = Weight::from_parts(10, 10);
    let mut message = Xcm::<RuntimeCall>(vec![
      UnpaidExecution {
        weight_limit: Limited(max_weight),
        check_origin: Some(executive_origin.clone()),
      },
      ClearTopic,
    ]);
    let mut properties = Properties {
      weight_credit: Weight::zero(),
      message_id: None,
    };
    assert!(
      Barrier::should_execute(
        &executive_origin,
        message.inner_mut(),
        max_weight,
        &mut properties,
      )
      .is_ok()
    );
  }

  #[test]
  fn test_xcmp_queue_controller_rejects_relay_origin_without_root() {
    crate::tests::common::seeded_test_ext().execute_with(|| {
      assert_noop!(
        cumulus_pallet_xcmp_queue::Pallet::<Runtime>::suspend_xcm_execution(RuntimeOrigin::from(
          cumulus_pallet_xcm::Origin::Relay
        ),),
        DispatchError::BadOrigin
      );
    });
  }

  #[test]
  fn test_xcmp_queue_controller_rejects_sibling_origin_without_root() {
    crate::tests::common::seeded_test_ext().execute_with(|| {
      assert_noop!(
        cumulus_pallet_xcmp_queue::Pallet::<Runtime>::suspend_xcm_execution(RuntimeOrigin::from(
          cumulus_pallet_xcm::Origin::SiblingParachain(2000u32.into())
        ),),
        DispatchError::BadOrigin
      );
    });
  }

  #[test]
  fn test_xcmp_queue_controller_rejects_signed_origin_without_root() {
    crate::tests::common::seeded_test_ext().execute_with(|| {
      assert_noop!(
        cumulus_pallet_xcmp_queue::Pallet::<Runtime>::suspend_xcm_execution(RuntimeOrigin::signed(
          AccountId::new([9u8; 32])
        ),),
        DispatchError::BadOrigin
      );
    });
  }

  #[test]
  fn test_xcmp_queue_controller_allows_root_origin() {
    crate::tests::common::seeded_test_ext().execute_with(|| {
      assert!(
        cumulus_pallet_xcmp_queue::Pallet::<Runtime>::suspend_xcm_execution(RuntimeOrigin::root(),)
          .is_ok()
      );
      assert!(
        cumulus_pallet_xcmp_queue::Pallet::<Runtime>::resume_xcm_execution(RuntimeOrigin::root(),)
          .is_ok()
      );
    });
  }
}
