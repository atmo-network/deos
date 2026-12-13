#![cfg_attr(not(feature = "std"), no_std)]

extern crate alloc;

use alloc::vec::Vec;
use codec::{Decode, DecodeWithMemTracking, Encode};
use pallet_deos_actors::{AssetOps, FeeCollector};
use polkadot_sdk::{
  frame_support::{
    PalletId, construct_runtime,
    traits::{
      ConstU8, ConstU32, ConstU64, ConstU128, Currency, ExistenceRequirement, Get, Time,
      fungible::Inspect as NativeInspect, tokens::Provenance,
    },
    weights::Weight,
  },
  frame_system::EnsureRoot,
  sp_runtime::{
    DispatchError, DispatchResult, generic, impl_tx_ext_default,
    traits::{
      BlakeTwo256, DispatchInfoOf, IdentifyAccount, IdentityLookup, Lazy, PostDispatchInfoOf,
      TransactionExtension, Verify,
    },
    transaction_validity::{InvalidTransaction, TransactionValidityError},
  },
};
use scale_info::TypeInfo;

pub type AccountId = u64;
pub type AssetId = u32;
pub type Balance = u128;
pub type BlockNumber = u64;
pub type Header = generic::Header<BlockNumber, BlakeTwo256>;
pub type TxExtension = (
  polkadot_sdk::frame_system::CheckNonZeroSender<Runtime>,
  polkadot_sdk::frame_system::CheckNonce<Runtime>,
  polkadot_sdk::frame_system::CheckWeight<Runtime>,
  NativeIngressExtension,
);
pub type UncheckedExtrinsic =
  generic::UncheckedExtrinsic<AccountId, RuntimeCall, FixtureSignature, TxExtension>;
pub type Block = generic::Block<Header, UncheckedExtrinsic>;

pub const NATIVE_ASSET: AssetId = 0;
pub const ALICE: AccountId = 11;
pub const BOB: AccountId = 22;
pub const FEE_SINK: AccountId = 90;
pub const DEX_SINK: AccountId = 91;
pub const INITIAL_BALANCE: Balance = 10_000_000_000_000;

#[derive(Clone, Debug, Decode, DecodeWithMemTracking, Encode, Eq, PartialEq, TypeInfo)]
pub struct FixtureSigner(pub AccountId);

impl IdentifyAccount for FixtureSigner {
  type AccountId = AccountId;

  fn into_account(self) -> Self::AccountId {
    self.0
  }
}

#[derive(Clone, Debug, Decode, DecodeWithMemTracking, Encode, Eq, PartialEq, TypeInfo)]
pub struct FixtureSignature {
  signer: AccountId,
  payload: Vec<u8>,
}

impl Verify for FixtureSignature {
  type Signer = FixtureSigner;

  fn verify<L: Lazy<[u8]>>(&self, mut message: L, signer: &AccountId) -> bool {
    self.signer == *signer && message.get() == self.payload
  }
}

construct_runtime!(
  pub enum Runtime {
    System: polkadot_sdk::frame_system,
    Balances: polkadot_sdk::pallet_balances,
    Actors: pallet_deos_actors,
  }
);

pub type Executive = polkadot_sdk::frame_executive::Executive<
  Runtime,
  Block,
  polkadot_sdk::frame_system::ChainContext<Runtime>,
  Runtime,
  AllPalletsWithSystem,
>;

impl polkadot_sdk::frame_system::Config for Runtime {
  type BaseCallFilter = polkadot_sdk::frame_support::traits::Everything;
  type BlockWeights = ();
  type BlockLength = ();
  type DbWeight = ();
  type RuntimeOrigin = RuntimeOrigin;
  type RuntimeCall = RuntimeCall;
  type Nonce = u64;
  type Hash = polkadot_sdk::sp_core::H256;
  type Hashing = BlakeTwo256;
  type AccountId = AccountId;
  type Lookup = IdentityLookup<Self::AccountId>;
  type Block = Block;
  type RuntimeEvent = RuntimeEvent;
  type BlockHashCount = ConstU64<250>;
  type Version = ();
  type PalletInfo = PalletInfo;
  type AccountData = polkadot_sdk::pallet_balances::AccountData<Balance>;
  type OnNewAccount = ();
  type OnKilledAccount = ();
  type SystemWeightInfo = ();
  type SS58Prefix = ();
  type OnSetCode = ();
  type MaxConsumers = ConstU32<16>;
  type RuntimeTask = ();
  type ExtensionsWeightInfo = ();
  type SingleBlockMigrations = ();
  type MultiBlockMigrator = ();
  type PreInherents = ();
  type PostInherents = ();
  type PostTransactions = ();
}

impl polkadot_sdk::pallet_balances::Config for Runtime {
  type MaxLocks = ConstU32<16>;
  type MaxReserves = ();
  type ReserveIdentifier = [u8; 8];
  type Balance = Balance;
  type RuntimeEvent = RuntimeEvent;
  type DustRemoval = ();
  type ExistentialDeposit = ConstU128<1>;
  type AccountStore = System;
  type WeightInfo = ();
  type FreezeIdentifier = ();
  type MaxFreezes = ();
  type RuntimeHoldReason = RuntimeHoldReason;
  type RuntimeFreezeReason = RuntimeFreezeReason;
  type DoneSlashHandler = ();
}

pub struct NativeAssetOps;

impl NativeAssetOps {
  fn ensure_native(asset: AssetId) -> Result<(), pallet_deos_actors::TaskFailure> {
    if asset == NATIVE_ASSET {
      Ok(())
    } else {
      Err(pallet_deos_actors::TaskFailure::permanent(
        DispatchError::Other("UnsupportedAsset"),
      ))
    }
  }
}

impl AssetOps<AccountId, AssetId, Balance> for NativeAssetOps {
  fn transfer(
    from: &AccountId,
    to: &AccountId,
    asset: AssetId,
    amount: Balance,
  ) -> Result<(), pallet_deos_actors::TaskFailure> {
    Self::ensure_native(asset)?;
    <Balances as Currency<AccountId>>::transfer(from, to, amount, ExistenceRequirement::AllowDeath)
      .map_err(pallet_deos_actors::TaskFailure::permanent)
  }

  fn burn(
    who: &AccountId,
    asset: AssetId,
    amount: Balance,
  ) -> Result<(), pallet_deos_actors::TaskFailure> {
    Self::ensure_native(asset)?;
    if <Balances as Currency<AccountId>>::free_balance(who) < amount {
      return Err(pallet_deos_actors::TaskFailure::permanent(
        DispatchError::Other("InsufficientBalance"),
      ));
    }
    let (_, remainder) = <Balances as Currency<AccountId>>::slash(who, amount);
    if remainder == 0 {
      Ok(())
    } else {
      Err(pallet_deos_actors::TaskFailure::permanent(
        DispatchError::Other("InsufficientBalance"),
      ))
    }
  }

  fn mint(
    to: &AccountId,
    asset: AssetId,
    amount: Balance,
  ) -> Result<(), pallet_deos_actors::TaskFailure> {
    Self::ensure_native(asset)?;
    let _ = <Balances as Currency<AccountId>>::deposit_creating(to, amount);
    Ok(())
  }

  fn balance(who: &AccountId, asset: AssetId) -> Balance {
    if asset == NATIVE_ASSET {
      <Balances as Currency<AccountId>>::free_balance(who)
    } else {
      0
    }
  }

  fn total_balance(who: &AccountId, asset: AssetId) -> Balance {
    if asset == NATIVE_ASSET {
      <Balances as NativeInspect<AccountId>>::total_balance(who)
    } else {
      0
    }
  }

  fn minimum_balance(asset: AssetId) -> Balance {
    if asset == NATIVE_ASSET { 1 } else { 0 }
  }

  fn preflight_transfer(
    from: &AccountId,
    to: &AccountId,
    asset: AssetId,
    amount: Balance,
  ) -> Result<(), pallet_deos_actors::TaskFailure> {
    Self::ensure_native(asset)?;
    <Balances as NativeInspect<AccountId>>::can_withdraw(from, amount)
      .into_result(false)
      .map_err(pallet_deos_actors::TaskFailure::permanent)?;
    <Balances as NativeInspect<AccountId>>::can_deposit(to, amount, Provenance::Extant)
      .into_result()
      .map_err(pallet_deos_actors::TaskFailure::permanent)
  }
}

/// Runtime-local direct ingress adapter for native value transfers.
///
/// Preflight, value movement, and Actors notification share one storage transaction so callers never
/// observe funding without its signal or a signal without its funding.
pub fn transfer_and_notify_actor(
  actor_id: pallet_deos_actors::ActorId,
  source: &AccountId,
  asset: AssetId,
  amount: Balance,
) -> polkadot_sdk::frame_support::dispatch::DispatchResult {
  let actor = Actors::active_actor_state(actor_id)
    .ok_or(pallet_deos_actors::Error::<Runtime>::ActorNotFound)?;
  let provenance = pallet_deos_actors::FundingProvenance::Signed;
  Actors::preflight_funding_event(actor_id, asset, amount, Some(source), Some(&provenance))?;
  polkadot_sdk::frame_support::storage::with_transaction(|| {
    let result = NativeAssetOps::transfer(source, &actor.identity.sovereign_account, asset, amount)
      .and_then(|()| {
        Actors::notify_address_event(actor_id, asset, amount, source)
          .map_err(pallet_deos_actors::TaskFailure::permanent)
      });
    match result {
      Ok(()) => polkadot_sdk::frame_support::storage::TransactionOutcome::Commit(Ok(())),
      Err(failure) => {
        polkadot_sdk::frame_support::storage::TransactionOutcome::Rollback(Err(failure.error))
      }
    }
  })
}

#[cfg(feature = "dex-fixture")]
pub struct FixedRateDex;

#[cfg(feature = "dex-fixture")]
impl pallet_deos_actors::DexOps<AccountId, AssetId, Balance> for FixedRateDex {
  fn swap_exact_in(
    context: pallet_deos_actors::ExecutionContext<'_, AccountId>,
    asset_in: AssetId,
    asset_out: AssetId,
    amount_in: Balance,
    _: polkadot_sdk::sp_runtime::Perbill,
  ) -> Result<pallet_deos_actors::DexSwapOutcome<Balance>, pallet_deos_actors::TaskFailure> {
    let who = context.actor;
    if asset_in != NATIVE_ASSET || asset_out != 2 {
      return Err(pallet_deos_actors::TaskFailure::permanent(
        DispatchError::Other("UnsupportedPair"),
      ));
    }
    if polkadot_sdk::frame_system::Pallet::<Runtime>::block_number() <= 2 {
      return Err(pallet_deos_actors::TaskFailure::temporary(
        DispatchError::Other("TemporaryExactInFailure"),
      ));
    }
    NativeAssetOps::transfer(who, &DEX_SINK, asset_in, amount_in)?;
    Ok(pallet_deos_actors::DexSwapOutcome {
      total_amount_in: amount_in,
      recipient_amount_out: amount_in,
    })
  }

  fn swap_exact_out(
    context: pallet_deos_actors::ExecutionContext<'_, AccountId>,
    asset_in: AssetId,
    asset_out: AssetId,
    amount_out: Balance,
    max_amount_in: Balance,
    _: polkadot_sdk::sp_runtime::Perbill,
  ) -> Result<pallet_deos_actors::DexSwapOutcome<Balance>, pallet_deos_actors::TaskFailure> {
    let who = context.actor;
    if asset_in != NATIVE_ASSET || asset_out != 1 {
      return Err(pallet_deos_actors::TaskFailure::permanent(
        DispatchError::Other("UnsupportedPair"),
      ));
    }
    let amount_in = amount_out;
    if amount_in > max_amount_in {
      return Err(pallet_deos_actors::TaskFailure::permanent(
        DispatchError::Other("MaximumInputExceeded"),
      ));
    }
    NativeAssetOps::transfer(who, &DEX_SINK, asset_in, amount_in)?;
    Ok(pallet_deos_actors::DexSwapOutcome {
      total_amount_in: amount_in,
      recipient_amount_out: amount_out,
    })
  }
}

#[cfg(feature = "dex-fixture")]
type RuntimeDexOps = FixedRateDex;
#[cfg(not(feature = "dex-fixture"))]
type RuntimeDexOps = ();

#[derive(Clone, Debug, Decode, DecodeWithMemTracking, Encode, Eq, PartialEq, TypeInfo)]
pub struct NativeIngressExtension;

#[derive(Clone, Debug, Decode, DecodeWithMemTracking, Encode, Eq, PartialEq, TypeInfo)]
pub struct NativeIngressPre {
  actor_id: pallet_deos_actors::ActorId,
  source: AccountId,
  amount: Balance,
}

impl TransactionExtension<RuntimeCall> for NativeIngressExtension {
  const IDENTIFIER: &'static str = "IndependentNativeIngress";
  type Implicit = ();
  type Val = ();
  type Pre = Option<NativeIngressPre>;

  fn weight(&self, call: &RuntimeCall) -> Weight {
    if matches!(
      call,
      RuntimeCall::Balances(polkadot_sdk::pallet_balances::Call::transfer_allow_death { .. })
    ) {
      <<Runtime as pallet_deos_actors::Config>::WeightInfo as pallet_deos_actors::WeightInfo>::transaction_extension_ingress_notify()
    } else {
      Weight::zero()
    }
  }

  fn prepare(
    self,
    _val: Self::Val,
    origin: &<RuntimeCall as polkadot_sdk::sp_runtime::traits::Dispatchable>::RuntimeOrigin,
    call: &RuntimeCall,
    _info: &DispatchInfoOf<RuntimeCall>,
    _len: usize,
  ) -> Result<Self::Pre, TransactionValidityError> {
    let RuntimeCall::Balances(polkadot_sdk::pallet_balances::Call::transfer_allow_death {
      dest,
      value,
    }) = call
    else {
      return Ok(None);
    };
    let source = polkadot_sdk::frame_system::ensure_signed(origin.clone())
      .map_err(|_| TransactionValidityError::from(InvalidTransaction::BadSigner))?;
    let Some(actor_id) = Actors::sovereign_index(dest) else {
      return Ok(None);
    };
    let provenance = pallet_deos_actors::FundingProvenance::Signed;
    Actors::preflight_funding_event(
      actor_id,
      NATIVE_ASSET,
      *value,
      Some(&source),
      Some(&provenance),
    )
    .map_err(|_| TransactionValidityError::from(InvalidTransaction::Custom(40)))?;
    Ok(Some(NativeIngressPre {
      actor_id,
      source,
      amount: *value,
    }))
  }

  fn post_dispatch_details(
    pre: Self::Pre,
    _info: &DispatchInfoOf<RuntimeCall>,
    _post_info: &PostDispatchInfoOf<RuntimeCall>,
    _len: usize,
    result: &DispatchResult,
  ) -> Result<Weight, TransactionValidityError> {
    if result.is_err() {
      return Ok(Weight::zero());
    }
    if let Some(pre) = pre {
      Actors::notify_address_event(pre.actor_id, NATIVE_ASSET, pre.amount, &pre.source)
        .map_err(|_| TransactionValidityError::from(InvalidTransaction::Custom(40)))?;
    }
    Ok(Weight::zero())
  }

  impl_tx_ext_default!(RuntimeCall; validate);
}

pub struct NativeFeeCollector;

impl FeeCollector<AccountId, AssetId, Balance> for NativeFeeCollector {
  fn collect_fee(
    payer: &AccountId,
    fee_sink: &AccountId,
    native_asset: AssetId,
    amount: Balance,
  ) -> polkadot_sdk::frame_support::dispatch::DispatchResult {
    NativeAssetOps::transfer(payer, fee_sink, native_asset, amount).map_err(|failure| failure.error)
  }
}

pub struct ActorsPalletId;
impl Get<PalletId> for ActorsPalletId {
  fn get() -> PalletId {
    PalletId(*b"aaindep0")
  }
}

pub struct RuntimeSovereignAccountDeriver;
impl pallet_deos_actors::SovereignAccountDeriver<AccountId> for RuntimeSovereignAccountDeriver {
  fn user(pallet_id: PalletId, owner: &AccountId, owner_slot: u8) -> AccountId {
    let seed =
      polkadot_sdk::sp_io::hashing::blake2_256(&(pallet_id, b"user", owner, owner_slot).encode());
    u64::from_le_bytes([
      seed[0], seed[1], seed[2], seed[3], seed[4], seed[5], seed[6], seed[7],
    ])
  }

  fn system(pallet_id: PalletId, actor_id: pallet_deos_actors::ActorId) -> AccountId {
    let seed = polkadot_sdk::sp_io::hashing::blake2_256(&(pallet_id, b"system", actor_id).encode());
    u64::from_le_bytes([
      seed[0], seed[1], seed[2], seed[3], seed[4], seed[5], seed[6], seed[7],
    ])
  }
}

/// Fixture worker budgets retain bounded reference-style ratios. The independent
/// embedding behavior fixture uses an explicit finite high-ceiling idle reserve
/// so generated production Weight growth cannot silently turn portability tests
/// into an unrelated throughput gate.
pub struct WakeupWeightLimit;
impl Get<Weight> for WakeupWeightLimit {
  fn get() -> Weight {
    let max_block = <() as polkadot_sdk::frame_support::traits::Get<
      polkadot_sdk::frame_system::limits::BlockWeights,
    >>::get()
    .max_block;
    polkadot_sdk::sp_runtime::Perbill::from_percent(20) * max_block
  }
}

pub struct ActorOnIdleReserve;
impl Get<Weight> for ActorOnIdleReserve {
  fn get() -> Weight {
    Weight::from_parts(2_000_000_000_000_000_000, 5_000_000_000_000_000_000)
  }
}

pub struct LinearWeightToFee;
impl polkadot_sdk::sp_weights::WeightToFee for LinearWeightToFee {
  type Balance = Balance;

  fn weight_to_fee(weight: &Weight) -> Self::Balance {
    Balance::from(weight.ref_time())
  }
}

pub struct FeeSink;
impl Get<AccountId> for FeeSink {
  fn get() -> AccountId {
    FEE_SINK
  }
}

#[cfg(feature = "runtime-benchmarks")]
pub struct FixtureBenchmarkHelper;

#[cfg(feature = "runtime-benchmarks")]
impl pallet_deos_actors::BenchmarkHelper<AccountId, AssetId, Balance, u32>
  for FixtureBenchmarkHelper
{
  fn setup_add_liquidity(
    _: &AccountId,
  ) -> Result<(AssetId, AssetId, Balance, Balance), DispatchError> {
    Err(DispatchError::Other("BenchmarkCapabilityUnsupported"))
  }

  fn setup_donate_liquidity(
    _: &AccountId,
  ) -> Result<(AssetId, AssetId, Balance, Balance, Balance), DispatchError> {
    Err(DispatchError::Other("BenchmarkCapabilityUnsupported"))
  }

  fn setup_remove_liquidity(
    _: &AccountId,
  ) -> Result<(AssetId, AssetId, AssetId, Balance), DispatchError> {
    Err(DispatchError::Other("BenchmarkCapabilityUnsupported"))
  }

  fn setup_stake(_: &AccountId) -> Result<(AssetId, Balance), DispatchError> {
    Err(DispatchError::Other("BenchmarkCapabilityUnsupported"))
  }

  fn setup_unstake(_: &AccountId) -> Result<(AssetId, Balance), DispatchError> {
    Err(DispatchError::Other("BenchmarkCapabilityUnsupported"))
  }

  fn setup_swap_exact_in(_: &AccountId) -> Result<(AssetId, AssetId, Balance), DispatchError> {
    Err(DispatchError::Other("BenchmarkCapabilityUnsupported"))
  }

  fn setup_swap_exact_out(
    _: &AccountId,
  ) -> Result<(AssetId, AssetId, Balance, Balance), DispatchError> {
    Err(DispatchError::Other("BenchmarkCapabilityUnsupported"))
  }

  fn funding_assets(max: u32) -> Vec<AssetId> {
    if max == 0 {
      Vec::new()
    } else {
      alloc::vec![NATIVE_ASSET]
    }
  }

  fn setup_predicate_assets(_: &AccountId, max: u32) -> Result<Vec<AssetId>, DispatchError> {
    Ok((0..max).map(|_| NATIVE_ASSET).collect())
  }

  fn setup_observation_feeds(max: u32) -> Result<Vec<u32>, DispatchError> {
    Ok((1..=max).collect())
  }

  fn setup_address_event_ingress(
    _: &AccountId,
    _: &AccountId,
    _: Balance,
  ) -> polkadot_sdk::frame_support::dispatch::DispatchResult {
    Err(DispatchError::Other("BenchmarkIngressUnsupported"))
  }

  fn run_address_event_ingress(_: &AccountId, _: &AccountId, _: Balance) -> bool {
    false
  }

  fn setup_xcm_asset_deposit() -> polkadot_sdk::frame_support::dispatch::DispatchResult {
    Err(DispatchError::Other("BenchmarkIngressUnsupported"))
  }

  fn run_xcm_asset_deposit(
    _: &AccountId,
    _: &AccountId,
    _: Balance,
  ) -> polkadot_sdk::frame_support::dispatch::DispatchResult {
    Err(DispatchError::Other("BenchmarkIngressUnsupported"))
  }

  type MaximumContextInherent = ();
  fn prepare_maximum_context_inherent() {}
  fn execute_maximum_context_inherent(_: ()) -> DispatchResult {
    Err(DispatchError::Other("BenchmarkContextUnsupported"))
  }
  fn verify_maximum_context_inherent() {}
  fn prepare_maximum_xcm_version_discovery() {}
  fn execute_maximum_xcm_version_discovery() {}
  fn verify_maximum_xcm_version_discovery() {}
  fn prepare_block_resource_meter_extension() {}
  fn execute_block_resource_meter_extension() {}
  fn verify_block_resource_meter_extension() {}
}

pub struct RuntimeTime;

impl Time for RuntimeTime {
  type Moment = u64;

  fn now() -> Self::Moment {
    System::block_number().saturating_mul(500)
  }
}

pub struct FixtureStepControlWeight;
impl pallet_deos_actors::StepControlWeightProvider<pallet_deos_actors::StepOf<Runtime>>
  for FixtureStepControlWeight
{
  fn production_weight_identity() -> Option<[u8; 32]> {
    Some([1; 32])
  }

  fn maximum_control_weight(
    _: pallet_deos_actors::StepControlWeightContext,
    _: &pallet_deos_actors::StepOf<Runtime>,
  ) -> Option<Weight> {
    Some(Weight::from_parts(100_000_000, 100_000))
  }

  fn actual_control_weight(
    _: pallet_deos_actors::StepControlWeightContext,
    _: &pallet_deos_actors::StepOf<Runtime>,
    maximum: Weight,
    _: pallet_deos_actors::StepControlExecution,
  ) -> Option<Weight> {
    Some(maximum)
  }
}

pub struct FixtureTaskEffectWeight;
impl pallet_deos_actors::TaskEffectWeightProvider<pallet_deos_actors::TaskOf<Runtime>>
  for FixtureTaskEffectWeight
{
  fn production_weight_identity() -> Option<[u8; 32]> {
    Some([2; 32])
  }

  fn maximum_effect_weight(_: &pallet_deos_actors::TaskOf<Runtime>) -> Option<Weight> {
    Some(Weight::from_parts(100_000_000, 100_000))
  }

  fn actual_effect_weight(
    _: &pallet_deos_actors::TaskOf<Runtime>,
    execution: pallet_deos_actors::TaskEffectExecution,
  ) -> Option<Weight> {
    Some(match execution {
      pallet_deos_actors::TaskEffectExecution::NotInvoked => Weight::zero(),
      pallet_deos_actors::TaskEffectExecution::Invoked => Weight::from_parts(100_000_000, 100_000),
    })
  }
}

pub struct FixtureAdmissionCertificateAuthority;
impl pallet_deos_actors::AdmissionCertificateAuthorityProvider
  for FixtureAdmissionCertificateAuthority
{
  fn user_identity_capacity(
    authority: pallet_deos_actors::AdmissionCertificateAuthority,
  ) -> Option<u32> {
    // This external-consumer fixture declares native model capacity, not production qualification.
    (Self::current() == Some(authority))
      .then_some(<<Runtime as pallet_deos_actors::Config>::MaxActorIdentities as polkadot_sdk::frame_support::traits::Get<u32>>::get())
  }

  fn current() -> Option<pallet_deos_actors::AdmissionCertificateAuthority> {
    Some(pallet_deos_actors::AdmissionCertificateAuthority {
      runtime_actor_semantics_version: 1,
      production_weight_identity:
        pallet_deos_actors::AdmissionCertificateAuthority::compose_production_weight_identity(
          [1; 32], [2; 32],
        ),
      body_geometry_version: 1,
      configured_bounds_commitment: [3; 32],
      maximum_lifecycle_weight: Weight::from_parts(500_000_000, 500_000),
    })
  }
}

pub struct EmbeddingBlockResourceBudget;
impl Get<pallet_deos_actors::BlockResourceBudget> for EmbeddingBlockResourceBudget {
  fn get() -> pallet_deos_actors::BlockResourceBudget {
    pallet_deos_actors::BlockResourceBudget::new(
      Weight::from_parts(1_000_000_000_000_000_000, 1_000_000_000_000),
      Weight::zero(),
    )
    .unwrap_or_else(|_| pallet_deos_actors::BlockResourceBudget::fail_closed(Weight::zero()))
  }
}

impl pallet_deos_actors::BlockResourceBudgetProvider<BlockNumber> for EmbeddingBlockResourceBudget {}

impl pallet_deos_actors::Config for Runtime {
  type AssetId = AssetId;
  type Balance = Balance;
  type FeeNativeAssetId = ConstU32<NATIVE_ASSET>;
  type AssetOps = NativeAssetOps;
  type AdmissionCertificateAuthority = FixtureAdmissionCertificateAuthority;
  type StepControlWeight = FixtureStepControlWeight;
  type PipelineControlWeight = ();
  type TaskEffectWeight = FixtureTaskEffectWeight;
  type ObservationFeedId = u32;
  type ObservationProvider = ();
  type FundingAuthority = ();
  type SovereignAccountDeriver = RuntimeSovereignAccountDeriver;
  type SovereignAccountPolicy = ();
  type DexOps = RuntimeDexOps;
  type StakingOps = ();
  type LiquidityOps = ();
  type Time = RuntimeTime;
  type CadenceTickMillis = ConstU64<500>;
  type MinWindowLength = ConstU64<2>;
  type PalletId = ActorsPalletId;
  type SystemOrigin = EnsureRoot<AccountId>;
  type GlobalBreakerOrigin = EnsureRoot<AccountId>;
  type MaxParkedBalanceWatches = ConstU32<1>;
  type MaxContractSteps = ConstU32<8>;
  type MaxBehaviorClauses = ConstU32<4>;
  type MaxBehaviorAtomsPerClause = ConstU32<4>;
  type MaxFundingTrackedAssets = ConstU32<4>;
  type MaxPreconditionClauses = ConstU32<2>;
  type MaxPredicatesPerClause = ConstU32<2>;
  type MaxPredicatesPerStep = ConstU32<2>;
  type MaxOwnerSlots = ConstU8<2>;
  type MaxExecutionsPerBlock = ConstU32<16>;
  type MaxQueueLength = ConstU32<128>;
  type QueuePageSize = ConstU32<8>;
  type WakeupPageSize = ConstU32<8>;
  type MaxQueueEntriesScannedPerBlock = ConstU32<128>;
  type WakeupWeightLimit = WakeupWeightLimit;
  type MaxWakeupsPerBlock = ConstU32<16>;
  type MaxSweepBatch = ConstU32<4>;
  type MaxWhitelistSize = ConstU32<4>;
  type TargetBlockTime = ConstU64<315_576>;
  type MaxExecutionDelayBlocks = ConstU64<1_000>;
  type MaxTemporalDelayTicks = ConstU64<631_152_000>;
  type MaxIdleStarvationBlocks = ConstU32<3>;
  type ActorOnIdleReserve = ActorOnIdleReserve;
  type MaxAutoCloseNonceHorizon = ConstU64<1_000>;
  type MaxActiveActors = ConstU32<64>;
  type MaxActorIdentities = ConstU32<96>;
  type MaxSystemSovereigns = ConstU32<96>;
  type ActorCreationFee = ConstU128<100>;
  type RuntimeHoldReason = RuntimeHoldReason;
  type StateHoldCurrency = Balances;
  type ActorStateHoldBase = ConstU128<1>;
  type ActorStateHoldPerByte = ConstU128<1>;
  type WeightToFee = LinearWeightToFee;
  type FeeSink = FeeSink;
  type FeeCollector = NativeFeeCollector;
  type FinancialWaitBacking = ();
  type DeclarativeLifecycleGate = ();
  type MaxConsecutiveFailures = ConstU32<2>;
  type MaxRetryAttempts = ConstU32<10>;
  type MinUserBalance = ConstU128<10>;
  type WeightInfo = pallet_deos_actors::weights::SubstrateWeight<Runtime>;
  type BlockResourceBudget = EmbeddingBlockResourceBudget;
  type PrepassContext = ();
  type GenesisSystemActors = ();
  type SystemActorContractValidator = ();
  #[cfg(feature = "runtime-benchmarks")]
  type BenchmarkHelper = FixtureBenchmarkHelper;
}

#[cfg(feature = "std")]
use polkadot_sdk::sp_runtime::BuildStorage;

#[cfg(feature = "std")]
pub fn new_test_ext() -> polkadot_sdk::sp_io::TestExternalities {
  let mut storage = polkadot_sdk::frame_system::GenesisConfig::<Runtime>::default()
    .build_storage()
    .expect("system genesis builds");
  polkadot_sdk::pallet_balances::GenesisConfig::<Runtime> {
    balances: alloc::vec![
      (ALICE, INITIAL_BALANCE),
      (BOB, INITIAL_BALANCE),
      (FEE_SINK, 1),
      (DEX_SINK, 1),
    ],
    dev_accounts: None,
  }
  .assimilate_storage(&mut storage)
  .expect("balance genesis assimilates");
  pallet_deos_actors::GenesisConfig::<Runtime> {
    user_creation_enabled: true,
    ..Default::default()
  }
  .assimilate_storage(&mut storage)
  .expect("Actors genesis assimilates");
  polkadot_sdk::sp_io::TestExternalities::new(storage)
}

#[cfg(test)]
mod tests {
  use super::*;
  use polkadot_sdk::frame_support::{
    BoundedVec, assert_noop, assert_ok,
    traits::{Currency, GetStorageVersion, Hooks, StorageVersion},
  };
  use polkadot_sdk::sp_runtime::Perbill;

  #[test]
  fn observation_boundary_is_independently_fail_closed() {
    assert_eq!(
      <() as pallet_deos_actors::ObservationProvider<u32, BlockNumber>>::current(&7),
      pallet_deos_actors::CanonicalObservationState::Unavailable
    );
    assert_eq!(
      <() as pallet_deos_actors::ObservationProvider<u32, BlockNumber>>::observe(&7, 1, 10),
      pallet_deos_actors::ScalarObservationState::Unavailable
    );
  }

  fn signed_extrinsic(signer: AccountId, nonce: u64, call: RuntimeCall) -> UncheckedExtrinsic {
    let tx_ext = (
      polkadot_sdk::frame_system::CheckNonZeroSender::<Runtime>::new(),
      polkadot_sdk::frame_system::CheckNonce::<Runtime>::from(nonce),
      polkadot_sdk::frame_system::CheckWeight::<Runtime>::new(),
      NativeIngressExtension,
    );
    let payload = generic::SignedPayload::new(call.clone(), tx_ext.clone())
      .expect("fixture signed payload encodes");
    let signature = payload.using_encoded(|encoded| FixtureSignature {
      signer,
      payload: encoded.to_vec(),
    });
    UncheckedExtrinsic::new_signed(call, signer, signature, tx_ext)
  }

  fn service_actor_idle(block: BlockNumber) {
    if pallet_deos_actors::CurrentBlockResourceState::<Runtime>::get().is_none_or(|state| {
      state.block_number() != block
        || state.phase() == pallet_deos_actors::BlockResourcePhase::ContextIncomplete
    }) {
      assert_ok!(Actors::actor_prepass(RuntimeOrigin::none()));
    }
    Actors::on_idle(block, Weight::MAX);
  }

  fn run_until_not_running(actor_id: pallet_deos_actors::ActorId) {
    let mut block = System::block_number();
    service_actor_idle(block);
    for _ in 1..16 {
      if Actors::actor_hot(actor_id).is_none_or(|hot| {
        !hot.pending_signal && hot.cycle_state != pallet_deos_actors::CycleState::Running
      }) {
        break;
      }
      block = block.checked_add(1).expect("fixture block advances");
      System::set_block_number(block);
      Actors::on_initialize(block);
      service_actor_idle(block);
    }
  }

  fn contract_steps(
    task: pallet_deos_actors::TaskOf<Runtime>,
  ) -> pallet_deos_actors::ContractSteps<Runtime> {
    BoundedVec::try_from(alloc::vec![pallet_deos_actors::StepOf::<Runtime> {
      precondition: None,
      task,
      on_error: pallet_deos_actors::StepErrorPolicy::AbortCycle,
    }])
    .expect("one-step plan fits")
  }

  fn all_precondition(
    predicates: alloc::vec::Vec<pallet_deos_actors::Predicate<u32, Balance, u32, u32>>,
  ) -> Option<pallet_deos_actors::PreconditionOf<Runtime>> {
    let clause = BoundedVec::try_from(predicates).expect("predicates fit");
    Some(pallet_deos_actors::Precondition {
      clauses: BoundedVec::try_from(alloc::vec![clause]).expect("clause fits"),
    })
  }

  fn any_precondition(
    predicates: alloc::vec::Vec<pallet_deos_actors::Predicate<u32, Balance, u32, u32>>,
  ) -> Option<pallet_deos_actors::PreconditionOf<Runtime>> {
    let clauses = predicates
      .into_iter()
      .map(|predicate| BoundedVec::try_from(alloc::vec![predicate]).expect("predicate fits"))
      .collect::<alloc::vec::Vec<_>>();
    Some(pallet_deos_actors::Precondition {
      clauses: BoundedVec::try_from(clauses).expect("clauses fit"),
    })
  }

  /// Spec 7.1 prefunding requirement: `MinUserBalance + attempt fee envelope`.
  fn user_prefunding_requirement(plan: &pallet_deos_actors::ContractSteps<Runtime>) -> Balance {
    Actors::user_pipeline_machine_capacity_requirement(plan)
      .expect("fixture plan has a checked opening-Step fee")
  }

  fn lowest_free_owner_slot(owner: AccountId) -> u8 {
    let bitmap = pallet_deos_actors::OwnerSlotBitmaps::<Runtime>::get(owner);
    let max_slots: u8 = <Runtime as pallet_deos_actors::Config>::MaxOwnerSlots::get();
    for (byte_index, byte) in bitmap.into_iter().enumerate() {
      let first_slot = byte_index * 8;
      if first_slot >= max_slots as usize {
        break;
      }
      let remaining = (max_slots as usize).saturating_sub(first_slot);
      let valid_bits = if remaining >= 8 {
        u8::MAX
      } else {
        (1u8 << remaining) - 1
      };
      let free_bits = !byte & valid_bits;
      if free_bits != 0 {
        return (first_slot + free_bits.trailing_zeros() as usize) as u8;
      }
    }
    panic!("fixture owner has no free User owner slot");
  }

  /// Pre-funds the next automatically allocated User slot so Active creation or
  /// activation admits under the fixture's spec 7.1 prefunding requirement.
  fn prefund_user_sovereign(
    owner: AccountId,
    slot: u8,
    plan: &pallet_deos_actors::ContractSteps<Runtime>,
  ) {
    let sovereign = Actors::sovereign_account_id(&owner, slot);
    let _ = <Balances as Currency<AccountId>>::deposit_creating(
      &sovereign,
      user_prefunding_requirement(plan),
    );
  }

  fn prefund_active_user_creation(
    owner: AccountId,
    plan: &pallet_deos_actors::ContractSteps<Runtime>,
  ) {
    let slot = lowest_free_owner_slot(owner);
    prefund_user_sovereign(owner, slot, plan);
  }

  fn prefund_active_contract(
    owner: AccountId,
    contract: &pallet_deos_actors::ActorContractOf<Runtime>,
  ) {
    prefund_active_user_creation(owner, &contract.steps);
  }

  fn contract_with_task(
    trigger: pallet_deos_actors::TriggerOf<Runtime>,
    task: pallet_deos_actors::TaskOf<Runtime>,
  ) -> pallet_deos_actors::ActorContractOf<Runtime> {
    let plan = contract_steps(task);
    pallet_deos_actors::ActorContract {
      trigger,
      cooldown_blocks: 0,
      window: None,
      steps: plan,
      on_unfunded: pallet_deos_actors::OnUnfunded::Close,
      close_when: None,
      parked_balance_activation: None,
      funding: pallet_deos_actors::FundingSourcePolicy::AnyVerifiedIngress,
      auto_close_at_cycle_nonce: None,
    }
  }

  fn transfer_contract(
    trigger: pallet_deos_actors::TriggerOf<Runtime>,
    amount: Balance,
  ) -> pallet_deos_actors::ActorContractOf<Runtime> {
    contract_with_task(
      trigger,
      pallet_deos_actors::Task::Transfer {
        to: BOB,
        asset: NATIVE_ASSET,
        amount: pallet_deos_actors::AmountResolution::Fixed(amount),
      },
    )
  }

  fn step(
    task: pallet_deos_actors::TaskOf<Runtime>,
    on_error: pallet_deos_actors::StepErrorPolicy,
  ) -> pallet_deos_actors::StepOf<Runtime> {
    pallet_deos_actors::Step {
      precondition: None,
      task,
      on_error,
    }
  }

  fn active_contract(
    trigger: pallet_deos_actors::TriggerOf<Runtime>,
    cooldown_blocks: u32,
    steps: Vec<pallet_deos_actors::StepOf<Runtime>>,
  ) -> pallet_deos_actors::ActorContractOf<Runtime> {
    pallet_deos_actors::ActorContract {
      trigger,
      cooldown_blocks,
      window: None,
      steps: BoundedVec::try_from(steps).expect("fixture plan fits"),
      on_unfunded: pallet_deos_actors::OnUnfunded::Close,
      close_when: None,
      parked_balance_activation: None,
      funding: pallet_deos_actors::FundingSourcePolicy::AnyVerifiedIngress,
      auto_close_at_cycle_nonce: None,
    }
  }

  #[cfg(feature = "dex-fixture")]
  fn temporary_swap_step() -> pallet_deos_actors::StepOf<Runtime> {
    step(
      pallet_deos_actors::Task::SwapIn {
        asset_in: NATIVE_ASSET,
        amount_in: pallet_deos_actors::AmountResolution::Fixed(10),
        asset_out: 2,
        slippage_tolerance: Perbill::zero(),
      },
      pallet_deos_actors::StepErrorPolicy::RetryLater { max_attempts: 3 },
    )
  }

  #[test]
  fn independent_runtime_storage_population_bounds_follow_host_capacities() {
    use polkadot_sdk::frame_support::traits::StorageInfoTrait;
    let metadata = Actors::storage_info();
    for (name, expected) in [
      ("ActorIdentities", 96),
      ("ActorSemanticStates", 96),
      ("ActorStateHolds", 96),
      ("OwnerSlotBitmaps", 96),
      ("SovereignIndex", 96),
      ("ActorContractHead", 64),
      ("ActorBehaviorPolicies", 64),
      ("ActorBehaviorMonitors", 64),
      ("ActorFinancialWaits", 64),
      ("ActorRunState", 64),
      ("ActorProcesses", 64),
      ("ServiceNodes", 64),
      ("ActorContractTailChunk", 128),
      ("BalanceDependencySources", 64),
      ("DependencySourceBalances", 64),
      ("DependencyRevisions", 64),
      ("DependencyScanSourceNodes", 64),
      ("DependencyRegistrationHeaders", 64),
      ("DependencyRegistrationPages", 64),
      ("DependencyRegistrationPositions", 64),
      ("DependencyRegistrations", 64),
      ("DependencyRegistrationFreePositions", 1_984),
      ("DependencyRegistrationFreeIndices", 1_984),
    ] {
      let info = metadata
        .iter() // deos-bypass: bounded-iter: Test-only fixed FRAME declarations, no chain-state scan.
        .find(|info| info.storage_name == name.as_bytes())
        .expect("host metadata retains canonical storage");
      assert_eq!(info.max_values, Some(expected), "{name}");
    }
  }

  #[test]
  fn independent_runtime_metadata_exposes_canonical_actor_storage() {
    let encoded = Runtime::metadata().encode();
    for expected in [
      b"Actors".as_slice(),
      b"ActorIdentities".as_slice(),
      b"ActorControlLocators".as_slice(),
      b"ActorUnsignaledControlCells".as_slice(),
      b"ActorContract".as_slice(),
      b"ActorRunState".as_slice(),
      b"ActorReadyFrameChunks".as_slice(),
      b"ActorReadyHead".as_slice(),
      b"ActorReadyTail".as_slice(),
      b"ActorReadyOccupancy".as_slice(),
      b"ActorWaitingFrameChunks".as_slice(),
      b"ActorWaitingHeads".as_slice(),
      b"ActorWaitingTails".as_slice(),
      b"ActorWaitingOccupancies".as_slice(),
      b"ActorWaitingCursorIndices".as_slice(),
      b"WakeupCursorPages".as_slice(),
      b"WakeupCursorLen".as_slice(),
      b"Precondition".as_slice(),
      b"precondition".as_slice(),
      b"All".as_slice(),
      b"Any".as_slice(),
      b"StopCycle".as_slice(),
      b"EmptyPrecondition".as_slice(),
    ] {
      assert!(
        encoded
          .windows(expected.len())
          .any(|window| window == expected),
        "metadata omits {}",
        core::str::from_utf8(expected).expect("fixture metadata names are UTF-8")
      );
    }
  }

  #[test]
  fn precondition_scale_round_trip_preserves_optional_canonical_dnf() {
    let atom = pallet_deos_actors::Predicate::BlockNumberAbove { threshold: 0 };
    let values: alloc::vec::Vec<Option<pallet_deos_actors::PreconditionOf<Runtime>>> =
      alloc::vec![None, all_precondition(alloc::vec![atom])];
    let encoded = alloc::vec![values[0].encode(), values[1].encode()];
    assert_eq!([encoded[0][0], encoded[1][0]], [0, 1]);
    for (expected, bytes) in values.into_iter().zip(encoded) {
      let decoded = Option::<pallet_deos_actors::PreconditionOf<Runtime>>::decode(&mut &bytes[..])
        .expect("optional Precondition decodes");
      assert_eq!(decoded, expected);
    }
  }

  #[cfg(feature = "try-runtime")]
  #[test]
  fn independent_runtime_try_state_accepts_condition_aggregate_plan() {
    new_test_ext().execute_with(|| {
      System::set_block_number(1);
      let precondition = any_precondition(alloc::vec![
        pallet_deos_actors::Predicate::BlockNumberAbove { threshold: 0 },
      ]);
      let contract = active_contract(
        pallet_deos_actors::Trigger::manual(),
        0,
        alloc::vec![pallet_deos_actors::Step {
          precondition,
          task: pallet_deos_actors::Task::StopCycle,
          on_error: pallet_deos_actors::StepErrorPolicy::AbortCycle,
        }],
      );
      prefund_active_contract(ALICE, &contract);
      assert_ok!(Actors::create_user_actor(
        RuntimeOrigin::signed(ALICE),
        pallet_deos_actors::Mutability::Mutable,
        Some(contract),
      ));
      assert!(Actors::try_state(1).is_ok());
    });
  }

  #[test]
  fn independent_runtime_starts_from_the_fresh_schema_without_system_topology() {
    new_test_ext().execute_with(|| {
      let baseline = StorageVersion::new(15);
      assert_eq!(Actors::in_code_storage_version(), baseline);
      assert_eq!(Actors::on_chain_storage_version(), baseline);
      assert_eq!(Actors::actor_identity_count(), 0);
      assert_eq!(Actors::active_actor_count(), 0);
      assert_eq!(
        pallet_deos_actors::ActorControlLocators::<Runtime>::iter_keys().count(),
        0
      );
    });
  }

  #[test]
  fn dormant_user_round_trips_without_scheduler_state_and_closes_purely() {
    new_test_ext().execute_with(|| {
      System::set_block_number(1);
      assert_ok!(Actors::create_user_actor(
        RuntimeOrigin::signed(ALICE),
        pallet_deos_actors::Mutability::Mutable,
        None,
      ));
      let actor_id = pallet_deos_actors::NextActorId::<Runtime>::get().saturating_sub(1);
      let identity = Actors::actor_identity(actor_id).expect("identity exists");
      assert!(Actors::active_actor_state(actor_id).is_none());
      assert_eq!(Actors::active_actor_count(), 0);
      assert!(Actors::actor_hot(actor_id).is_none());
      assert!(!pallet_deos_actors::ActorControlLocators::<Runtime>::contains_key(actor_id));
      // Spec 7.1: the existing dormant sovereign must cover the activation
      // prefunding requirement before the Active Actor Contract commits.
      let activate_plan = contract_steps(pallet_deos_actors::Task::Transfer {
        to: BOB,
        asset: NATIVE_ASSET,
        amount: pallet_deos_actors::AmountResolution::Fixed(5),
      });
      let _ = <Balances as Currency<AccountId>>::deposit_creating(
        &identity.sovereign_account,
        user_prefunding_requirement(&activate_plan),
      );
      System::set_block_number(2);
      assert_ok!(Actors::activate_actor(
        RuntimeOrigin::signed(ALICE),
        actor_id,
        transfer_contract(pallet_deos_actors::Trigger::manual(), 5),
      ));
      assert_ok!(<Balances as Currency<AccountId>>::transfer(
        &ALICE,
        &identity.sovereign_account,
        1_000,
        ExistenceRequirement::AllowDeath,
      ));
      System::set_block_number(3);
      assert_ok!(Actors::deactivate_actor(
        RuntimeOrigin::signed(ALICE),
        actor_id
      ));
      assert!(Actors::active_actor_state(actor_id).is_none());
      let expected = user_prefunding_requirement(&activate_plan).saturating_add(1_000);
      assert_eq!(Balances::free_balance(identity.sovereign_account), expected);
      assert_ok!(Actors::close_actor(RuntimeOrigin::signed(ALICE), actor_id));
      assert!(Actors::actor_identity(actor_id).is_none());
      assert_eq!(Actors::actor_identity_count(), 0);
      assert_eq!(Actors::owner_slot_bitmap(ALICE), [0; 32]);
      assert_eq!(Balances::free_balance(identity.sovereign_account), expected);
    });
  }

  #[test]
  fn independent_runtime_executes_a_native_transfer_plan() {
    new_test_ext().execute_with(|| {
      System::set_block_number(1);
      let contract = transfer_contract(pallet_deos_actors::Trigger::manual(), 50);
      prefund_active_contract(ALICE, &contract);
      assert_ok!(Actors::create_user_actor(
        RuntimeOrigin::signed(ALICE),
        pallet_deos_actors::Mutability::Mutable,
        Some(contract),
      ));
      let actor_id = pallet_deos_actors::NextActorId::<Runtime>::get().saturating_sub(1);
      let actor = Actors::active_actor_state(actor_id)
        .expect("actor exists")
        .identity
        .sovereign_account;
      let actor_funding = 10_000_000_000u128;
      assert_ok!(<Balances as Currency<AccountId>>::transfer(
        &ALICE,
        &actor,
        actor_funding,
        ExistenceRequirement::AllowDeath,
      ));
      let bob_before = Balances::free_balance(BOB);
      assert_ok!(Actors::manual_trigger(
        RuntimeOrigin::signed(ALICE),
        actor_id
      ));
      run_until_not_running(actor_id);
      assert_eq!(Balances::free_balance(BOB), bob_before.saturating_add(50));
      assert_eq!(
        Actors::active_actor_state(actor_id)
          .expect("actor remains")
          .identity
          .cycle_nonce,
        1
      );
    });
  }

  #[test]
  fn executive_executes_unconditional_and_dnf_as_one_linear_plan() {
    new_test_ext().execute_with(|| {
      System::set_block_number(1);
      let transfer = |amount| pallet_deos_actors::Task::Transfer {
        to: BOB,
        asset: NATIVE_ASSET,
        amount: pallet_deos_actors::AmountResolution::Fixed(amount),
      };
      let all = alloc::vec![
        pallet_deos_actors::Predicate::BlockNumberAbove { threshold: 0 },
        pallet_deos_actors::Predicate::BalanceAbove {
          asset: NATIVE_ASSET,
          threshold: 0,
        },
      ];
      let any = alloc::vec![
        pallet_deos_actors::Predicate::BlockNumberBelow { threshold: 0 },
        pallet_deos_actors::Predicate::BlockNumberAbove { threshold: 0 },
      ];
      let contract = active_contract(
        pallet_deos_actors::Trigger::manual(),
        0,
        alloc::vec![
          pallet_deos_actors::Step {
            precondition: None,
            task: transfer(7),
            on_error: pallet_deos_actors::StepErrorPolicy::AbortCycle,
          },
          pallet_deos_actors::Step {
            precondition: all_precondition(all),
            task: transfer(11),
            on_error: pallet_deos_actors::StepErrorPolicy::AbortCycle,
          },
          pallet_deos_actors::Step {
            precondition: any_precondition(any),
            task: transfer(13),
            on_error: pallet_deos_actors::StepErrorPolicy::AbortCycle,
          },
        ],
      );
      prefund_active_contract(ALICE, &contract);
      let create = RuntimeCall::Actors(pallet_deos_actors::Call::create_user_actor {
        mutability: pallet_deos_actors::Mutability::Mutable,
        contract: Some(contract),
      });
      assert!(matches!(
        Executive::apply_extrinsic(signed_extrinsic(ALICE, 0, create)),
        Ok(Ok(_))
      ));
      let actor_id = pallet_deos_actors::NextActorId::<Runtime>::get().saturating_sub(1);
      let actor = Actors::active_actor_state(actor_id)
        .expect("actor exists")
        .identity
        .sovereign_account;
      assert_ok!(<Balances as Currency<AccountId>>::transfer(
        &ALICE,
        &actor,
        10_000_000_000,
        ExistenceRequirement::AllowDeath,
      ));
      let bob_before = Balances::free_balance(BOB);
      let trigger = RuntimeCall::Actors(pallet_deos_actors::Call::manual_trigger { actor_id });
      assert!(matches!(
        Executive::apply_extrinsic(signed_extrinsic(ALICE, 1, trigger)),
        Ok(Ok(_))
      ));
      run_until_not_running(actor_id);
      assert_eq!(Balances::free_balance(BOB), bob_before.saturating_add(31));
    });
  }

  #[test]
  fn executive_balance_transfer_submits_direct_ingress_exact_once() {
    new_test_ext().execute_with(|| {
      System::set_block_number(1);
      let trigger = pallet_deos_actors::Trigger::address_event(
        pallet_deos_actors::SourceFilter::Any,
        pallet_deos_actors::AssetFilter::Any,
      );
      let contract = transfer_contract(trigger, 50);
      prefund_active_contract(ALICE, &contract);
      assert_ok!(Actors::create_user_actor(
        RuntimeOrigin::signed(ALICE),
        pallet_deos_actors::Mutability::Mutable,
        Some(contract),
      ));
      let actor_id = pallet_deos_actors::NextActorId::<Runtime>::get().saturating_sub(1);
      let sovereign = Actors::active_actor_state(actor_id)
        .expect("actor exists")
        .identity
        .sovereign_account;
      let call = RuntimeCall::Balances(polkadot_sdk::pallet_balances::Call::transfer_allow_death {
        dest: sovereign,
        value: 100_000_000_000,
      });
      let result = Executive::apply_extrinsic(signed_extrinsic(ALICE, 0, call));
      assert!(matches!(result, Ok(Ok(_))), "{result:?}");
      assert!(Actors::pending_signal(actor_id));
      let bob_before = Balances::free_balance(BOB);
      run_until_not_running(actor_id);
      assert_eq!(Balances::free_balance(BOB), bob_before.saturating_add(50));
      System::set_block_number(3);
      let _ = Actors::on_idle(3, Weight::MAX);
      assert_eq!(Balances::free_balance(BOB), bob_before.saturating_add(50));
    });
  }

  #[test]
  fn failed_executive_transfer_submits_neither_value_nor_signal() {
    new_test_ext().execute_with(|| {
      System::set_block_number(1);
      let trigger = pallet_deos_actors::Trigger::address_event(
        pallet_deos_actors::SourceFilter::Any,
        pallet_deos_actors::AssetFilter::Any,
      );
      let contract = transfer_contract(trigger, 50);
      prefund_active_contract(ALICE, &contract);
      assert_ok!(Actors::create_user_actor(
        RuntimeOrigin::signed(ALICE),
        pallet_deos_actors::Mutability::Mutable,
        Some(contract),
      ));
      let actor_id = pallet_deos_actors::NextActorId::<Runtime>::get().saturating_sub(1);
      let sovereign = Actors::active_actor_state(actor_id)
        .expect("actor exists")
        .identity
        .sovereign_account;
      let before = Balances::free_balance(sovereign);
      let call = RuntimeCall::Balances(polkadot_sdk::pallet_balances::Call::transfer_allow_death {
        dest: sovereign,
        value: INITIAL_BALANCE.saturating_add(1),
      });
      let result = Executive::apply_extrinsic(signed_extrinsic(BOB, 0, call));
      assert!(matches!(result, Ok(Err(_))), "{result:?}");
      assert_eq!(Balances::free_balance(sovereign), before);
      assert!(!Actors::pending_signal(actor_id));
    });
  }

  #[test]
  fn whole_plan_admission_uses_runtime_local_limits_and_cached_envelope() {
    new_test_ext().execute_with(|| {
      System::set_block_number(1);
      let step = || pallet_deos_actors::StepOf::<Runtime> {
        precondition: None,
        task: pallet_deos_actors::Task::Transfer {
          to: BOB,
          asset: NATIVE_ASSET,
          amount: pallet_deos_actors::AmountResolution::Fixed(1),
        },
        on_error: pallet_deos_actors::StepErrorPolicy::AbortCycle,
      };
      assert!(
        BoundedVec::<_, <Runtime as pallet_deos_actors::Config>::MaxContractSteps>::try_from(
          alloc::vec![
            step(),
            step(),
            step(),
            step(),
            step(),
            step(),
            step(),
            step(),
            step()
          ],
        )
        .is_err()
      );

      let admitted = BoundedVec::try_from(alloc::vec![
        step(),
        step(),
        step(),
        step(),
        step(),
        step(),
        step(),
        step(),
      ])
      .expect("eight steps fit the shared bound");
      let admission = Actors::contract_steps_admission_weight_upper(
        pallet_deos_actors::ActorType::User,
        &admitted,
      );
      assert!(admission.all_lte(ActorOnIdleReserve::get()));
      let admitted_contract = pallet_deos_actors::ActorContract {
        trigger: pallet_deos_actors::Trigger::manual(),
        cooldown_blocks: 0,
        window: None,
        steps: admitted.clone(),
        on_unfunded: pallet_deos_actors::OnUnfunded::Close,
        close_when: None,
        parked_balance_activation: None,
        funding: pallet_deos_actors::FundingSourcePolicy::AnyVerifiedIngress,
        auto_close_at_cycle_nonce: None,
      };
      prefund_active_contract(ALICE, &admitted_contract);
      assert_ok!(Actors::create_user_actor(
        RuntimeOrigin::signed(ALICE),
        pallet_deos_actors::Mutability::Mutable,
        Some(admitted_contract),
      ));
      assert!(
        Actors::active_actor_state(
          pallet_deos_actors::NextActorId::<Runtime>::get().saturating_sub(1)
        )
        .is_some()
      );
    });
  }

  #[test]
  fn admitted_geometry_follows_local_bounds_through_every_step() {
    use pallet_deos_actors::{AmountResolution, Predicate};
    let max_steps = <Runtime as pallet_deos_actors::Config>::MaxContractSteps::get();
    for step_count in 0..=max_steps {
      new_test_ext().execute_with(|| {
        System::set_block_number(1);
        let steps = (0..step_count)
          .map(|index| pallet_deos_actors::Step {
            precondition: Some(pallet_deos_actors::Precondition {
              clauses: alloc::vec![
                alloc::vec![
                  Predicate::BlockNumberBelow { threshold: 0 },
                  Predicate::BlockNumberAbove { threshold: 0 },
                ]
                .try_into()
                .expect("two predicates fit")
              ]
              .try_into()
              .expect("one clause fits"),
            }),
            task: pallet_deos_actors::Task::AddLiquidity {
              asset_a: 10 + index * 2,
              asset_b: 11 + index * 2,
              amount_a: AmountResolution::Percent(Perbill::one()),
              amount_b: AmountResolution::Percent(Perbill::one()),
              min_lp_out: 1,
            },
            on_error: pallet_deos_actors::StepErrorPolicy::AbortCycle,
          })
          .collect();
        let contract = active_contract(pallet_deos_actors::Trigger::manual(), 0, steps);
        assert_ok!(Actors::create_system_actor(
          RuntimeOrigin::root(),
          ALICE,
          pallet_deos_actors::Mutability::Mutable,
          Some(contract)
        ));
        let actor_id = pallet_deos_actors::NextActorId::<Runtime>::get() - 1;
        assert_ok!(Actors::manual_trigger(
          RuntimeOrigin::signed(ALICE),
          actor_id
        ));
        for step_index in 0..step_count.max(1) {
          let block = step_index.saturating_add(2);
          System::set_block_number(block.into());
          Actors::on_initialize(block.into());
          service_actor_idle(block.into());
          if step_index.saturating_add(1) < step_count {
            let run = Actors::actor_run_state(actor_id).expect("nonterminal Step retains its Run");
            assert_eq!(run.cursor, step_index.saturating_add(1));
          } else {
            assert!(Actors::actor_run_state(actor_id).is_none());
            assert_eq!(
              Actors::actor_identity(actor_id)
                .expect("persistent Actor survives")
                .cycle_nonce,
              1
            );
          }
          #[cfg(feature = "try-runtime")]
          assert_ok!(Actors::try_state(block.into()));
        }
      });
    }
  }

  #[test]
  fn direct_runtime_ingress_is_exact_once() {
    new_test_ext().execute_with(|| {
      System::set_block_number(1);
      let trigger = pallet_deos_actors::Trigger::address_event(
        pallet_deos_actors::SourceFilter::Any,
        pallet_deos_actors::AssetFilter::Any,
      );
      let contract = transfer_contract(trigger, 50);
      prefund_active_contract(ALICE, &contract);
      assert_ok!(Actors::create_user_actor(
        RuntimeOrigin::signed(ALICE),
        pallet_deos_actors::Mutability::Mutable,
        Some(contract),
      ));
      let actor_id = pallet_deos_actors::NextActorId::<Runtime>::get().saturating_sub(1);
      let bob_before = Balances::free_balance(BOB);
      assert_ok!(transfer_and_notify_actor(
        actor_id,
        &ALICE,
        NATIVE_ASSET,
        10_000_000_000,
      ));
      run_until_not_running(actor_id);
      assert_eq!(Balances::free_balance(BOB), bob_before.saturating_add(50));
      System::set_block_number(3);
      let _ = Actors::on_idle(3, Weight::MAX);
      assert_eq!(Balances::free_balance(BOB), bob_before.saturating_add(50));
      assert_eq!(
        Actors::active_actor_state(actor_id)
          .expect("actor remains")
          .identity
          .cycle_nonce,
        1
      );
    });
  }

  #[test]
  fn paged_timer_wakeups_feed_fifo_queue_across_page_boundary() {
    new_test_ext().execute_with(|| {
      System::set_block_number(1);
      let mut actor_ids = alloc::vec::Vec::new();
      for _ in 0..33 {
        assert_ok!(Actors::create_system_actor(
          RuntimeOrigin::root(),
          ALICE,
          pallet_deos_actors::Mutability::Mutable,
          Some(transfer_contract(
            pallet_deos_actors::Trigger::cadenced(20),
            1,
          )),
        ));
        let actor_id = pallet_deos_actors::NextActorId::<Runtime>::get().saturating_sub(1);
        assert_ok!(transfer_and_notify_actor(
          actor_id,
          &ALICE,
          NATIVE_ASSET,
          10,
        ));
        actor_ids.push(actor_id);
      }
      assert_eq!(
        pallet_deos_actors::DeadlinePages::<Runtime>::iter().count(),
        2
      );
      for block in 20..=120 {
        System::set_block_number(block);
        Actors::on_initialize(block);
        service_actor_idle(block);
        if actor_ids
          .iter(/* deos-bypass: bounded-iter — thirty-three-element embedding fixture. */)
          .all(|actor_id| {
          Actors::active_actor_state(*actor_id).is_some_and(|state| state.identity.cycle_nonce >= 1)
        }) {
          break;
        }
      }
      for actor_id in &actor_ids {
        assert!(
          Actors::active_actor_state(*actor_id)
            .expect("actor remains")
            .identity
            .cycle_nonce
            >= 1
        );
      }
      assert_eq!(
        pallet_deos_actors::ActorReadyFrameChunks::<Runtime>::iter().count(),
        0
      );
      for actor_id in &actor_ids {
        let hot = Actors::actor_hot(*actor_id).expect("hot state remains");
        assert!(hot.trigger_wakeup_pointer.is_some() || hot.pending_signal);
      }
      assert!(pallet_deos_actors::DeadlinePages::<Runtime>::iter().count() >= 2);
    });
  }

  #[test]
  fn mutable_system_actor_reattaches_to_its_sovereign_account() {
    new_test_ext().execute_with(|| {
      System::set_block_number(1);
      assert_ok!(Actors::create_system_actor(
        RuntimeOrigin::root(),
        ALICE,
        pallet_deos_actors::Mutability::Mutable,
        Some(transfer_contract(pallet_deos_actors::Trigger::manual(), 5,)),
      ));
      let actor_id = pallet_deos_actors::NextActorId::<Runtime>::get().saturating_sub(1);
      let sovereign = Actors::active_actor_state(actor_id)
        .expect("system actor exists")
        .identity
        .sovereign_account;
      let _ = <Balances as Currency<AccountId>>::deposit_creating(&sovereign, 777);
      assert_ok!(Actors::close_actor(RuntimeOrigin::root(), actor_id));
      assert_eq!(Balances::free_balance(sovereign), 777);
      let fresh_id = pallet_deos_actors::NextActorId::<Runtime>::get();
      assert_ok!(Actors::create_system_actor_at_sovereign_id(
        RuntimeOrigin::root(),
        actor_id,
        ALICE,
        pallet_deos_actors::Mutability::Mutable,
        None,
      ));
      let identity = Actors::actor_identity(fresh_id).expect("fresh system identity reattaches");
      assert_eq!(identity.sovereign_account, sovereign);
      assert_eq!(Balances::free_balance(sovereign), 777);
    });
  }

  #[test]
  fn system_mint_executes_while_user_admission_rejects_it_everywhere() {
    new_test_ext().execute_with(|| {
      System::set_block_number(1);
      let mint_task = || pallet_deos_actors::Task::Mint {
        asset: NATIVE_ASSET,
        amount: pallet_deos_actors::AmountResolution::Fixed(100),
      };
      assert_noop!(
        Actors::create_user_actor(
          RuntimeOrigin::signed(ALICE),
          pallet_deos_actors::Mutability::Mutable,
          Some(contract_with_task(
            pallet_deos_actors::Trigger::manual(),
            mint_task(),
          )),
        ),
        pallet_deos_actors::Error::<Runtime>::MintNotAllowedForUserActor
      );
      assert_ok!(Actors::create_user_actor(
        RuntimeOrigin::signed(ALICE),
        pallet_deos_actors::Mutability::Mutable,
        None,
      ));
      let dormant_id = pallet_deos_actors::NextActorId::<Runtime>::get().saturating_sub(1);
      System::set_block_number(2);
      assert_noop!(
        Actors::activate_actor(
          RuntimeOrigin::signed(ALICE),
          dormant_id,
          contract_with_task(pallet_deos_actors::Trigger::manual(), mint_task()),
        ),
        pallet_deos_actors::Error::<Runtime>::MintNotAllowedForUserActor
      );
      let plan = transfer_contract(pallet_deos_actors::Trigger::manual(), 1);
      prefund_active_contract(ALICE, &plan);
      assert_ok!(Actors::create_user_actor(
        RuntimeOrigin::signed(ALICE),
        pallet_deos_actors::Mutability::Mutable,
        Some(plan),
      ));
      let active_id = pallet_deos_actors::NextActorId::<Runtime>::get().saturating_sub(1);
      System::set_block_number(3);
      let mut contract = Actors::actor_contract(active_id).expect("Actor Contract exists");
      contract.steps = contract_steps(mint_task());
      contract.close_when = None;
      assert_noop!(
        Actors::update_contract(RuntimeOrigin::signed(ALICE), active_id, contract),
        pallet_deos_actors::Error::<Runtime>::MintNotAllowedForUserActor
      );

      assert_ok!(Actors::create_system_actor(
        RuntimeOrigin::root(),
        ALICE,
        pallet_deos_actors::Mutability::Mutable,
        Some(contract_with_task(
          pallet_deos_actors::Trigger::manual(),
          mint_task(),
        )),
      ));
      let system_id = pallet_deos_actors::NextActorId::<Runtime>::get().saturating_sub(1);
      let sovereign = Actors::active_actor_state(system_id)
        .expect("system mint actor exists")
        .identity
        .sovereign_account;
      assert_ok!(Actors::manual_trigger(
        RuntimeOrigin::signed(ALICE),
        system_id
      ));
      run_until_not_running(system_id);
      assert_eq!(Balances::free_balance(sovereign), 100);
      assert_eq!(
        Actors::active_actor_state(system_id)
          .expect("system actor remains")
          .identity
          .cycle_nonce,
        1
      );
    });
  }

  #[cfg(feature = "dex-fixture")]
  #[test]
  fn mutable_user_run_preserves_prefix_and_residual_admission() {
    new_test_ext().execute_with(|| {
      System::set_block_number(1);
      let plan = active_contract(
        pallet_deos_actors::Trigger::manual(),
        2,
        alloc::vec![
          step(
            pallet_deos_actors::Task::Transfer {
              to: BOB,
              asset: NATIVE_ASSET,
              amount: pallet_deos_actors::AmountResolution::Fixed(5),
            },
            pallet_deos_actors::StepErrorPolicy::AbortCycle,
          ),
          temporary_swap_step(),
          step(
            pallet_deos_actors::Task::Transfer {
              to: BOB,
              asset: NATIVE_ASSET,
              amount: pallet_deos_actors::AmountResolution::Fixed(7),
            },
            pallet_deos_actors::StepErrorPolicy::AbortCycle,
          ),
        ],
      );
      prefund_active_contract(ALICE, &plan);
      assert_ok!(Actors::create_user_actor(
        RuntimeOrigin::signed(ALICE),
        pallet_deos_actors::Mutability::Mutable,
        Some(plan),
      ));
      let actor_id = pallet_deos_actors::NextActorId::<Runtime>::get().saturating_sub(1);
      assert_ok!(transfer_and_notify_actor(
        actor_id,
        &ALICE,
        NATIVE_ASSET,
        100_000_000_000,
      ));
      let bob_before = Balances::free_balance(BOB);
      assert_ok!(Actors::manual_trigger(
        RuntimeOrigin::signed(ALICE),
        actor_id
      ));
      service_actor_idle(1);
      assert!(
        Actors::actor_run_state(actor_id).is_none(),
        "readiness retains B+1"
      );
      assert_eq!(Balances::free_balance(BOB), bob_before);
      System::set_block_number(2);
      service_actor_idle(2);
      assert_eq!(
        Actors::actor_run_state(actor_id)
          .expect("first committed Step preserves the run")
          .cursor,
        1
      );
      assert_eq!(Balances::free_balance(BOB), bob_before.saturating_add(5));

      System::set_block_number(3);
      service_actor_idle(3);
      let resumed =
        Actors::actor_run_state(actor_id).expect("successful second Action advances one Step");
      assert_eq!(resumed.cycle_nonce, 1);
      assert_eq!(resumed.cursor, 2);
      assert_eq!(resumed.unsuccessful_attempts_at_cursor, 0);
      assert_eq!(resumed.suspension, None);

      System::set_block_number(4);
      service_actor_idle(4);
      assert!(Actors::actor_run_state(actor_id).is_none());
      assert_eq!(
        Actors::active_actor_state(actor_id)
          .expect("actor completes")
          .identity
          .cycle_nonce,
        1
      );
      assert_eq!(Balances::free_balance(BOB), bob_before.saturating_add(12));
    });
  }

  #[cfg(feature = "dex-fixture")]
  #[test]
  fn mutable_system_run_retries_without_external_topology() {
    new_test_ext().execute_with(|| {
      System::set_block_number(1);
      assert_ok!(Actors::create_system_actor(
        RuntimeOrigin::root(),
        ALICE,
        pallet_deos_actors::Mutability::Mutable,
        Some(active_contract(
          pallet_deos_actors::Trigger::manual(),
          1,
          alloc::vec![temporary_swap_step()],
        )),
      ));
      let actor_id = pallet_deos_actors::NextActorId::<Runtime>::get().saturating_sub(1);
      assert_ok!(transfer_and_notify_actor(
        actor_id,
        &ALICE,
        NATIVE_ASSET,
        1_000,
      ));
      assert_ok!(Actors::manual_trigger(
        RuntimeOrigin::signed(ALICE),
        actor_id
      ));
      service_actor_idle(1);
      assert!(
        Actors::actor_run_state(actor_id).is_none(),
        "readiness retains B+1"
      );
      System::set_block_number(2);
      service_actor_idle(2);
      let suspended = Actors::active_actor_state(actor_id).expect("system actor suspends");
      assert_eq!(
        suspended.hot.cycle_state,
        pallet_deos_actors::CycleState::Suspended
      );
      assert_eq!(suspended.identity.cycle_nonce, 0);
      assert_eq!(
        suspended
          .run_state
          .expect("system run persists")
          .cycle_nonce,
        1
      );

      System::set_block_number(3);
      service_actor_idle(3);
      assert!(Actors::actor_run_state(actor_id).is_none());
      assert_eq!(
        Actors::active_actor_state(actor_id)
          .expect("system actor completes")
          .identity
          .cycle_nonce,
        1
      );
    });
  }

  #[cfg(feature = "dex-fixture")]
  #[test]
  fn suspended_direct_ingress_preserves_custody_without_a_future_cycle() {
    new_test_ext().execute_with(|| {
      System::set_block_number(1);
      let trigger = pallet_deos_actors::Trigger::address_event(
        pallet_deos_actors::SourceFilter::Any,
        pallet_deos_actors::AssetFilter::Any,
      );
      let contract = active_contract(trigger, 2, alloc::vec![temporary_swap_step()]);
      prefund_active_contract(ALICE, &contract);
      assert_ok!(Actors::create_user_actor(
        RuntimeOrigin::signed(ALICE),
        pallet_deos_actors::Mutability::Mutable,
        Some(contract),
      ));
      let actor_id = pallet_deos_actors::NextActorId::<Runtime>::get().saturating_sub(1);
      assert_ok!(transfer_and_notify_actor(
        actor_id,
        &ALICE,
        NATIVE_ASSET,
        100_000_000_000,
      ));
      service_actor_idle(1);
      assert!(
        Actors::actor_run_state(actor_id).is_none(),
        "readiness retains B+1"
      );
      System::set_block_number(2);
      service_actor_idle(2);
      let before = Actors::active_actor_state(actor_id).expect("actor suspends");
      let before_process = Actors::actor_processes(actor_id).expect("process exists");
      assert_eq!(
        before.hot.cycle_state,
        pallet_deos_actors::CycleState::Suspended
      );
      assert_eq!(before.identity.cycle_nonce, 0);
      let run_before = before
        .run_state
        .as_ref()
        .expect("open run persists")
        .clone();
      assert!(
        matches!(
          before_process.residence,
          Some(pallet_deos_actors::ProcessResidence::Deadline {
            key: pallet_deos_actors::WakeupKey::Block(4),
            ..
          })
        ),
        "{:?}",
        before_process
      );
      assert!(!pallet_deos_actors::ServiceNodes::<Runtime>::contains_key(
        actor_id
      ));

      let sovereign = before.identity.sovereign_account;
      let custody_before = Balances::free_balance(sovereign);
      let fees_before = Balances::free_balance(FEE_SINK);
      let sink_before = Balances::free_balance(DEX_SINK);
      let first_call =
        RuntimeCall::Balances(polkadot_sdk::pallet_balances::Call::transfer_allow_death {
          dest: sovereign,
          value: 1_000,
        });
      assert!(matches!(
        Executive::apply_extrinsic(signed_extrinsic(ALICE, 0, first_call)),
        Ok(Ok(_))
      ));
      let after = Actors::active_actor_state(actor_id).expect("actor remains suspended");
      assert!(!after.hot.pending_signal);
      assert_eq!(Balances::free_balance(sovereign), custody_before + 1_000);
      assert_eq!(Balances::free_balance(FEE_SINK), fees_before);
      assert_eq!(
        after
          .run_state
          .as_ref()
          .expect("ingress preserves open run"),
        &run_before
      );
      assert_eq!(Actors::actor_processes(actor_id), Some(before_process));
      assert!(!pallet_deos_actors::ServiceNodes::<Runtime>::contains_key(
        actor_id
      ));
      let repeated_call =
        RuntimeCall::Balances(polkadot_sdk::pallet_balances::Call::transfer_allow_death {
          dest: sovereign,
          value: 1_000,
        });
      assert!(matches!(
        Executive::apply_extrinsic(signed_extrinsic(ALICE, 1, repeated_call)),
        Ok(Ok(_))
      ));
      assert_eq!(Actors::actor_processes(actor_id), Some(before_process));
      assert!(!Actors::pending_signal(actor_id));
      assert_eq!(
        Actors::active_actor_state(actor_id)
          .expect("repeated ingress preserves the actor")
          .run_state
          .as_ref(),
        Some(&run_before)
      );
      assert_eq!(Balances::free_balance(sovereign), custody_before + 2_000);
      assert_eq!(Balances::free_balance(FEE_SINK), fees_before);
      assert_eq!(Balances::free_balance(DEX_SINK), sink_before);
      assert!(!pallet_deos_actors::ServiceNodes::<Runtime>::contains_key(
        actor_id
      ));
      System::set_block_number(3);
      assert_ok!(Actors::cancel_run(RuntimeOrigin::signed(ALICE), actor_id,));
      assert!(Actors::actor_run_state(actor_id).is_none());
      assert!(!Actors::pending_signal(actor_id));
      let reprime = Actors::actor_processes(actor_id).expect("process remains");
      assert_eq!(reprime.residence, None);
      assert_eq!(
        reprime.status,
        pallet_deos_actors::ProcessStatus::Disabled(pallet_deos_actors::ProcessDisablement {
          cause: pallet_deos_actors::ProcessDisableCause::Protocol,
          revival_authority: pallet_deos_actors::ProcessRevivalAuthority::Protocol,
          basis: pallet_deos_actors::SuspendedProcessBasis::Idle,
        })
      );
      assert_eq!(
        Actors::active_actor_state(actor_id)
          .expect("cancellation returns the actor to Idle")
          .identity
          .cycle_nonce,
        1
      );
      #[cfg(feature = "try-runtime")]
      assert!(Actors::try_state(3).is_ok());

      System::set_block_number(4);
      service_actor_idle(4);
      assert!(Actors::actor_run_state(actor_id).is_none());
      assert_eq!(
        Actors::active_actor_state(actor_id)
          .expect("busy ingress cannot fabricate another Cycle")
          .identity
          .cycle_nonce,
        1
      );
      assert_eq!(Balances::free_balance(sovereign), custody_before + 2_000);
      assert_eq!(Balances::free_balance(DEX_SINK), sink_before);
      assert_ok!(transfer_and_notify_actor(
        actor_id,
        &ALICE,
        NATIVE_ASSET,
        1_000
      ));
      assert!(Actors::pending_signal(actor_id));
      service_actor_idle(4);
      assert!(Actors::actor_run_state(actor_id).is_none());
      assert_eq!(
        Actors::active_actor_state(actor_id)
          .expect("Idle readiness waits")
          .identity
          .cycle_nonce,
        1
      );
      System::set_block_number(5);
      service_actor_idle(5);
      assert!(Actors::actor_run_state(actor_id).is_none());
      assert_eq!(
        Actors::active_actor_state(actor_id)
          .expect("fresh Idle ingress opens the next Cycle")
          .identity
          .cycle_nonce,
        2
      );
      assert_eq!(Balances::free_balance(DEX_SINK), sink_before + 10);
      #[cfg(feature = "try-runtime")]
      assert!(Actors::try_state(5).is_ok());
    });
  }

  #[cfg(feature = "dex-fixture")]
  #[test]
  fn run_cancel_then_pure_close_preserves_sovereign_balance() {
    new_test_ext().execute_with(|| {
      System::set_block_number(1);
      let contract = active_contract(
        pallet_deos_actors::Trigger::manual(),
        1,
        alloc::vec![temporary_swap_step()],
      );
      prefund_active_contract(ALICE, &contract);
      assert_ok!(Actors::create_user_actor(
        RuntimeOrigin::signed(ALICE),
        pallet_deos_actors::Mutability::Mutable,
        Some(contract),
      ));
      let actor_id = pallet_deos_actors::NextActorId::<Runtime>::get().saturating_sub(1);
      let sovereign = Actors::active_actor_state(actor_id)
        .expect("actor exists")
        .identity
        .sovereign_account;
      assert_ok!(transfer_and_notify_actor(
        actor_id,
        &ALICE,
        NATIVE_ASSET,
        100_000_000_000,
      ));
      assert_ok!(Actors::manual_trigger(
        RuntimeOrigin::signed(ALICE),
        actor_id
      ));
      service_actor_idle(1);
      assert!(
        Actors::actor_run_state(actor_id).is_none(),
        "readiness retains B+1"
      );
      System::set_block_number(2);
      service_actor_idle(2);
      assert!(Actors::actor_run_state(actor_id).is_some());
      let balance_before = Balances::free_balance(sovereign);
      System::set_block_number(3);
      assert_ok!(Actors::cancel_run(RuntimeOrigin::signed(ALICE), actor_id,));
      assert_ok!(Actors::close_actor(RuntimeOrigin::signed(ALICE), actor_id));
      assert!(Actors::active_actor_state(actor_id).is_none());
      assert_eq!(Balances::free_balance(sovereign), balance_before);
    });
  }

  #[test]
  fn abort_policy_terminates_permanent_unsupported_failure() {
    new_test_ext().execute_with(|| {
      System::set_block_number(1);
      assert_ok!(Actors::create_system_actor(
        RuntimeOrigin::root(),
        ALICE,
        pallet_deos_actors::Mutability::Mutable,
        Some(active_contract(
          pallet_deos_actors::Trigger::manual(),
          0,
          alloc::vec![step(
            pallet_deos_actors::Task::Stake {
              asset: NATIVE_ASSET,
              amount: pallet_deos_actors::AmountResolution::Fixed(10),
            },
            pallet_deos_actors::StepErrorPolicy::AbortCycle,
          )],
        )),
      ));
      let actor_id = pallet_deos_actors::NextActorId::<Runtime>::get().saturating_sub(1);
      assert_ok!(transfer_and_notify_actor(
        actor_id,
        &ALICE,
        NATIVE_ASSET,
        100
      ));
      assert_ok!(Actors::manual_trigger(
        RuntimeOrigin::signed(ALICE),
        actor_id
      ));
      run_until_not_running(actor_id);
      let actor = Actors::active_actor_state(actor_id).expect("actor remains after first failure");
      assert_eq!(actor.hot.unsuccessful_attempt_streak, 1);
      assert_eq!(actor.hot.cycle_state, pallet_deos_actors::CycleState::Idle);
      assert!(Actors::actor_run_state(actor_id).is_none());
    });
  }

  #[test]
  fn immutable_and_unsupported_paths_never_create_run_state() {
    new_test_ext().execute_with(|| {
      System::set_block_number(1);
      let unsupported_retry = active_contract(
        pallet_deos_actors::Trigger::manual(),
        1,
        alloc::vec![step(
          pallet_deos_actors::Task::Stake {
            asset: NATIVE_ASSET,
            amount: pallet_deos_actors::AmountResolution::Fixed(10),
          },
          pallet_deos_actors::StepErrorPolicy::RetryLater { max_attempts: 3 },
        )],
      );
      assert_noop!(
        Actors::create_system_actor(
          RuntimeOrigin::root(),
          ALICE,
          pallet_deos_actors::Mutability::Immutable,
          Some(unsupported_retry.clone()),
        ),
        pallet_deos_actors::Error::<Runtime>::RetryLaterNotAllowedForImmutableActor
      );
      prefund_active_contract(ALICE, &unsupported_retry);
      assert_ok!(Actors::create_user_actor(
        RuntimeOrigin::signed(ALICE),
        pallet_deos_actors::Mutability::Mutable,
        Some(unsupported_retry),
      ));
      let actor_id = pallet_deos_actors::NextActorId::<Runtime>::get().saturating_sub(1);
      assert_ok!(transfer_and_notify_actor(
        actor_id,
        &ALICE,
        NATIVE_ASSET,
        100_000_000_000,
      ));
      assert_ok!(Actors::manual_trigger(
        RuntimeOrigin::signed(ALICE),
        actor_id
      ));
      let _ = Actors::on_idle(1, Weight::MAX);
      assert!(Actors::actor_run_state(actor_id).is_none());
      assert_eq!(
        Actors::active_actor_state(actor_id)
          .expect("actor remains")
          .hot
          .cycle_state,
        pallet_deos_actors::CycleState::Idle
      );
    });
  }

  #[cfg(feature = "runtime-benchmarks")]
  mod pipeline_tariff_candidate;

  mod pipeline_tariff {
    use super::*;
    use pallet_deos_actors::PipelineControlWeightProvider;

    type Contract = pallet_deos_actors::ActorContractOf<Runtime>;
    type BoundTariff = <Runtime as pallet_deos_actors::Config>::PipelineControlWeight;

    // Synthetic declarations/converters only, never reference Weight or tariff coefficients.
    struct ModelTariff<const MODEL: u32, const RATE: u32, const DOMAIN: u32>;

    impl<const MODEL: u32, const RATE: u32, const DOMAIN: u32>
      PipelineControlWeightProvider<Contract> for ModelTariff<MODEL, RATE, DOMAIN>
    {
      fn production_weight_identity() -> [u8; 32] {
        (
          b"ACTORS_TEST_PIPELINE_DECLARATION_V1",
          (MODEL, RATE, DOMAIN),
          (37u64, 11u64, NATIVE_ASSET),
          b"checked-u128-ref-linear-converter-v1",
          b"manual-cooldown1-any-ingress-close-no-policy-window-nonce-park",
        )
          .using_encoded(polkadot_sdk::sp_io::hashing::blake2_256)
      }

      fn maximum_pipeline_control_weight(contract: &Contract) -> Option<Weight> {
        if !matches!(DOMAIN, 1 | 2)
          || !matches!(contract.trigger, pallet_deos_actors::Trigger::Manual)
          || contract.cooldown_blocks != 1
          || !matches!(
            contract.funding,
            pallet_deos_actors::FundingSourcePolicy::AnyVerifiedIngress
          )
          || contract.on_unfunded != pallet_deos_actors::OnUnfunded::Close
          || contract.window.is_some()
          || contract.close_when.is_some()
          || contract.auto_close_at_cycle_nonce.is_some()
          || contract.parked_balance_activation.is_some()
          || contract.steps.len() > if DOMAIN == 1 { 1 } else { 0 }
          || contract.steps.first().is_some_and(|step| {
            step.precondition.is_some()
              || !matches!(step.task, pallet_deos_actors::Task::StopCycle)
              || !matches!(
                step.on_error,
                pallet_deos_actors::StepErrorPolicy::ContinueNextStep
              )
          })
        {
          return None;
        }
        Some(Weight::from_parts(37 + contract.steps.len() as u64, 11))
      }
    }

    #[test]
    fn declarations_are_storage_free_deterministic_and_domain_scoped() {
      // These calls run without externalities; even a storage read would fail this interface test.
      let unit_id =
        <BoundTariff as PipelineControlWeightProvider<Contract>>::production_weight_identity();
      assert_eq!(
        unit_id,
        polkadot_sdk::sp_io::hashing::blake2_256(b"DEOS_ACTOR_PIPELINE_TARIFF_UNAVAILABLE_V1")
      );
      assert_eq!(
        unit_id,
        <() as PipelineControlWeightProvider<u8>>::production_weight_identity()
      );
      let stop = active_contract(
        pallet_deos_actors::Trigger::manual(),
        1,
        alloc::vec![step(
          pallet_deos_actors::Task::StopCycle,
          pallet_deos_actors::StepErrorPolicy::ContinueNextStep
        )],
      );
      let empty = active_contract(pallet_deos_actors::Trigger::manual(), 1, alloc::vec![]);
      for contract in [empty, stop.clone()] {
        let encoded = contract.encode();
        for _ in 0..2 {
          assert_eq!(<BoundTariff as PipelineControlWeightProvider<Contract>>::maximum_pipeline_control_weight(&contract), None);
          assert_eq!(
            ModelTariff::<1, 1, 1>::maximum_pipeline_control_weight(&contract),
            Some(Weight::from_parts(37 + contract.steps.len() as u64, 11))
          );
          assert_eq!(contract.encode(), encoded);
        }
      }
      for case in 0..9 {
        let mut unsupported = stop.clone();
        match case {
          0 => unsupported.trigger = pallet_deos_actors::Trigger::at_time(1),
          1 => unsupported.cooldown_blocks = 2,
          2 => unsupported.window = Some(pallet_deos_actors::ScheduleWindow { start: 2, end: 4 }),
          3 => unsupported.on_unfunded = pallet_deos_actors::OnUnfunded::AwaitFunding,
          4 => {
            unsupported.steps = contract_steps(pallet_deos_actors::Task::Transfer {
              to: BOB,
              asset: NATIVE_ASSET,
              amount: pallet_deos_actors::AmountResolution::Fixed(1),
            })
          }
          5 => unsupported.steps.try_push(stop.steps[0].clone()).unwrap(),
          6 => unsupported.auto_close_at_cycle_nonce = Some(1),
          7 => unsupported.funding = pallet_deos_actors::FundingSourcePolicy::OwnerOnly,
          _ => {
            unsupported.close_when = Some(pallet_deos_actors::CloseWhen {
              clauses: alloc::vec![
                alloc::vec![pallet_deos_actors::BehaviorAtom {
                  metric: pallet_deos_actors::BehaviorMetric::CycleCompletedTotal,
                  threshold: 1
                }]
                .try_into()
                .unwrap()
              ]
              .try_into()
              .unwrap(),
            })
          }
        }
        assert_eq!(
          ModelTariff::<1, 1, 1>::maximum_pipeline_control_weight(&unsupported),
          None
        );
        assert_eq!(
          <BoundTariff as PipelineControlWeightProvider<Contract>>::maximum_pipeline_control_weight(
            &unsupported
          ),
          None
        );
      }
    }

    #[test]
    fn catalog_identity_binds_model_converter_and_supported_domain() {
      let contract = active_contract(pallet_deos_actors::Trigger::manual(), 1, alloc::vec![]);
      let weight = ModelTariff::<1, 1, 1>::maximum_pipeline_control_weight(&contract).unwrap();
      assert_eq!(
        ModelTariff::<2, 1, 1>::maximum_pipeline_control_weight(&contract),
        Some(weight)
      );
      assert_eq!(
        ModelTariff::<1, 2, 1>::maximum_pipeline_control_weight(&contract),
        Some(weight)
      );
      assert_eq!(
        ModelTariff::<1, 1, 2>::maximum_pipeline_control_weight(&contract),
        Some(weight)
      );
      let identity = ModelTariff::<1, 1, 1>::production_weight_identity();
      for changed in [
        ModelTariff::<2, 1, 1>::production_weight_identity(),
        ModelTariff::<1, 2, 1>::production_weight_identity(),
        ModelTariff::<1, 1, 2>::production_weight_identity(),
      ] {
        assert_ne!(identity, changed);
      }
      assert_ne!(
        identity,
        <BoundTariff as PipelineControlWeightProvider<Contract>>::production_weight_identity()
      );
      let model_fee = |rate: u32| {
        Balance::from(weight.ref_time())
          .checked_mul(Balance::from(rate))
          .unwrap()
      };
      assert_ne!(
        model_fee(1),
        model_fee(2),
        "Same physical declaration can have a different synthetic converter"
      );
      let stop = active_contract(
        pallet_deos_actors::Trigger::manual(),
        1,
        alloc::vec![step(
          pallet_deos_actors::Task::StopCycle,
          pallet_deos_actors::StepErrorPolicy::ContinueNextStep
        )],
      );
      assert!(ModelTariff::<1, 1, 1>::maximum_pipeline_control_weight(&stop).is_some());
      assert_eq!(
        ModelTariff::<1, 1, 2>::maximum_pipeline_control_weight(&stop),
        None
      );
    }

    #[test]
    fn preparation_preserves_authority_and_live_baseline_with_unavailable_tariffs() {
      new_test_ext().execute_with(|| {
        System::set_block_number(1);
        let authority = <FixtureAdmissionCertificateAuthority as pallet_deos_actors::AdmissionCertificateAuthorityProvider>::current().unwrap();
        assert_eq!(authority.production_weight_identity, pallet_deos_actors::AdmissionCertificateAuthority::compose_production_weight_identity(
          <FixtureStepControlWeight as pallet_deos_actors::StepControlWeightProvider<pallet_deos_actors::StepOf<Runtime>>>::production_weight_identity().unwrap(),
          <FixtureTaskEffectWeight as pallet_deos_actors::TaskEffectWeightProvider<pallet_deos_actors::TaskOf<Runtime>>>::production_weight_identity().unwrap(),
        ));
        let contract = active_contract(pallet_deos_actors::Trigger::manual(), 1, alloc::vec![step(pallet_deos_actors::Task::StopCycle, pallet_deos_actors::StepErrorPolicy::ContinueNextStep)]);
        assert_eq!(<BoundTariff as PipelineControlWeightProvider<Contract>>::maximum_pipeline_control_weight(&contract), None);
        assert_ok!(Actors::actor_prepass(RuntimeOrigin::none()));
        assert_ok!(Actors::create_system_actor(RuntimeOrigin::root(), ALICE, pallet_deos_actors::Mutability::Mutable, Some(contract.clone())));
        let system_id = pallet_deos_actors::NextActorId::<Runtime>::get() - 1;
        assert_eq!(pallet_deos_actors::ActorContractHeads::<Runtime>::get(system_id).unwrap().header.pipeline_machine_envelope.pipeline_machine_fee_upper, 0);
        assert_ok!(Actors::create_user_actor(RuntimeOrigin::signed(ALICE), pallet_deos_actors::Mutability::Mutable, Some(contract)));
        let user_id = pallet_deos_actors::NextActorId::<Runtime>::get() - 1;
        let user_fee = pallet_deos_actors::ActorContractHeads::<Runtime>::get(user_id).unwrap().header.pipeline_machine_envelope.pipeline_machine_fee_upper;
        assert!(user_fee > 0, "The prepared declaration must not silently replace live fee compilation");
        let sink = Balances::free_balance(FEE_SINK);
        assert_ok!(Actors::manual_trigger(RuntimeOrigin::signed(ALICE), system_id));
        System::set_block_number(2);
        assert_ok!(Actors::actor_prepass(RuntimeOrigin::none()));
        Actors::on_idle(2, Weight::MAX);
        assert_eq!(Actors::actor_identity(system_id).unwrap().cycle_nonce, 1);
        assert_eq!(Balances::free_balance(FEE_SINK), sink);
        assert_eq!(pallet_deos_actors::ActorContractHeads::<Runtime>::get(user_id).unwrap().header.pipeline_machine_envelope.pipeline_machine_fee_upper, user_fee);
        assert_eq!(<FixtureAdmissionCertificateAuthority as pallet_deos_actors::AdmissionCertificateAuthorityProvider>::current(), Some(authority));
        #[cfg(feature = "try-runtime")]
        assert_ok!(Actors::try_state(2));
      });
    }
  }

  #[test]
  fn pipeline_quotes_share_the_global_retry_budget_across_steps() {
    new_test_ext().execute_with(|| {
      System::set_block_number(1);
      let cutoff: u32 = <Runtime as pallet_deos_actors::Config>::MaxConsecutiveFailures::get();
      assert_eq!(cutoff, 2);
      let task = pallet_deos_actors::Task::Transfer {
        to: BOB,
        asset: NATIVE_ASSET,
        amount: pallet_deos_actors::AmountResolution::Fixed(1),
      };
      let single = active_contract(
        pallet_deos_actors::Trigger::manual(),
        1,
        alloc::vec![step(task.clone(), pallet_deos_actors::StepErrorPolicy::ContinueNextStep)],
      );
      let floor: Balance = <Runtime as pallet_deos_actors::Config>::MinUserBalance::get();
      let one_visit = Actors::user_pipeline_machine_capacity_requirement(&single.steps).unwrap() - floor;
      assert!(one_visit > 0);
      for count in 1..=3 {
        for max_attempts in [2, 10] {
          let contract = active_contract(
            pallet_deos_actors::Trigger::manual(),
            1,
            alloc::vec![step(task.clone(), pallet_deos_actors::StepErrorPolicy::RetryLater { max_attempts }); count],
          );
          let expected = one_visit * (count as Balance + Balance::from(cutoff - 1));
          assert_eq!(
            Actors::user_pipeline_machine_capacity_requirement(&contract.steps).unwrap(),
            floor + expected,
            "Only one shared unsuccessful allowance remains beyond the first visits"
          );
          assert_ok!(Actors::create_user_actor(
            RuntimeOrigin::signed(ALICE),
            pallet_deos_actors::Mutability::Mutable,
            Some(contract),
          ));
          let actor_id = pallet_deos_actors::NextActorId::<Runtime>::get() - 1;
          let head = pallet_deos_actors::ActorContractHeads::<Runtime>::get(actor_id).unwrap();
          assert_eq!(head.header.step_count, count as u32);
          assert_eq!(head.header.pipeline_machine_envelope.pipeline_machine_fee_upper, expected);
          assert_eq!(Actors::actor_cost_quote(actor_id).unwrap().prospective_pipeline_fee.unwrap().total_fee, expected);
          assert_ok!(Actors::close_actor(RuntimeOrigin::signed(ALICE), actor_id));
        }
      }
      #[cfg(feature = "try-runtime")]
      assert_ok!(Actors::try_state(1));
    });
  }

  #[test]
  fn zero_step_pipeline_pays_its_complete_committed_service_control() {
    use polkadot_sdk::sp_weights::WeightToFee;
    new_test_ext().execute_with(|| {
      System::set_block_number(1);
      assert_ok!(Actors::actor_prepass(RuntimeOrigin::none()));
      let empty_control = Actors::block_resource_state()
        .unwrap()
        .usage()
        .actor_control_used();
      assert_ok!(Actors::create_user_actor(
        RuntimeOrigin::signed(ALICE),
        pallet_deos_actors::Mutability::Mutable,
        Some(active_contract(
          pallet_deos_actors::Trigger::manual(),
          1,
          alloc::vec![]
        )),
      ));
      let actor_id = pallet_deos_actors::NextActorId::<Runtime>::get() - 1;
      assert_ok!(transfer_and_notify_actor(
        actor_id,
        &ALICE,
        NATIVE_ASSET,
        INITIAL_BALANCE / 4,
      ));
      assert_ok!(Actors::manual_trigger(
        RuntimeOrigin::signed(ALICE),
        actor_id
      ));
      Actors::on_idle(1, Weight::MAX);
      let fees_before = Balances::free_balance(FEE_SINK);
      System::set_block_number(2);
      assert_ok!(Actors::actor_prepass(RuntimeOrigin::none()));
      let cycle_control = Actors::block_resource_state()
        .unwrap()
        .usage()
        .actor_control_used()
        .checked_sub(&empty_control)
        .unwrap();
      let paid = Balances::free_balance(FEE_SINK) - fees_before;
      assert!(cycle_control.ref_time() > 0 && cycle_control.proof_size() > 0);
      assert_eq!(
        paid,
        LinearWeightToFee::weight_to_fee(&cycle_control),
        "Zero-Step Pipeline must price its declared admitted Control exactly once"
      );
      assert_eq!(Actors::actor_identity(actor_id).unwrap().cycle_nonce, 1);
      assert!(Actors::actor_run_state(actor_id).is_none());
      assert_eq!(pallet_deos_actors::ServiceHeader::<Runtime>::get().count, 0);
      assert_eq!(
        Actors::block_resource_state()
          .unwrap()
          .usage()
          .actor_effect_used(),
        Weight::zero()
      );
      Actors::on_idle(2, Weight::MAX);
      assert_eq!(
        Actors::block_resource_state().unwrap().phase(),
        pallet_deos_actors::BlockResourcePhase::Finalizable,
      );
      #[cfg(feature = "try-runtime")]
      assert_ok!(Actors::try_state(2));
    });
  }

  #[test]
  fn independent_runtime_binds_nonzero_run_weights() {
    let suspend = <pallet_deos_actors::weights::SubstrateWeight<Runtime> as pallet_deos_actors::WeightInfo>::run_suspend();
    let cancel = <pallet_deos_actors::weights::SubstrateWeight<Runtime> as pallet_deos_actors::WeightInfo>::run_cancel();
    assert!(suspend.ref_time() > 0 && suspend.proof_size() > 0);
    assert!(cancel.ref_time() > 0 && cancel.proof_size() > 0);
  }

  #[cfg(all(feature = "dex-fixture", feature = "try-runtime"))]
  #[test]
  fn try_state_accepts_a_suspended_independent_actor() {
    new_test_ext().execute_with(|| {
      System::set_block_number(1);
      assert_ok!(Actors::create_system_actor(
        RuntimeOrigin::root(),
        ALICE,
        pallet_deos_actors::Mutability::Mutable,
        Some(active_contract(
          pallet_deos_actors::Trigger::manual(),
          1,
          alloc::vec![temporary_swap_step()],
        )),
      ));
      let actor_id = pallet_deos_actors::NextActorId::<Runtime>::get().saturating_sub(1);
      assert_ok!(transfer_and_notify_actor(
        actor_id,
        &ALICE,
        NATIVE_ASSET,
        1_000
      ));
      assert_ok!(Actors::manual_trigger(
        RuntimeOrigin::signed(ALICE),
        actor_id
      ));
      service_actor_idle(1);
      assert!(
        Actors::actor_run_state(actor_id).is_none(),
        "readiness retains B+1"
      );
      System::set_block_number(2);
      service_actor_idle(2);
      assert!(Actors::actor_run_state(actor_id).is_some());
      assert!(Actors::try_state(2).is_ok());
    });
  }

  #[cfg(not(feature = "dex-fixture"))]
  #[test]
  fn unsupported_adapters_follow_ordinary_step_error_policy() {
    new_test_ext().execute_with(|| {
      System::set_block_number(1);
      let plan = BoundedVec::try_from(alloc::vec![
        pallet_deos_actors::StepOf::<Runtime> {
          precondition: None,
          task: pallet_deos_actors::Task::Stake {
            asset: NATIVE_ASSET,
            amount: pallet_deos_actors::AmountResolution::Fixed(10),
          },
          on_error: pallet_deos_actors::StepErrorPolicy::ContinueNextStep,
        },
        pallet_deos_actors::StepOf::<Runtime> {
          precondition: None,
          task: pallet_deos_actors::Task::Transfer {
            to: BOB,
            asset: NATIVE_ASSET,
            amount: pallet_deos_actors::AmountResolution::Fixed(5),
          },
          on_error: pallet_deos_actors::StepErrorPolicy::AbortCycle,
        },
      ])
      .expect("two-step plan fits");
      let contract = pallet_deos_actors::ActorContract {
        trigger: pallet_deos_actors::Trigger::manual(),
        cooldown_blocks: 0,
        window: None,
        steps: plan,
        on_unfunded: pallet_deos_actors::OnUnfunded::Close,
        close_when: None,
        parked_balance_activation: None,
        funding: pallet_deos_actors::FundingSourcePolicy::AnyVerifiedIngress,
        auto_close_at_cycle_nonce: None,
      };
      prefund_active_contract(ALICE, &contract);
      assert_ok!(Actors::create_user_actor(
        RuntimeOrigin::signed(ALICE),
        pallet_deos_actors::Mutability::Mutable,
        Some(contract),
      ));
      let actor_id = pallet_deos_actors::NextActorId::<Runtime>::get().saturating_sub(1);
      assert_ok!(transfer_and_notify_actor(
        actor_id,
        &ALICE,
        NATIVE_ASSET,
        100_000_000_000,
      ));
      let bob_before = Balances::free_balance(BOB);
      assert_ok!(Actors::manual_trigger(
        RuntimeOrigin::signed(ALICE),
        actor_id
      ));
      run_until_not_running(actor_id);
      assert_eq!(Balances::free_balance(BOB), bob_before.saturating_add(5));
      assert_eq!(
        Actors::active_actor_state(actor_id)
          .expect("actor remains")
          .identity
          .cycle_nonce,
        1
      );
    });
  }

  #[cfg(feature = "dex-fixture")]
  #[test]
  fn exact_output_swap_remains_available_with_a_runtime_adapter() {
    new_test_ext().execute_with(|| {
      System::set_block_number(1);
      let task = pallet_deos_actors::Task::SwapOut {
        asset_out: 1,
        amount_out: pallet_deos_actors::AmountResolution::Fixed(50),
        asset_in: NATIVE_ASSET,
        input_limit: pallet_deos_actors::InputLimit::Absolute(100),
        slippage_tolerance: Perbill::zero(),
      };
      let contract = contract_with_task(pallet_deos_actors::Trigger::manual(), task);
      prefund_active_contract(ALICE, &contract);
      assert_ok!(Actors::create_user_actor(
        RuntimeOrigin::signed(ALICE),
        pallet_deos_actors::Mutability::Mutable,
        Some(contract),
      ));
      let actor_id = pallet_deos_actors::NextActorId::<Runtime>::get().saturating_sub(1);
      assert_ok!(transfer_and_notify_actor(
        actor_id,
        &ALICE,
        NATIVE_ASSET,
        100_000_000_000,
      ));
      let sink_before = Balances::free_balance(DEX_SINK);
      assert_ok!(Actors::manual_trigger(
        RuntimeOrigin::signed(ALICE),
        actor_id
      ));
      service_actor_idle(1);
      assert_eq!(
        Balances::free_balance(DEX_SINK),
        sink_before,
        "readiness retains B+1"
      );
      System::set_block_number(2);
      service_actor_idle(2);
      assert_eq!(
        Balances::free_balance(DEX_SINK),
        sink_before.saturating_add(50)
      );
      assert_eq!(
        Actors::active_actor_state(actor_id)
          .expect("actor remains")
          .identity
          .cycle_nonce,
        1
      );
    });
  }

  #[cfg(not(feature = "dex-fixture"))]
  #[test]
  fn optional_domain_adapters_fail_deterministically() {
    assert_eq!(
      <() as pallet_deos_actors::DexOps<AccountId, AssetId, Balance>>::swap_exact_out(
        pallet_deos_actors::ExecutionContext::new(&ALICE, pallet_deos_actors::ActorType::User),
        NATIVE_ASSET,
        1,
        10,
        10,
        Perbill::zero(),
      ),
      Err(pallet_deos_actors::TaskFailure::permanent(
        DispatchError::Other("DexOps not configured",)
      ))
    );
    assert_eq!(
      <() as pallet_deos_actors::StakingOps<AccountId, AssetId, Balance>>::stake(
        &ALICE,
        NATIVE_ASSET,
        10,
      ),
      Err(pallet_deos_actors::TaskFailure::permanent(
        DispatchError::Other("StakingOps not configured",)
      ))
    );
    assert_eq!(
      <() as pallet_deos_actors::LiquidityOps<AccountId, AssetId, Balance>>::add_liquidity(
        &ALICE,
        NATIVE_ASSET,
        1,
        10,
        10,
        1,
      ),
      Err(pallet_deos_actors::TaskFailure::permanent(
        DispatchError::Other("LiquidityOps not configured",)
      ))
    );
    assert_eq!(
      <() as pallet_deos_actors::LiquidityOps<AccountId, AssetId, Balance>>::remove_liquidity(
        &ALICE,
        NATIVE_ASSET,
        NATIVE_ASSET,
        1,
        10,
        1,
        1,
      ),
      Err(pallet_deos_actors::TaskFailure::permanent(
        DispatchError::Other("LiquidityOps not configured",)
      ))
    );
    assert_eq!(
      <() as pallet_deos_actors::LiquidityOps<AccountId, AssetId, Balance>>::donate_liquidity(
        &ALICE,
        NATIVE_ASSET,
        1,
        10,
        10,
        Perbill::zero(),
      ),
      Err(pallet_deos_actors::TaskFailure::permanent(
        DispatchError::Other("LiquidityOps not configured",)
      ))
    );
  }
}
