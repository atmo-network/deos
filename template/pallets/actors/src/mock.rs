use crate as pallet_deos_actors;
use frame::prelude::*;
use polkadot_sdk::{
  frame_support::{
    PalletId, construct_runtime,
    traits::{ConstU8, ConstU32, ConstU64, ConstU128, Get, Time},
  },
  frame_system::EnsureRoot,
  sp_runtime::{
    BuildStorage, Perbill,
    traits::{BlakeTwo256, IdentityLookup},
  },
  sp_weights::Weight,
};

use alloc::vec;
use core::cell::RefCell;

use crate::{
  ActorType, AssetOps, DexOps, DexSwapOutcome, ExecutionContext, FeeCollector, LiquidityOps,
  StakingOps, TaskFailure,
};

type Block = polkadot_sdk::frame_system::mocking::MockBlock<Test>;
pub type AccountId = u64;
pub type Balance = u128;

pub const ALICE: AccountId = 1;
pub const BOB: AccountId = 2;
pub const CHARLIE: AccountId = 3;

#[derive(
  Clone,
  Copy,
  Debug,
  Default,
  Decode,
  DecodeWithMemTracking,
  Encode,
  Eq,
  Ord,
  PartialEq,
  PartialOrd,
  TypeInfo,
  MaxEncodedLen,
  serde::Serialize,
  serde::Deserialize,
)]
pub enum TestAsset {
  #[default]
  Native,
  Local(u32),
}

construct_runtime!(
  pub enum Test {
    System: polkadot_sdk::frame_system,
    Balances: polkadot_sdk::pallet_balances,
    Actors: pallet_deos_actors,
  }
);

polkadot_sdk::frame_support::parameter_types! {
  pub static TestMaxQueueEntriesScannedPerBlock: u32 = 1024;
}

impl polkadot_sdk::frame_system::Config for Test {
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
  type BlockHashCount = polkadot_sdk::frame_support::traits::ConstU64<250>;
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

impl polkadot_sdk::pallet_balances::Config for Test {
  type MaxLocks = ConstU32<50>;
  type MaxReserves = ();
  type ReserveIdentifier = [u8; 8];
  type Balance = Balance;
  type RuntimeEvent = RuntimeEvent;
  type DustRemoval = ();
  type ExistentialDeposit = ConstU128<1>;
  type AccountStore = System;
  type WeightInfo = ();
  type RuntimeHoldReason = RuntimeHoldReason;
  type RuntimeFreezeReason = RuntimeFreezeReason;
  type DoneSlashHandler = ();
}

pub struct ActorsPalletId;
impl Get<PalletId> for ActorsPalletId {
  fn get() -> PalletId {
    PalletId(*b"actors00")
  }
}

pub struct NativeAsset;
impl Get<TestAsset> for NativeAsset {
  fn get() -> TestAsset {
    TestAsset::Native
  }
}

type TestGenesisActor = (
  crate::ActorId,
  AccountId,
  crate::Mutability,
  crate::ActorContractOf<Test>,
);

thread_local! {
  static GENESIS_ACTOR_SPECS: RefCell<Vec<TestGenesisActor>> = const { RefCell::new(Vec::new()) };
  static CADENCE_TICK_MILLIS: RefCell<u64> = const { RefCell::new(500) };
  static BURNED: RefCell<alloc::collections::BTreeMap<TestAsset, Balance>> =
    RefCell::new(alloc::collections::BTreeMap::new());

  static MINTED: RefCell<alloc::collections::BTreeMap<TestAsset, Balance>> =
    RefCell::new(alloc::collections::BTreeMap::new());

  static POOL_RESERVES: RefCell<alloc::collections::BTreeMap<(TestAsset, TestAsset), (Balance, Balance)>> =
    RefCell::new(alloc::collections::BTreeMap::new());

  static STAKED: RefCell<alloc::collections::BTreeMap<(AccountId, TestAsset), Balance>> =
    RefCell::new(alloc::collections::BTreeMap::new());

  static STAKING_SHARE_BALANCE_READS: RefCell<u32> = const { RefCell::new(0) };
  static WEIGHT_TO_FEE_TRACE: RefCell<Option<Vec<Weight>>> = const { RefCell::new(None) };

  static UNSTAKED: RefCell<alloc::collections::BTreeMap<(AccountId, TestAsset), Balance>> =
    RefCell::new(alloc::collections::BTreeMap::new());

  static DONATED_LIQUIDITY: RefCell<alloc::collections::BTreeMap<(AccountId, TestAsset, TestAsset), (Balance, Balance)>> =
    RefCell::new(alloc::collections::BTreeMap::new());

  static GUARANTEED_ON_IDLE_WEIGHT: RefCell<polkadot_sdk::sp_weights::Weight> =
    RefCell::new(polkadot_sdk::sp_weights::Weight::MAX);
  static BLOCK_RESOURCE_BUDGET_OVERRIDE: RefCell<Option<crate::BlockResourceBudget>> =
    const { RefCell::new(None) };
  static PREPASS_RESOURCE_BUDGET: RefCell<Option<(u64, Result<crate::BlockResourceBudget, crate::BlockResourceError>)>> =
    const { RefCell::new(None) };
  static PREPASS_RESOURCE_BUDGET_READS: RefCell<u32> = const { RefCell::new(0) };
  #[cfg(feature = "runtime-benchmarks")]
  static ADMISSION_AUTHORITY_CALLS: RefCell<u32> = const { RefCell::new(0) };
  #[cfg(feature = "runtime-benchmarks")]
  static ASSET_BALANCE_READ_TRACE: RefCell<Option<Vec<(AccountId, TestAsset)>>> = const { RefCell::new(None) };
  static STEP_CONTROL_ACTUAL_WEIGHT_OVERRIDE: RefCell<Option<polkadot_sdk::sp_weights::Weight>> =
    RefCell::new(None);
  static LAST_STEP_CONTROL_EXECUTION: RefCell<Option<crate::StepControlExecution>> =
    RefCell::new(None);
  static MISSING_STEP_CONTROL_ACTUAL_WEIGHT: RefCell<bool> = RefCell::new(false);
  static MISSING_BEHAVIOR_CONTROL_WEIGHT: RefCell<bool> = RefCell::new(false);
  static BEHAVIOR_CONTROL_MAXIMUM_OVERRIDE: RefCell<Option<Weight>> = const { RefCell::new(None) };
  static MISSING_BEHAVIOR_CLOSE_WEIGHT: RefCell<bool> = RefCell::new(false);
  static MISSING_BEHAVIOR_INSPECTION_WEIGHT: RefCell<bool> = RefCell::new(false);
  // The production certificate authority always reports a prepared behavior lifecycle weight, so
  // the mock default matches it; tests that model an unprepared host disable it explicitly.
  static PREPARED_BEHAVIOR_LIFECYCLE_WEIGHT: RefCell<bool> = const { RefCell::new(true) };
  static PREPARED_FINANCIAL_WAIT_WEIGHTS: RefCell<bool> = RefCell::new(false);
  static PREPARED_FINANCIAL_WAIT_DUE_WEIGHT: RefCell<bool> = RefCell::new(false);
  static PREPARED_FINANCIAL_WAIT_SERVICE_WEIGHT: RefCell<bool> = RefCell::new(false);
  static PREPARED_FINANCIAL_WAIT_INGRESS_WEIGHT: RefCell<bool> = RefCell::new(false);
  static PREPARED_AT_TIME_BACKING: RefCell<bool> = RefCell::new(false);
  static SERVICE_REFUSAL_COMPLETION_WEIGHT: RefCell<Option<Weight>> = const { RefCell::new(None) };
  static ADMISSION_AUTHORITY_OVERRIDE: RefCell<Option<crate::AdmissionCertificateAuthority>> =
    const { RefCell::new(None) };
  static ADMISSION_AUTHORITY_UNAVAILABLE: RefCell<bool> = const { RefCell::new(false) };
  static USER_IDENTITY_CAPACITY: RefCell<Option<u32>> = const { RefCell::new(None) };
  static USER_CAPACITY_AUTHORITY: RefCell<Option<crate::AdmissionCertificateAuthority>> = const { RefCell::new(None) };
  static FINANCIAL_RETURN_BACKING: RefCell<TestFinancialReturnBacking> =
    RefCell::new(TestFinancialReturnBacking::Unavailable);
  static DECLARATIVE_LIFECYCLE_GATE: core::cell::Cell<bool> = const { core::cell::Cell::new(true) };
  static TASK_EFFECT_ACTUAL_WEIGHT_OVERRIDE: RefCell<Option<polkadot_sdk::sp_weights::Weight>> =
    RefCell::new(None);
  static MISSING_TASK_EFFECT_ACTUAL_WEIGHT: RefCell<bool> = RefCell::new(false);
  static FEE_COLLECTIONS: RefCell<alloc::vec::Vec<Balance>> = RefCell::new(alloc::vec::Vec::new());
  static FEE_COLLECTION_HOOK: RefCell<Option<alloc::boxed::Box<dyn FnOnce()>>> =
    const { RefCell::new(None) };
  static SYSTEM_VALIDATION_HOOK: RefCell<Option<alloc::boxed::Box<dyn FnOnce()>>> =
    const { RefCell::new(None) };
  static BALANCE_READ_HOOK: RefCell<Option<alloc::boxed::Box<dyn FnOnce()>>> =
    const { RefCell::new(None) };
  static FAIL_CREATE_CHECKPOINT: RefCell<bool> = RefCell::new(false);
  static FAIL_FEE_SINK_TRANSFER: RefCell<bool> = RefCell::new(false);
  static FAIL_FEE_SINK_TRANSFER_FROM: RefCell<Option<AccountId>> = RefCell::new(None);
  static FAIL_TRANSFER_TO: RefCell<Option<(AccountId, crate::RetryClass)>> = RefCell::new(None);
  static ASSET_MINIMUM_BALANCE: RefCell<Balance> = RefCell::new(1);
  static OBSERVATIONS: RefCell<
    alloc::collections::BTreeMap<u32, crate::ScalarObservationState<u64>>,
  > = RefCell::new(alloc::collections::BTreeMap::new());
  static FAIL_DEX_AFTER_INPUT_TRANSFER: RefCell<bool> = RefCell::new(false);
  static TEMPORARY_DEX_FAILURE: RefCell<bool> = RefCell::new(false);
  static TEMPORARY_ADD_LIQUIDITY_FAILURE: RefCell<bool> = RefCell::new(false);
  static INVALID_LIQUIDITY_OUTCOME: RefCell<bool> = RefCell::new(false);
  static LAST_DEX_ACTORS_TYPE: RefCell<Option<ActorType>> = RefCell::new(None);
  static MAX_CONSECUTIVE_FAILURES: RefCell<u32> = RefCell::new(3);
  static FAIL_STAKING_OPS: RefCell<bool> = RefCell::new(false);
  static FAIL_STAKING_AFTER_BURN: RefCell<bool> = RefCell::new(false);
  static STAKING_NATIVE_CHARGE: RefCell<Balance> = const { RefCell::new(0) };
  static STAKING_SHARE_ASSET_AVAILABLE: RefCell<bool> = RefCell::new(true);
  static FAIL_ADD_LIQUIDITY_AFTER_FIRST_DEBIT: RefCell<bool> = RefCell::new(false);
  static FAIL_REMOVE_LIQUIDITY_AFTER_FIRST_CREDIT: RefCell<bool> = RefCell::new(false);
  static FAIL_LIQUIDITY_DONATION_OPS: RefCell<bool> = RefCell::new(false);
  static FAIL_LIQUIDITY_DONATION_AFTER_FIRST_BURN: RefCell<bool> = RefCell::new(false);
  static LP_PAIR_BY_TOKEN: RefCell<alloc::collections::BTreeMap<TestAsset, (TestAsset, TestAsset)>> =
    RefCell::new(alloc::collections::BTreeMap::new());
  static RESERVED_SOVEREIGN_ACCOUNTS: RefCell<alloc::collections::BTreeSet<AccountId>> =
    RefCell::new(alloc::collections::BTreeSet::new());
  #[cfg(feature = "runtime-benchmarks")]
  static BENCHMARK_INGRESS: RefCell<Option<(AccountId, AccountId, Balance)>> = RefCell::new(None);
  #[cfg(feature = "runtime-benchmarks")]
  static BENCHMARK_ASSET_OPS_INGRESS: RefCell<bool> = RefCell::new(false);
  #[cfg(feature = "runtime-benchmarks")]
  static BENCHMARK_OBSERVATION_REVISIONS: RefCell<alloc::collections::BTreeMap<u32, u64>> =
    RefCell::new(alloc::collections::BTreeMap::new());
}

pub fn set_asset_minimum_balance(amount: Balance) {
  ASSET_MINIMUM_BALANCE.with(|value| *value.borrow_mut() = amount);
}

pub fn set_reserved_sovereign_account(account: AccountId) {
  RESERVED_SOVEREIGN_ACCOUNTS.with(|set| {
    set.borrow_mut().insert(account);
  });
}
pub fn set_observation(feed: u32, state: crate::ScalarObservationState<u64>) {
  OBSERVATIONS.with(|values| {
    values.borrow_mut().insert(feed, state);
  });
}

pub fn set_pool_reserves(
  asset_a: TestAsset,
  asset_b: TestAsset,
  reserve_a: Balance,
  reserve_b: Balance,
) {
  let key = if asset_a <= asset_b {
    (asset_a, asset_b)
  } else {
    (asset_b, asset_a)
  };
  let (ra, rb) = if asset_a <= asset_b {
    (reserve_a, reserve_b)
  } else {
    (reserve_b, reserve_a)
  };
  POOL_RESERVES.with(|p| p.borrow_mut().insert(key, (ra, rb)));
}

pub fn register_lp_pair(lp_asset: TestAsset, asset_a: TestAsset, asset_b: TestAsset) {
  LP_PAIR_BY_TOKEN.with(|pairs| pairs.borrow_mut().insert(lp_asset, (asset_a, asset_b)));
}

pub fn reset_mock_adapters() {
  CADENCE_TICK_MILLIS.with(|value| *value.borrow_mut() = 500);
  #[cfg(feature = "runtime-benchmarks")]
  ASSET_BALANCE_READ_TRACE.with(|trace| *trace.borrow_mut() = None);
  #[cfg(feature = "runtime-benchmarks")]
  BENCHMARK_OBSERVATION_REVISIONS.with(|revisions| revisions.borrow_mut().clear());
  let _ = polkadot_sdk::sp_io::storage::clear_prefix(b"mock-asset-balance", None);
  BURNED.with(|b| b.borrow_mut().clear());
  MINTED.with(|b| b.borrow_mut().clear());
  POOL_RESERVES.with(|b| b.borrow_mut().clear());
  STAKED.with(|b| b.borrow_mut().clear());
  STAKING_SHARE_BALANCE_READS.with(|reads| *reads.borrow_mut() = 0);
  UNSTAKED.with(|b| b.borrow_mut().clear());
  DONATED_LIQUIDITY.with(|b| b.borrow_mut().clear());
  GUARANTEED_ON_IDLE_WEIGHT.with(|v| *v.borrow_mut() = polkadot_sdk::sp_weights::Weight::MAX);
  BLOCK_RESOURCE_BUDGET_OVERRIDE.with(|v| *v.borrow_mut() = None);
  PREPASS_RESOURCE_BUDGET.with(|v| *v.borrow_mut() = None);
  PREPASS_RESOURCE_BUDGET_READS.with(|v| *v.borrow_mut() = 0);
  STEP_CONTROL_ACTUAL_WEIGHT_OVERRIDE.with(|v| *v.borrow_mut() = None);
  LAST_STEP_CONTROL_EXECUTION.with(|v| *v.borrow_mut() = None);
  MISSING_STEP_CONTROL_ACTUAL_WEIGHT.with(|v| *v.borrow_mut() = false);
  MISSING_BEHAVIOR_CONTROL_WEIGHT.with(|v| *v.borrow_mut() = false);
  BEHAVIOR_CONTROL_MAXIMUM_OVERRIDE.with(|v| *v.borrow_mut() = None);
  MISSING_BEHAVIOR_CLOSE_WEIGHT.with(|v| *v.borrow_mut() = false);
  MISSING_BEHAVIOR_INSPECTION_WEIGHT.with(|v| *v.borrow_mut() = false);
  PREPARED_BEHAVIOR_LIFECYCLE_WEIGHT.with(|v| *v.borrow_mut() = true);
  PREPARED_FINANCIAL_WAIT_WEIGHTS.with(|v| *v.borrow_mut() = false);
  PREPARED_FINANCIAL_WAIT_DUE_WEIGHT.with(|v| *v.borrow_mut() = false);
  PREPARED_FINANCIAL_WAIT_SERVICE_WEIGHT.with(|v| *v.borrow_mut() = false);
  PREPARED_FINANCIAL_WAIT_INGRESS_WEIGHT.with(|v| *v.borrow_mut() = false);
  PREPARED_AT_TIME_BACKING.with(|v| *v.borrow_mut() = false);
  SERVICE_REFUSAL_COMPLETION_WEIGHT.with(|v| *v.borrow_mut() = None);
  ADMISSION_AUTHORITY_OVERRIDE.with(|v| *v.borrow_mut() = None);
  ADMISSION_AUTHORITY_UNAVAILABLE.with(|v| *v.borrow_mut() = false);
  USER_IDENTITY_CAPACITY.with(|v| {
    *v.borrow_mut() = Some(
      <<Test as crate::Config>::MaxActorIdentities as polkadot_sdk::frame_support::traits::Get<
        u32,
      >>::get(),
    )
  });
  USER_CAPACITY_AUTHORITY.with(|v| *v.borrow_mut() = None);
  FINANCIAL_RETURN_BACKING.with(|v| *v.borrow_mut() = TestFinancialReturnBacking::Unavailable);
  DECLARATIVE_LIFECYCLE_GATE.with(|v| v.set(true));
  TASK_EFFECT_ACTUAL_WEIGHT_OVERRIDE.with(|v| *v.borrow_mut() = None);
  MISSING_TASK_EFFECT_ACTUAL_WEIGHT.with(|v| *v.borrow_mut() = false);
  FEE_COLLECTIONS.with(|v| v.borrow_mut().clear());
  FEE_COLLECTION_HOOK.with(|v| *v.borrow_mut() = None);
  BALANCE_READ_HOOK.with(|v| *v.borrow_mut() = None);
  SYSTEM_VALIDATION_HOOK.with(|v| *v.borrow_mut() = None);
  FAIL_CREATE_CHECKPOINT.with(|v| *v.borrow_mut() = false);
  FAIL_FEE_SINK_TRANSFER.with(|v| *v.borrow_mut() = false);
  FAIL_FEE_SINK_TRANSFER_FROM.with(|v| *v.borrow_mut() = None);
  FAIL_TRANSFER_TO.with(|v| *v.borrow_mut() = None);
  ASSET_MINIMUM_BALANCE.with(|v| *v.borrow_mut() = 1);
  OBSERVATIONS.with(|values| values.borrow_mut().clear());
  FAIL_DEX_AFTER_INPUT_TRANSFER.with(|v| *v.borrow_mut() = false);
  TEMPORARY_DEX_FAILURE.with(|v| *v.borrow_mut() = false);
  TEMPORARY_ADD_LIQUIDITY_FAILURE.with(|v| *v.borrow_mut() = false);
  INVALID_LIQUIDITY_OUTCOME.with(|v| *v.borrow_mut() = false);
  LAST_DEX_ACTORS_TYPE.with(|value| *value.borrow_mut() = None);
  MAX_CONSECUTIVE_FAILURES.with(|v| *v.borrow_mut() = 3);
  FAIL_STAKING_OPS.with(|v| *v.borrow_mut() = false);
  FAIL_STAKING_AFTER_BURN.with(|v| *v.borrow_mut() = false);
  STAKING_NATIVE_CHARGE.with(|v| *v.borrow_mut() = 0);
  STAKING_SHARE_ASSET_AVAILABLE.with(|v| *v.borrow_mut() = true);
  FAIL_ADD_LIQUIDITY_AFTER_FIRST_DEBIT.with(|v| *v.borrow_mut() = false);
  FAIL_REMOVE_LIQUIDITY_AFTER_FIRST_CREDIT.with(|v| *v.borrow_mut() = false);
  FAIL_LIQUIDITY_DONATION_OPS.with(|v| *v.borrow_mut() = false);
  FAIL_LIQUIDITY_DONATION_AFTER_FIRST_BURN.with(|v| *v.borrow_mut() = false);
  #[cfg(feature = "runtime-benchmarks")]
  {
    BENCHMARK_INGRESS.with(|event| *event.borrow_mut() = None);
    BENCHMARK_ASSET_OPS_INGRESS.with(|enabled| *enabled.borrow_mut() = false);
  }
}

pub fn staking_share_balance_reads() -> u32 {
  STAKING_SHARE_BALANCE_READS.with(|reads| *reads.borrow())
}

pub struct MockObservationProvider;
impl crate::ObservationProvider<u32, u64> for MockObservationProvider {
  fn current(feed: &u32) -> crate::CanonicalObservationState {
    match Self::observe(feed, 0, u32::MAX) {
      crate::ScalarObservationState::Fresh { value, .. } => {
        #[cfg(feature = "runtime-benchmarks")]
        let revision = BENCHMARK_OBSERVATION_REVISIONS
          .with(|revisions| revisions.borrow().get(feed).copied().unwrap_or(1));
        #[cfg(not(feature = "runtime-benchmarks"))]
        let revision = 1;
        crate::CanonicalObservationState::Available { value, revision }
      }
      crate::ScalarObservationState::Uninitialized => {
        crate::CanonicalObservationState::Uninitialized
      }
      crate::ScalarObservationState::Unavailable | crate::ScalarObservationState::Stale => {
        crate::CanonicalObservationState::Unavailable
      }
    }
  }

  fn observe(feed: &u32, _: u64, _: u32) -> crate::ScalarObservationState<u64> {
    OBSERVATIONS.with(|values| {
      values
        .borrow()
        .get(feed)
        .copied()
        .unwrap_or(crate::ScalarObservationState::Unavailable)
    })
  }
}

pub struct MockSystemValidator;

impl<Contract> crate::SystemActorContractValidator<Contract> for MockSystemValidator {
  fn validate(_: crate::ActorId, _: &Contract) -> DispatchResult {
    let hook = SYSTEM_VALIDATION_HOOK.with(|value| value.borrow_mut().take());
    if let Some(hook) = hook {
      hook();
    }
    Ok(())
  }
}

pub fn set_system_validation_hook(hook: impl FnOnce() + 'static) {
  SYSTEM_VALIDATION_HOOK.with(|value| *value.borrow_mut() = Some(alloc::boxed::Box::new(hook)));
}

pub struct MockFeeCollector;
impl FeeCollector<AccountId, TestAsset, Balance> for MockFeeCollector {
  fn collect_fee(
    payer: &AccountId,
    fee_sink: &AccountId,
    native_asset: TestAsset,
    amount: Balance,
  ) -> DispatchResult {
    FEE_COLLECTIONS.with(|collections| collections.borrow_mut().push(amount));
    MockAssetOps::transfer(payer, fee_sink, native_asset, amount)
      .map_err(|failure| failure.error)?;
    // Drop the borrow before a callback that may itself use the collector.
    let hook = FEE_COLLECTION_HOOK.with(|value| value.borrow_mut().take());
    if let Some(hook) = hook {
      hook();
    }
    Ok(())
  }
}

pub struct MockAssetOps;

pub struct MockFinancialWaitBacking;

/// Switchable opt-in declarative lifecycle gate. Enabled for tests so the new surface is reachable;
/// `set_declarative_lifecycle_gate(false)` reproduces the refusing default host.
pub struct MockDeclarativeLifecycleGate;

impl crate::DeclarativeLifecycleGate for MockDeclarativeLifecycleGate {
  fn enabled() -> bool {
    DECLARATIVE_LIFECYCLE_GATE.with(|v| v.get())
  }

  fn closing_intent_control() -> Option<Weight> {
    // Synthetic two-axis declaration for the mock host, not a production tariff.
    Some(Weight::from_parts(200_000_000, 32_000))
  }

  fn settlement_sample_control() -> Option<Weight> {
    Some(Weight::from_parts(50_000_000, 8_000))
  }

  fn cancel_run_additional_weight() -> Option<Weight> {
    Some(Weight::from_parts(1_500_000_000, 120_000))
  }
}

pub fn set_declarative_lifecycle_gate(enabled: bool) {
  DECLARATIVE_LIFECYCLE_GATE.with(|v| v.set(enabled));
}

#[derive(Clone, Copy, PartialEq)]
pub enum TestFinancialReturnBacking {
  Unavailable,
  Prepaid,
  SignedProducer,
  ActorCustody,
}

pub fn set_financial_return_backing(mode: TestFinancialReturnBacking) {
  FINANCIAL_RETURN_BACKING.with(|v| *v.borrow_mut() = mode);
}

pub fn financial_return_backings() -> alloc::vec::Vec<(crate::FinancialWaitReceipt, Balance)> {
  polkadot_sdk::sp_io::storage::get(b"mock-financial-return-backings")
    .and_then(|encoded| Decode::decode(&mut &encoded[..]).ok())
    .unwrap_or_default()
}

impl crate::FinancialWaitBackingProvider<AccountId, Balance> for MockFinancialWaitBacking {
  fn secure_at_time_installation(
    owner: &AccountId,
    actor: crate::ActorRef,
    semantic_contract_id: [u8; 32],
    minimum_fee: Balance,
  ) -> DispatchResult {
    if !PREPARED_AT_TIME_BACKING.with(|enabled| *enabled.borrow()) {
      return Err(polkadot_sdk::sp_runtime::DispatchError::Other(
        "AtTime financial-wait backing unavailable",
      ));
    }
    MockFeeCollector::collect_fee(owner, &TestFeeSink::get(), TestAsset::Native, minimum_fee)?;
    polkadot_sdk::sp_io::storage::set(
      &at_time_backing_key(actor, semantic_contract_id),
      &minimum_fee.encode(),
    );
    Ok(())
  }

  fn secure_funded_ingress_return(
    source: Option<&AccountId>,
    provenance: Option<&crate::FundingProvenance>,
    receipt: crate::FinancialWaitReceipt,
    minimum_fee: Balance,
  ) -> DispatchResult {
    let mode = FINANCIAL_RETURN_BACKING.with(|v| *v.borrow());
    if mode == TestFinancialReturnBacking::Unavailable {
      return Err(polkadot_sdk::sp_runtime::DispatchError::Other(
        "Return backing unavailable",
      ));
    }
    if matches!(
      mode,
      TestFinancialReturnBacking::SignedProducer | TestFinancialReturnBacking::ActorCustody
    ) {
      let payer = if mode == TestFinancialReturnBacking::ActorCustody {
        crate::Pallet::<Test>::actor_identity(receipt.actor.actor_id)
          .unwrap()
          .sovereign_account
      } else {
        *source
          .filter(|_| provenance == Some(&crate::FundingProvenance::Signed))
          .ok_or(polkadot_sdk::sp_runtime::DispatchError::Other(
            "Signed producer required",
          ))?
      };
      MockAssetOps::transfer(&payer, &TestFeeSink::get(), TestAsset::Native, minimum_fee)
        .map_err(|failure| failure.error)?;
    }
    let mut backing = financial_return_backings();
    backing.push((receipt, minimum_fee));
    polkadot_sdk::sp_io::storage::set(b"mock-financial-return-backings", &backing.encode());
    Ok(())
  }
}

pub fn at_time_backing_key(
  actor: crate::ActorRef,
  semantic_contract_id: [u8; 32],
) -> alloc::vec::Vec<u8> {
  (b"mock-at-time-backing", actor, semantic_contract_id).encode()
}

impl MockAssetOps {
  fn asset_balance_key(who: &AccountId, asset: TestAsset) -> alloc::vec::Vec<u8> {
    (b"mock-asset-balance", who, asset).encode()
  }

  fn stored_asset_balance(who: &AccountId, asset: TestAsset) -> Option<Balance> {
    polkadot_sdk::sp_io::storage::get(&Self::asset_balance_key(who, asset))
      .map(|encoded| Balance::decode(&mut &encoded[..]).expect("mock balance is encoded Balance"))
  }

  fn store_asset_balance(who: &AccountId, asset: TestAsset, balance: Balance) {
    // Keep zero entries: account existence is distinct from spendable balance.
    polkadot_sdk::sp_io::storage::set(&Self::asset_balance_key(who, asset), &balance.encode());
  }
}

#[cfg(feature = "runtime-benchmarks")]
impl MockAssetOps {
  fn frozen_account_key(who: &AccountId, asset: TestAsset) -> alloc::vec::Vec<u8> {
    (b"mock-asset-account-freeze", who, asset).encode()
  }

  fn minimum_balance_key(asset: TestAsset) -> alloc::vec::Vec<u8> {
    (b"mock-asset-minimum-balance", asset).encode()
  }

  fn account_is_frozen(who: &AccountId, asset: TestAsset) -> bool {
    polkadot_sdk::sp_io::storage::exists(&Self::frozen_account_key(who, asset))
  }
}

impl AssetOps<AccountId, TestAsset, Balance> for MockAssetOps {
  fn transfer(
    from: &AccountId,
    to: &AccountId,
    asset: TestAsset,
    amount: Balance,
  ) -> Result<(), TaskFailure> {
    #[cfg(feature = "runtime-benchmarks")]
    if amount > 0 && Self::account_is_frozen(from, asset) {
      return Err(DispatchError::Token(polkadot_sdk::sp_runtime::TokenError::Frozen).into());
    }
    if let Some((target, retry)) = FAIL_TRANSFER_TO.with(|target| *target.borrow())
      && target == *to
    {
      return Err(crate::TaskFailure {
        error: DispatchError::Other("MockTransferTargetFailed"),
        retry,
      });
    }
    match asset {
      TestAsset::Native => {
        if *to == TestFeeSink::get()
          && (FAIL_FEE_SINK_TRANSFER.with(|v| *v.borrow())
            || FAIL_FEE_SINK_TRANSFER_FROM.with(|v| *v.borrow() == Some(*from)))
        {
          return Err(DispatchError::Other("MockFeeSinkTransferFailed").into());
        }
        use polkadot_sdk::frame_support::traits::Currency;
        <Balances as Currency<AccountId>>::transfer(
          from,
          to,
          amount,
          polkadot_sdk::frame_support::traits::ExistenceRequirement::AllowDeath,
        )?;
      }
      _ => {
        let src = Self::stored_asset_balance(from, asset).unwrap_or(0);
        if src < amount {
          return Err(
            DispatchError::Token(polkadot_sdk::sp_runtime::TokenError::FundsUnavailable).into(),
          );
        }
        Self::store_asset_balance(from, asset, src - amount);
        // Read after debit so self-transfer retains the original balance.
        let dst = Self::stored_asset_balance(to, asset).unwrap_or(0);
        Self::store_asset_balance(to, asset, dst + amount);
      }
    }
    #[cfg(feature = "runtime-benchmarks")]
    if BENCHMARK_ASSET_OPS_INGRESS.with(|enabled| *enabled.borrow()) {
      if let Some(actor_id) = crate::SovereignIndex::<Test>::get(to) {
        crate::Pallet::<Test>::notify_address_event(actor_id, asset, amount, from)?;
      }
    }
    Ok(())
  }

  fn burn(who: &AccountId, asset: TestAsset, amount: Balance) -> Result<(), TaskFailure> {
    #[cfg(feature = "runtime-benchmarks")]
    if amount > 0 && Self::account_is_frozen(who, asset) {
      return Err(DispatchError::Token(polkadot_sdk::sp_runtime::TokenError::Frozen).into());
    }
    match asset {
      TestAsset::Native => {
        use polkadot_sdk::frame_support::traits::Currency;
        let (_, remainder) = <Balances as Currency<AccountId>>::slash(who, amount);
        if remainder > 0 {
          return Err(
            DispatchError::Token(polkadot_sdk::sp_runtime::TokenError::FundsUnavailable).into(),
          );
        }
        Ok(())
      }
      _ => {
        let bal = Self::stored_asset_balance(who, asset).unwrap_or(0);
        if bal < amount {
          return Err(
            DispatchError::Token(polkadot_sdk::sp_runtime::TokenError::FundsUnavailable).into(),
          );
        }
        Self::store_asset_balance(who, asset, bal - amount);
        BURNED.with(|br| {
          let mut bm = br.borrow_mut();
          let prev = bm.get(&asset).copied().unwrap_or(0);
          bm.insert(asset, prev + amount);
        });
        Ok(())
      }
    }
  }

  fn mint(to: &AccountId, asset: TestAsset, amount: Balance) -> Result<(), TaskFailure> {
    match asset {
      TestAsset::Native => {
        use polkadot_sdk::frame_support::traits::Currency;
        let _ = <Balances as Currency<AccountId>>::deposit_creating(to, amount);
      }
      _ => {
        let bal = Self::stored_asset_balance(to, asset).unwrap_or(0);
        Self::store_asset_balance(to, asset, bal + amount);
        MINTED.with(|m| {
          let mut mm = m.borrow_mut();
          let prev = mm.get(&asset).copied().unwrap_or(0);
          mm.insert(asset, prev + amount);
        });
      }
    }
    #[cfg(feature = "runtime-benchmarks")]
    if BENCHMARK_ASSET_OPS_INGRESS.with(|enabled| *enabled.borrow())
      && let Some(actor_id) = crate::SovereignIndex::<Test>::get(to)
    {
      crate::Pallet::<Test>::notify_address_event_without_source(actor_id, asset, amount)?;
    }
    Ok(())
  }

  fn balance(who: &AccountId, asset: TestAsset) -> Balance {
    let hook = BALANCE_READ_HOOK.with(|value| value.borrow_mut().take());
    if let Some(hook) = hook {
      hook();
    }
    #[cfg(feature = "runtime-benchmarks")]
    ASSET_BALANCE_READ_TRACE.with(|trace| {
      if let Some(reads) = trace.borrow_mut().as_mut() {
        reads.push((*who, asset));
      }
    });
    #[cfg(feature = "runtime-benchmarks")]
    if Self::account_is_frozen(who, asset) {
      return 0;
    }
    match asset {
      TestAsset::Native => {
        use polkadot_sdk::frame_support::traits::{
          fungible::Inspect as NativeInspect,
          tokens::{Fortitude, Preservation},
        };
        <Balances as NativeInspect<AccountId>>::reducible_balance(
          who,
          Preservation::Expendable,
          Fortitude::Polite,
        )
      }
      _ => Self::stored_asset_balance(who, asset).unwrap_or(0),
    }
  }

  fn total_balance(who: &AccountId, asset: TestAsset) -> Balance {
    match asset {
      TestAsset::Native => {
        use polkadot_sdk::frame_support::traits::fungible::Inspect as NativeInspect;
        <Balances as NativeInspect<AccountId>>::total_balance(who)
      }
      _ => Self::stored_asset_balance(who, asset).unwrap_or(0),
    }
  }

  fn minimum_balance(_asset: TestAsset) -> Balance {
    #[cfg(feature = "runtime-benchmarks")]
    if let Some(encoded) = polkadot_sdk::sp_io::storage::get(&Self::minimum_balance_key(_asset)) {
      return Balance::decode(&mut &encoded[..]).expect("mock asset minimum is encoded Balance");
    }
    ASSET_MINIMUM_BALANCE.with(|value| *value.borrow())
  }

  fn preflight_transfer(
    from: &AccountId,
    to: &AccountId,
    asset: TestAsset,
    amount: Balance,
  ) -> Result<(), TaskFailure> {
    if amount == 0 {
      return Ok(());
    }
    #[cfg(feature = "runtime-benchmarks")]
    if Self::account_is_frozen(from, asset) {
      return Err(DispatchError::Token(polkadot_sdk::sp_runtime::TokenError::Frozen).into());
    }
    if asset == TestAsset::Native {
      use polkadot_sdk::frame_support::traits::{
        fungible::Inspect as NativeInspect, tokens::Provenance,
      };
      <Balances as NativeInspect<AccountId>>::can_withdraw(from, amount)
        .into_result(false)
        .map_err(TaskFailure::permanent)?;
      return <Balances as NativeInspect<AccountId>>::can_deposit(to, amount, Provenance::Extant)
        .into_result()
        .map_err(|_| TaskFailure::temporary(crate::Error::<Test>::RecipientDepositUnavailable));
    }
    let source = Self::stored_asset_balance(from, asset).unwrap_or(0);
    if source < amount {
      return Err(TaskFailure::permanent(DispatchError::Token(
        polkadot_sdk::sp_runtime::TokenError::FundsUnavailable,
      )));
    }
    let recipient = Self::stored_asset_balance(to, asset).unwrap_or(0);
    if recipient == 0 && amount < Self::minimum_balance(asset) {
      return Err(TaskFailure::temporary(
        crate::Error::<Test>::RecipientDepositUnavailable,
      ));
    }
    Ok(())
  }
}

pub fn staked_balance(who: AccountId, asset: TestAsset) -> Balance {
  STAKED.with(|s| s.borrow().get(&(who, asset)).copied().unwrap_or(0))
}

pub fn unstaked_shares(who: AccountId, asset: TestAsset) -> Balance {
  UNSTAKED.with(|s| s.borrow().get(&(who, asset)).copied().unwrap_or(0))
}

pub fn donated_liquidity(
  who: AccountId,
  asset_a: TestAsset,
  asset_b: TestAsset,
) -> (Balance, Balance) {
  DONATED_LIQUIDITY.with(|d| {
    d.borrow()
      .get(&(who, asset_a, asset_b))
      .copied()
      .unwrap_or((0, 0))
  })
}

pub fn set_fail_transfer_to(target: Option<AccountId>) {
  FAIL_TRANSFER_TO.with(|value| {
    *value.borrow_mut() = target.map(|account| (account, crate::RetryClass::Permanent))
  });
}

pub fn set_temporary_transfer_failure_to(target: Option<AccountId>) {
  FAIL_TRANSFER_TO.with(|value| {
    *value.borrow_mut() = target.map(|account| (account, crate::RetryClass::Temporary))
  });
}

pub fn set_fail_dex_after_input_transfer(value: bool) {
  FAIL_DEX_AFTER_INPUT_TRANSFER.with(|v| *v.borrow_mut() = value);
}

pub fn set_temporary_dex_failure(value: bool) {
  TEMPORARY_DEX_FAILURE.with(|v| *v.borrow_mut() = value);
}

pub fn set_temporary_add_liquidity_failure(value: bool) {
  TEMPORARY_ADD_LIQUIDITY_FAILURE.with(|v| *v.borrow_mut() = value);
}

pub fn set_invalid_liquidity_outcome(value: bool) {
  INVALID_LIQUIDITY_OUTCOME.with(|v| *v.borrow_mut() = value);
}

pub fn last_dex_actor_type() -> Option<ActorType> {
  LAST_DEX_ACTORS_TYPE.with(|value| *value.borrow())
}

pub fn set_max_consecutive_failures(value: u32) {
  MAX_CONSECUTIVE_FAILURES.with(|maximum| *maximum.borrow_mut() = value);
}

pub fn set_fail_staking_ops(value: bool) {
  FAIL_STAKING_OPS.with(|v| *v.borrow_mut() = value);
}

pub fn set_fail_staking_after_burn(value: bool) {
  FAIL_STAKING_AFTER_BURN.with(|v| *v.borrow_mut() = value);
}

pub fn set_staking_native_charge(value: Balance) {
  STAKING_NATIVE_CHARGE.with(|charge| *charge.borrow_mut() = value);
}

#[cfg(feature = "runtime-benchmarks")]
pub fn set_staking_share_asset_available(value: bool) {
  STAKING_SHARE_ASSET_AVAILABLE.with(|v| *v.borrow_mut() = value);
}

pub fn set_fail_add_liquidity_after_first_debit(value: bool) {
  FAIL_ADD_LIQUIDITY_AFTER_FIRST_DEBIT.with(|v| *v.borrow_mut() = value);
}

pub fn set_fail_remove_liquidity_after_first_credit(value: bool) {
  FAIL_REMOVE_LIQUIDITY_AFTER_FIRST_CREDIT.with(|v| *v.borrow_mut() = value);
}

pub fn set_fail_liquidity_donation_ops(value: bool) {
  FAIL_LIQUIDITY_DONATION_OPS.with(|v| *v.borrow_mut() = value);
}

pub fn set_fail_liquidity_donation_after_first_burn(value: bool) {
  FAIL_LIQUIDITY_DONATION_AFTER_FIRST_BURN.with(|v| *v.borrow_mut() = value);
}

pub struct MockDexOps;

impl DexOps<AccountId, TestAsset, Balance> for MockDexOps {
  fn swap_exact_in(
    context: ExecutionContext<'_, AccountId>,
    asset_in: TestAsset,
    asset_out: TestAsset,
    amount_in: Balance,
    slippage_tolerance: Perbill,
  ) -> Result<DexSwapOutcome<Balance>, TaskFailure> {
    let who = context.actor;
    LAST_DEX_ACTORS_TYPE.with(|value| *value.borrow_mut() = Some(context.actor_type));
    let (ri, ro) = Self::get_reserves(asset_in, asset_out)?;
    let amount_out = amount_in.saturating_mul(ro) / (ri.saturating_add(amount_in));
    let quote = amount_in.saturating_mul(ro) / ri.saturating_add(amount_in);
    let min_out = (Perbill::one() - slippage_tolerance).mul_floor(quote);
    if amount_out < min_out {
      return Err(DispatchError::Other("SlippageExceeded").into());
    }
    MockAssetOps::transfer(who, &u64::MAX, asset_in, amount_in)?;
    if TEMPORARY_DEX_FAILURE.with(|v| *v.borrow()) {
      return Err(TaskFailure::temporary(DispatchError::Other(
        "TemporaryDexCapacity",
      )));
    }
    if FAIL_DEX_AFTER_INPUT_TRANSFER.with(|v| *v.borrow()) {
      return Err(DispatchError::Other("MockDexAfterInputTransferFailed").into());
    }
    MockAssetOps::transfer(&u64::MAX, who, asset_out, amount_out)?;
    Ok(DexSwapOutcome {
      total_amount_in: amount_in,
      recipient_amount_out: amount_out,
    })
  }

  fn swap_exact_out(
    context: ExecutionContext<'_, AccountId>,
    asset_in: TestAsset,
    asset_out: TestAsset,
    amount_out: Balance,
    max_amount_in: Balance,
    slippage_tolerance: Perbill,
  ) -> Result<DexSwapOutcome<Balance>, TaskFailure> {
    let who = context.actor;
    LAST_DEX_ACTORS_TYPE.with(|value| *value.borrow_mut() = Some(context.actor_type));
    let (ri, ro) = Self::get_reserves(asset_in, asset_out)?;
    if amount_out >= ro {
      return Err(DispatchError::Other("InsufficientPoolLiquidity").into());
    }
    let numerator = ri.saturating_mul(amount_out);
    let denominator = ro.saturating_sub(amount_out);
    let amount_in = numerator
      .checked_div(denominator)
      .ok_or(DispatchError::Other("DivisionByZero"))?
      .saturating_add(1);
    let quoted_max_in = amount_in.saturating_add(slippage_tolerance.mul_ceil(amount_in));
    if quoted_max_in > max_amount_in {
      return Err(DispatchError::Other("ExactOutInputCapacityExceeded").into());
    }
    MockAssetOps::transfer(who, &u64::MAX, asset_in, amount_in)?;
    if TEMPORARY_DEX_FAILURE.with(|v| *v.borrow()) {
      return Err(TaskFailure::temporary(DispatchError::Other(
        "TemporaryDexCapacity",
      )));
    }
    if FAIL_DEX_AFTER_INPUT_TRANSFER.with(|v| *v.borrow()) {
      return Err(DispatchError::Other("MockDexAfterInputTransferFailed").into());
    }
    MockAssetOps::transfer(&u64::MAX, who, asset_out, amount_out)?;
    Ok(DexSwapOutcome {
      total_amount_in: amount_in,
      recipient_amount_out: amount_out,
    })
  }
}

impl MockDexOps {
  fn get_reserves(
    asset_in: TestAsset,
    asset_out: TestAsset,
  ) -> Result<(Balance, Balance), DispatchError> {
    let key = if asset_in <= asset_out {
      (asset_in, asset_out)
    } else {
      (asset_out, asset_in)
    };
    POOL_RESERVES.with(|p| {
      let map = p.borrow();
      let (ra, rb) = map
        .get(&key)
        .copied()
        .ok_or(DispatchError::Other("NoPool"))?;
      if asset_in <= asset_out {
        Ok((ra, rb))
      } else {
        Ok((rb, ra))
      }
    })
  }
}

pub struct MockStakingOps;

impl StakingOps<AccountId, TestAsset, Balance> for MockStakingOps {
  fn stake(who: &AccountId, asset: TestAsset, amount: Balance) -> Result<(), TaskFailure> {
    if FAIL_STAKING_OPS.with(|v| *v.borrow()) {
      return Err(DispatchError::Other("MockStakingOpsFailed").into());
    }
    MockAssetOps::burn(who, asset, amount)?;
    if FAIL_STAKING_AFTER_BURN.with(|v| *v.borrow()) {
      return Err(DispatchError::Other("MockStakingAfterBurnFailed").into());
    }
    let native_charge = STAKING_NATIVE_CHARGE.with(|charge| *charge.borrow());
    if native_charge > 0 {
      MockAssetOps::transfer(who, &TestFeeSink::get(), TestAsset::Native, native_charge)?;
    }
    STAKED.with(|s| {
      let mut map = s.borrow_mut();
      let current = map.get(&(*who, asset)).copied().unwrap_or(0);
      map.insert((*who, asset), current.saturating_add(amount));
    });
    Ok(())
  }

  fn unstake(who: &AccountId, asset: TestAsset, shares: Balance) -> Result<(), TaskFailure> {
    if FAIL_STAKING_OPS.with(|v| *v.borrow()) {
      return Err(DispatchError::Other("MockStakingOpsFailed").into());
    }
    MockAssetOps::burn(who, asset, shares)?;
    if FAIL_STAKING_AFTER_BURN.with(|v| *v.borrow()) {
      return Err(DispatchError::Other("MockStakingAfterBurnFailed").into());
    }
    UNSTAKED.with(|s| {
      let mut map = s.borrow_mut();
      let current = map.get(&(*who, asset)).copied().unwrap_or(0);
      map.insert((*who, asset), current.saturating_add(shares));
    });
    Ok(())
  }

  fn share_balance(who: &AccountId, asset: TestAsset) -> Balance {
    STAKING_SHARE_BALANCE_READS.with(|reads| {
      let next = reads.borrow().saturating_add(1);
      *reads.borrow_mut() = next;
    });
    MockAssetOps::balance(who, asset)
  }

  fn share_asset(asset: TestAsset) -> Option<TestAsset> {
    if !STAKING_SHARE_ASSET_AVAILABLE.with(|value| *value.borrow())
      || asset == TestAsset::Local(u32::MAX)
    {
      None
    } else {
      Some(asset)
    }
  }
}

pub struct MockLiquidityOps;

impl LiquidityOps<AccountId, TestAsset, Balance> for MockLiquidityOps {
  fn lp_assets(lp_asset: TestAsset) -> Option<(TestAsset, TestAsset)> {
    LP_PAIR_BY_TOKEN.with(|pairs| pairs.borrow().get(&lp_asset).copied())
  }

  fn add_liquidity(
    who: &AccountId,
    _asset_a: TestAsset,
    _asset_b: TestAsset,
    amount_a: Balance,
    amount_b: Balance,
    min_lp_out: Balance,
  ) -> Result<(Balance, Balance, Balance), TaskFailure> {
    if TEMPORARY_ADD_LIQUIDITY_FAILURE.with(|v| *v.borrow()) {
      return Err(TaskFailure::temporary(DispatchError::Other(
        "TemporaryAddLiquidityCapacity",
      )));
    }
    if FAIL_ADD_LIQUIDITY_AFTER_FIRST_DEBIT.with(|v| *v.borrow()) {
      MockAssetOps::burn(who, _asset_a, amount_a)?;
      return Err(DispatchError::Other("MockAddLiquidityAfterFirstDebitFailed").into());
    }
    let lp_minted = integer_sqrt(amount_a.saturating_mul(amount_b));
    if lp_minted < min_lp_out {
      return Err(TaskFailure::temporary(DispatchError::Other(
        "MinimumLpOutputNotMet",
      )));
    }
    if INVALID_LIQUIDITY_OUTCOME.with(|v| *v.borrow()) {
      return Ok((amount_a.saturating_add(1), amount_b, lp_minted));
    }
    Ok((amount_a, amount_b, lp_minted))
  }

  fn remove_liquidity(
    who: &AccountId,
    lp_asset: TestAsset,
    asset_a: TestAsset,
    asset_b: TestAsset,
    lp_amount: Balance,
    min_amount_a: Balance,
    min_amount_b: Balance,
  ) -> Result<(Balance, Balance), TaskFailure> {
    if Self::lp_assets(lp_asset) != Some((asset_a, asset_b)) {
      return Err(DispatchError::Other("LiquidityPairBindingMismatch").into());
    }
    let half = lp_amount / 2;
    if FAIL_REMOVE_LIQUIDITY_AFTER_FIRST_CREDIT.with(|v| *v.borrow()) {
      MockAssetOps::mint(who, asset_a, half)?;
      return Err(DispatchError::Other("MockRemoveLiquidityAfterFirstCreditFailed").into());
    }
    if half < min_amount_a || half < min_amount_b {
      return Err(TaskFailure::temporary(DispatchError::Other(
        "MinimumLiquidityOutputNotMet",
      )));
    }
    if INVALID_LIQUIDITY_OUTCOME.with(|v| *v.borrow()) {
      return Ok((min_amount_a.saturating_sub(1), half));
    }
    MockAssetOps::burn(who, lp_asset, lp_amount)?;
    MockAssetOps::mint(who, asset_a, half)?;
    MockAssetOps::mint(who, asset_b, half)?;
    Ok((half, half))
  }

  fn donate_liquidity(
    who: &AccountId,
    asset_a: TestAsset,
    asset_b: TestAsset,
    max_amount_a: Balance,
    max_amount_b: Balance,
    _max_ratio_error: Perbill,
  ) -> Result<(Balance, Balance), TaskFailure> {
    if FAIL_LIQUIDITY_DONATION_OPS.with(|v| *v.borrow()) {
      return Err(DispatchError::Other("MockLiquidityOpsFailed").into());
    }
    let amount = max_amount_a.min(max_amount_b);
    if MockAssetOps::balance(who, asset_a) < amount || MockAssetOps::balance(who, asset_b) < amount
    {
      return Err(
        DispatchError::Token(polkadot_sdk::sp_runtime::TokenError::FundsUnavailable).into(),
      );
    }
    MockAssetOps::burn(who, asset_a, amount)?;
    if FAIL_LIQUIDITY_DONATION_AFTER_FIRST_BURN.with(|v| *v.borrow()) {
      return Err(DispatchError::Other("MockLiquidityDonationAfterFirstBurnFailed").into());
    }
    MockAssetOps::burn(who, asset_b, amount)?;
    DONATED_LIQUIDITY.with(|d| {
      let mut map = d.borrow_mut();
      let (current_a, current_b) = map
        .get(&(*who, asset_a, asset_b))
        .copied()
        .unwrap_or((0, 0));
      map.insert(
        (*who, asset_a, asset_b),
        (
          current_a.saturating_add(amount),
          current_b.saturating_add(amount),
        ),
      );
    });
    if INVALID_LIQUIDITY_OUTCOME.with(|v| *v.borrow()) {
      return Ok((max_amount_a.saturating_add(1), amount));
    }
    Ok((amount, amount))
  }
}

#[cfg(feature = "runtime-benchmarks")]
pub struct MockBenchmarkHelper;

#[cfg(feature = "runtime-benchmarks")]
impl crate::BenchmarkHelper<AccountId, TestAsset, Balance, u32> for MockBenchmarkHelper {
  fn publish_observation(feed: u32, value: u128) -> DispatchResult {
    let crate::CanonicalObservationState::Available {
      value: previous,
      revision,
    } = <MockObservationProvider as crate::ObservationProvider<u32, u64>>::current(&feed)
    else {
      return Err(DispatchError::Other("BenchmarkObservationUnavailable"));
    };
    if previous != value {
      let revision = revision
        .checked_add(1)
        .ok_or(DispatchError::Other("BenchmarkRevisionOverflow"))?;
      BENCHMARK_OBSERVATION_REVISIONS
        .with(|revisions| revisions.borrow_mut().insert(feed, revision));
    }
    set_observation(
      feed,
      crate::ScalarObservationState::Fresh {
        value,
        observed_at: System::block_number(),
      },
    );
    Ok(())
  }
  fn deactivate_observation_feed(feed: u32) -> DispatchResult {
    set_observation(feed, crate::ScalarObservationState::Unavailable);
    Ok(())
  }
  fn advance_to_scheduler_tick(tick: u64) -> DispatchResult {
    assert!(tick > System::block_number());
    System::set_block_number(tick);
    Ok(())
  }
  fn finalize_scheduler_clock() -> DispatchResult {
    Ok(())
  }
  fn asset_account_exists(who: &AccountId, asset: TestAsset) -> Option<bool> {
    (asset != TestAsset::Native).then(|| MockAssetOps::stored_asset_balance(who, asset).is_some())
  }

  fn set_asset_account_frozen(
    _owner: &AccountId,
    who: &AccountId,
    asset: TestAsset,
    frozen: bool,
  ) -> DispatchResult {
    if asset == TestAsset::Native {
      return Err(DispatchError::Other("BenchmarkAssetFreezeUnsupported"));
    }
    if MockAssetOps::stored_asset_balance(who, asset).is_none() {
      return Err(DispatchError::Other("BenchmarkAssetAccountMissing"));
    }
    // Externalities own the flag so FRAME storage wipes reset it between repetitions.
    // The runtime fixture, not this mock ledger, proves host authorization.
    let key = MockAssetOps::frozen_account_key(who, asset);
    if frozen {
      polkadot_sdk::sp_io::storage::set(&key, &[1]);
    } else {
      polkadot_sdk::sp_io::storage::clear(&key);
    }
    Ok(())
  }

  fn setup_add_liquidity(
    owner: &AccountId,
  ) -> Result<(TestAsset, TestAsset, Balance, Balance), DispatchError> {
    let asset_a = TestAsset::Local(1);
    let asset_b = TestAsset::Local(2);
    let amount = 1_000_000;
    MockAssetOps::mint(owner, asset_a, amount).map_err(|failure| failure.error)?;
    MockAssetOps::mint(owner, asset_b, amount).map_err(|failure| failure.error)?;
    Ok((asset_a, asset_b, amount, amount))
  }

  fn setup_donate_liquidity(
    owner: &AccountId,
  ) -> Result<(TestAsset, TestAsset, Balance, Balance, Balance), DispatchError> {
    let asset_a = TestAsset::Local(1);
    let asset_b = TestAsset::Local(2);
    let amount = 1_000_000;
    MockAssetOps::mint(owner, asset_a, amount).map_err(|failure| failure.error)?;
    MockAssetOps::mint(owner, asset_b, amount).map_err(|failure| failure.error)?;
    Ok((asset_a, asset_b, amount, amount, amount))
  }

  fn setup_stake(owner: &AccountId) -> Result<(TestAsset, Balance), DispatchError> {
    let asset = TestAsset::Local(1);
    let amount = 1_000_000;
    set_staking_share_asset_available(true);
    MockAssetOps::mint(owner, asset, amount).map_err(|failure| failure.error)?;
    Ok((asset, amount))
  }

  fn setup_unstake(owner: &AccountId) -> Result<(TestAsset, Balance), DispatchError> {
    let asset = TestAsset::Local(1);
    let shares = 1_000_000;
    MockAssetOps::mint(owner, asset, shares).map_err(|failure| failure.error)?;
    Ok((asset, shares))
  }

  fn remove_empty_staking_receipt(_owner: &AccountId, asset: TestAsset) -> DispatchResult {
    if MockStakingOps::share_asset(asset).is_none() {
      return Err(DispatchError::Other("BenchmarkReceiptMissing"));
    }
    // The mock models mapping availability; the runtime fixture proves receipt-class destruction.
    set_staking_share_asset_available(false);
    Ok(())
  }

  fn setup_swap_exact_in(
    owner: &AccountId,
  ) -> Result<(TestAsset, TestAsset, Balance), DispatchError> {
    let asset_in = TestAsset::Local(1);
    let asset_out = TestAsset::Local(2);
    let amount_in = 1_000;
    set_pool_reserves(asset_in, asset_out, 1_000_000, 1_000_000);
    MockAssetOps::mint(owner, asset_in, amount_in).map_err(|failure| failure.error)?;
    MockAssetOps::mint(&u64::MAX, asset_out, 1_000_000).map_err(|failure| failure.error)?;
    Ok((asset_in, asset_out, amount_in))
  }

  fn setup_swap_exact_out(
    owner: &AccountId,
  ) -> Result<(TestAsset, TestAsset, Balance, Balance), DispatchError> {
    let asset_in = TestAsset::Local(1);
    let asset_out = TestAsset::Local(2);
    let amount_out = 1_000;
    let max_amount_in = 2_000;
    set_pool_reserves(asset_in, asset_out, 1_000_000, 1_000_000);
    MockAssetOps::mint(owner, asset_in, max_amount_in).map_err(|failure| failure.error)?;
    MockAssetOps::mint(&u64::MAX, asset_out, 1_000_000).map_err(|failure| failure.error)?;
    Ok((asset_in, asset_out, amount_out, max_amount_in))
  }

  fn funding_assets(max: u32) -> alloc::vec::Vec<TestAsset> {
    (0..max)
      .map(|index| {
        if index == 0 {
          TestAsset::Native
        } else {
          TestAsset::Local(index)
        }
      })
      .collect()
  }

  fn setup_temporary_transfer(
    owner: &AccountId,
    actor: &AccountId,
  ) -> Result<(TestAsset, Balance, AccountId), DispatchError> {
    let asset = TestAsset::Local(1);
    let recipient = polkadot_sdk::frame_benchmarking::account("temporary-transfer-recipient", 0, 0);
    polkadot_sdk::sp_io::storage::set(&MockAssetOps::minimum_balance_key(asset), &2u128.encode());
    MockAssetOps::mint(owner, asset, 4).map_err(|failure| failure.error)?;
    MockAssetOps::mint(actor, asset, 4).map_err(|failure| failure.error)?;
    ensure!(
      MockAssetOps::balance(&recipient, asset) == 0,
      DispatchError::Other("RecipientNotEmpty")
    );
    Ok((asset, 1, recipient))
  }

  fn setup_predicate_assets(
    _owner: &AccountId,
    max: u32,
  ) -> Result<alloc::vec::Vec<TestAsset>, DispatchError> {
    Ok(Self::funding_assets(max))
  }

  fn setup_max_encoded_predicate_assets(
    owner: &AccountId,
    max: u32,
  ) -> Result<alloc::vec::Vec<TestAsset>, DispatchError> {
    // Mock balances have fixed-width scalar values without account-reason variants.
    Self::setup_predicate_assets(owner, max)
  }

  fn setup_observation_feeds(max: u32) -> Result<alloc::vec::Vec<u32>, DispatchError> {
    for feed in 1..=max {
      set_observation(
        feed,
        crate::ScalarObservationState::Fresh {
          value: 1,
          observed_at: frame_system::Pallet::<Test>::block_number(),
        },
      );
    }
    Ok((1..=max).collect())
  }

  fn setup_max_encoded_observation_feeds(max: u32) -> Result<alloc::vec::Vec<u32>, DispatchError> {
    // The mock has fixed-width scalar fields and no configurable feed geometry.
    Self::setup_observation_feeds(max)
  }

  fn setup_observation_read_state(
    max: u32,
    state: crate::BenchmarkObservationReadState,
    _max_age_blocks: u32,
  ) -> Result<alloc::vec::Vec<u32>, DispatchError> {
    use crate::BenchmarkObservationReadState;
    let feeds = Self::setup_max_encoded_observation_feeds(max)?;
    for feed in &feeds {
      let value = match state {
        BenchmarkObservationReadState::Missing | BenchmarkObservationReadState::Deactivated => {
          crate::ScalarObservationState::Unavailable
        }
        BenchmarkObservationReadState::Uninitialized => {
          crate::ScalarObservationState::Uninitialized
        }
        BenchmarkObservationReadState::Stale => crate::ScalarObservationState::Stale,
        BenchmarkObservationReadState::Fresh => crate::ScalarObservationState::Fresh {
          value: 1,
          observed_at: System::block_number(),
        },
      };
      set_observation(*feed, value);
    }
    Ok(feeds)
  }

  fn enable_asset_ops_ingress() {
    BENCHMARK_ASSET_OPS_INGRESS.with(|enabled| *enabled.borrow_mut() = true);
  }

  fn transfer_signed(
    source: &AccountId,
    recipient: &AccountId,
    asset: TestAsset,
    amount: Balance,
  ) -> DispatchResult {
    let event = crate::AddressEvent {
      destination: *recipient,
      source: Some(*source),
      asset,
      amount,
      provenance: Some(crate::FundingProvenance::Signed),
    };
    crate::Pallet::<Test>::preflight_ingress(&event).map_err(|failure| failure.error)?;
    let previous = BENCHMARK_ASSET_OPS_INGRESS.with(|enabled| enabled.replace(false));
    let movement = MockAssetOps::transfer(source, recipient, asset, amount);
    BENCHMARK_ASSET_OPS_INGRESS.with(|enabled| enabled.replace(previous));
    movement.map_err(|failure| failure.error)?;
    crate::Pallet::<Test>::notify_ingress(&event).map_err(|failure| failure.error)
  }

  fn setup_address_event_ingress(
    recipient: &AccountId,
    source: &AccountId,
    amount: Balance,
  ) -> DispatchResult {
    BENCHMARK_INGRESS.with(|event| {
      *event.borrow_mut() = Some((*recipient, *source, amount));
    });
    Ok(())
  }

  fn run_address_event_ingress(
    recipient: &AccountId,
    _source: &AccountId,
    _amount: Balance,
  ) -> bool {
    let event = BENCHMARK_INGRESS.with(|pending| *pending.borrow());
    let Some((event_recipient, source, amount)) = event else {
      return false;
    };
    if event_recipient != *recipient {
      return false;
    }
    let Some(actor_id) = crate::SovereignIndex::<Test>::get(recipient) else {
      return false;
    };
    crate::Pallet::<Test>::notify_address_event(actor_id, TestAsset::Native, amount, &source)
      .expect("mock benchmark ingress must succeed");
    true
  }

  fn setup_xcm_asset_deposit() -> DispatchResult {
    Ok(())
  }

  fn run_xcm_asset_deposit(
    recipient: &AccountId,
    source: &AccountId,
    amount: Balance,
  ) -> DispatchResult {
    MockAssetOps::mint(recipient, TestAsset::Native, amount).map_err(|failure| failure.error)?;
    if let Some(actor_id) = crate::SovereignIndex::<Test>::get(recipient) {
      crate::Pallet::<Test>::notify_xcm_address_event(actor_id, TestAsset::Native, amount, source)?;
    }
    Ok(())
  }

  type MaximumContextInherent = ();
  fn prepare_maximum_context_inherent() {}
  fn execute_maximum_context_inherent(_: ()) -> DispatchResult {
    Ok(())
  }
  fn verify_maximum_context_inherent() {}
  fn prepare_maximum_xcm_version_discovery() {}
  fn execute_maximum_xcm_version_discovery() {}
  fn verify_maximum_xcm_version_discovery() {}
  fn prepare_block_resource_meter_extension() {}
  fn execute_block_resource_meter_extension() {}
  fn verify_block_resource_meter_extension() {}

  fn setup_remove_liquidity(
    owner: &AccountId,
  ) -> Result<(TestAsset, TestAsset, TestAsset, Balance), DispatchError> {
    let lp_asset = TestAsset::Local(1);
    let asset_a = TestAsset::Local(2);
    let asset_b = TestAsset::Local(3);
    let lp_amount = 1_000_000u128;
    MockAssetOps::mint(owner, lp_asset, lp_amount).map_err(|failure| failure.error)?;
    LP_PAIR_BY_TOKEN.with(|pairs| pairs.borrow_mut().insert(lp_asset, (asset_a, asset_b)));
    Ok((lp_asset, asset_a, asset_b, lp_amount))
  }
}

fn integer_sqrt(n: u128) -> u128 {
  if n == 0 {
    return 0;
  }
  let mut x = n;
  let mut y = x.div_ceil(2);
  while y < x {
    x = y;
    y = (x + n / x) / 2;
  }
  x
}

pub struct TestWeightToFee;
impl polkadot_sdk::sp_weights::WeightToFee for TestWeightToFee {
  type Balance = Balance;
  fn weight_to_fee(weight: &polkadot_sdk::sp_weights::Weight) -> Self::Balance {
    WEIGHT_TO_FEE_TRACE.with(|trace| {
      if let Some(calls) = trace.borrow_mut().as_mut() {
        calls.push(*weight);
      }
    });
    100
  }
}

#[cfg(feature = "runtime-benchmarks")]
pub fn weight_to_fee_trace_len() -> usize {
  WEIGHT_TO_FEE_TRACE.with(|trace| trace.borrow().as_ref().map_or(0, Vec::len))
}

#[cfg(feature = "runtime-benchmarks")]
pub fn with_weight_to_fee_trace<R>(run: impl FnOnce() -> R) -> (R, Vec<Weight>) {
  struct Reset;
  impl Drop for Reset {
    fn drop(&mut self) {
      WEIGHT_TO_FEE_TRACE.with(|trace| *trace.borrow_mut() = None);
    }
  }
  WEIGHT_TO_FEE_TRACE.with(|trace| {
    assert!(
      trace.borrow().is_none(),
      "fee-converter trace must not nest"
    );
    *trace.borrow_mut() = Some(Vec::new());
  });
  let _reset = Reset;
  let result = run();
  let calls = WEIGHT_TO_FEE_TRACE.with(|trace| trace.borrow_mut().take().unwrap());
  (result, calls)
}

pub struct TestFeeSink;
impl Get<AccountId> for TestFeeSink {
  fn get() -> AccountId {
    999
  }
}

pub struct TestActorCreationFee;
impl Get<Balance> for TestActorCreationFee {
  fn get() -> Balance {
    10
  }
}

pub struct TestMaxExecutionDelayBlocks;
impl Get<u64> for TestMaxExecutionDelayBlocks {
  fn get() -> u64 {
    5_000
  }
}

pub struct TestMaxTemporalDelayTicks;
impl Get<u64> for TestMaxTemporalDelayTicks {
  fn get() -> u64 {
    631_152_000
  }
}

pub struct TestMaxIdleStarvationBlocks;
impl Get<u32> for TestMaxIdleStarvationBlocks {
  fn get() -> u32 {
    2
  }
}

pub struct TestWakeupWeightLimit;
impl Get<polkadot_sdk::sp_weights::Weight> for TestWakeupWeightLimit {
  fn get() -> polkadot_sdk::sp_weights::Weight {
    polkadot_sdk::sp_weights::Weight::from_parts(1_000_000_000_000, 100_000_000)
  }
}

pub struct TestActorOnIdleReserve;
impl Get<polkadot_sdk::sp_weights::Weight> for TestActorOnIdleReserve {
  fn get() -> polkadot_sdk::sp_weights::Weight {
    GUARANTEED_ON_IDLE_WEIGHT.with(|v| *v.borrow())
  }
}

pub fn set_guaranteed_on_idle_weight(weight: polkadot_sdk::sp_weights::Weight) {
  GUARANTEED_ON_IDLE_WEIGHT.with(|v| *v.borrow_mut() = weight);
}

pub struct TestMaxAutoCloseNonceHorizon;
impl Get<u64> for TestMaxAutoCloseNonceHorizon {
  fn get() -> u64 {
    10_000
  }
}

pub struct TestMaxConsecutiveFailures;
impl Get<u32> for TestMaxConsecutiveFailures {
  fn get() -> u32 {
    MAX_CONSECUTIVE_FAILURES.with(|maximum| *maximum.borrow())
  }
}

pub struct TestMinUserBalance;
impl Get<Balance> for TestMinUserBalance {
  fn get() -> Balance {
    50
  }
}

pub fn set_block_resource_budget(budget: crate::BlockResourceBudget) {
  BLOCK_RESOURCE_BUDGET_OVERRIDE.with(|value| *value.borrow_mut() = Some(budget));
}

pub fn set_prepass_resource_budget(
  block: u64,
  budget: Result<crate::BlockResourceBudget, crate::BlockResourceError>,
) {
  PREPASS_RESOURCE_BUDGET.with(|value| *value.borrow_mut() = Some((block, budget)));
}

pub fn prepass_resource_budget_reads() -> u32 {
  PREPASS_RESOURCE_BUDGET_READS.with(|value| *value.borrow())
}

pub struct TestBlockResourceBudget;
impl crate::BlockResourceBudgetProvider<u64> for TestBlockResourceBudget {
  fn for_prepass(
    now: u64,
    configured: crate::BlockResourceBudget,
  ) -> Result<crate::BlockResourceBudget, crate::BlockResourceError> {
    PREPASS_RESOURCE_BUDGET_READS.with(|reads| *reads.borrow_mut() += 1);
    match PREPASS_RESOURCE_BUDGET.with(|value| *value.borrow()) {
      Some((block, budget)) if block == now => budget,
      Some(_) => Err(crate::BlockResourceError::WrongBlock),
      None => Ok(configured),
    }
  }
}
impl Get<crate::BlockResourceBudget> for TestBlockResourceBudget {
  fn get() -> crate::BlockResourceBudget {
    if let Some(budget) = BLOCK_RESOURCE_BUDGET_OVERRIDE.with(|value| *value.borrow()) {
      return budget;
    }
    crate::BlockResourceBudget::new(
      // Synthetic tests admit the fixed hook plus both mandatory deadline frontiers and one
      // maximum canonical Step; production runtimes derive their own measured budget.
      Weight::from_parts(1_000_000_000_000, 50_000_000),
      Weight::zero(),
    )
    .unwrap_or_else(|_| crate::BlockResourceBudget::fail_closed(Weight::zero()))
  }
}

pub struct TestMaxSweepBatch;
impl Get<u32> for TestMaxSweepBatch {
  fn get() -> u32 {
    3
  }
}

pub struct MockFundingAuthority;

impl crate::adapters::FundingAuthority<AccountId> for MockFundingAuthority {
  fn permits(
    _: crate::ActorId,
    _: &AccountId,
    _: Option<&AccountId>,
    _: Option<&crate::FundingProvenance>,
  ) -> bool {
    true
  }
}

pub struct MockSovereignAccountDeriver;

impl crate::SovereignAccountDeriver<AccountId> for MockSovereignAccountDeriver {
  fn user(pallet_id: PalletId, owner: &AccountId, owner_slot: u8) -> AccountId {
    let seed = frame::hashing::blake2_256(&(pallet_id, b"user", owner, owner_slot).encode());
    u64::from_le_bytes([
      seed[0], seed[1], seed[2], seed[3], seed[4], seed[5], seed[6], seed[7],
    ])
  }

  fn system(pallet_id: PalletId, actor_id: crate::ActorId) -> AccountId {
    let seed = frame::hashing::blake2_256(&(pallet_id, b"system", actor_id).encode());
    u64::from_le_bytes([
      seed[0], seed[1], seed[2], seed[3], seed[4], seed[5], seed[6], seed[7],
    ])
  }
}

pub struct MockSovereignAccountPolicy;

impl crate::adapters::SovereignAccountPolicy<AccountId> for MockSovereignAccountPolicy {
  fn is_reserved(account: &AccountId) -> bool {
    RESERVED_SOVEREIGN_ACCOUNTS.with(|set| set.borrow().contains(account))
  }
}

pub struct MockAdmissionCertificateAuthority;

fn behavior_close_model_weight(
  atoms: u32,
  metrics: u32,
  policy_bytes: u32,
  monitor_bytes: u32,
) -> Weight {
  Weight::from_parts(
    u64::from(atoms) + u64::from(metrics) + 1,
    u64::from(policy_bytes) + u64::from(monitor_bytes),
  )
}

const ADMISSION_SEMANTICS_VERSION_KEY: &[u8] = b"mock-admission-semantics-version";

pub fn set_admission_semantics_version(version: u32) {
  polkadot_sdk::sp_io::storage::set(ADMISSION_SEMANTICS_VERSION_KEY, &version.encode());
}

pub fn set_prepared_behavior_lifecycle_weight(enabled: bool) {
  PREPARED_BEHAVIOR_LIFECYCLE_WEIGHT.with(|value| *value.borrow_mut() = enabled);
}

pub fn set_admission_authority_override(authority: Option<crate::AdmissionCertificateAuthority>) {
  ADMISSION_AUTHORITY_OVERRIDE.with(|value| *value.borrow_mut() = authority);
}

pub fn set_user_identity_capacity(capacity: Option<u32>) {
  USER_IDENTITY_CAPACITY.with(|value| *value.borrow_mut() = capacity);
}

pub fn set_user_capacity_authority(authority: Option<crate::AdmissionCertificateAuthority>) {
  USER_CAPACITY_AUTHORITY.with(|value| *value.borrow_mut() = authority);
}

pub fn set_admission_authority_unavailable(unavailable: bool) {
  ADMISSION_AUTHORITY_UNAVAILABLE.with(|value| *value.borrow_mut() = unavailable);
}

#[test]
fn admission_authority_unavailability_is_explicit_and_resets() {
  let current = || {
    <MockAdmissionCertificateAuthority as crate::AdmissionCertificateAuthorityProvider>::current()
  };
  new_test_ext().execute_with(|| {
    let configured = current().unwrap();
    let mut changed = configured;
    changed.runtime_actor_semantics_version += 1;
    set_admission_authority_override(Some(changed));
    assert_eq!(current(), Some(changed));
    set_admission_authority_unavailable(true);
    assert_eq!(current(), None);
    set_admission_authority_override(None);
    assert_eq!(
      current(),
      None,
      "clearing an override does not restore availability"
    );
    set_admission_authority_unavailable(false);
    assert_eq!(current(), Some(configured));
    set_admission_authority_override(Some(changed));
    set_admission_authority_unavailable(true);
    set_admission_authority_unavailable(false);
    assert_eq!(
      current(),
      Some(changed),
      "availability does not erase the override"
    );
    set_admission_authority_unavailable(true);
  });
  new_test_ext().execute_with(|| {
    assert!(
      current().is_some(),
      "new externalities reset the unavailable fault"
    );
  });
}

#[cfg(feature = "runtime-benchmarks")]
pub fn begin_asset_balance_read_trace() {
  ASSET_BALANCE_READ_TRACE.with(|trace| *trace.borrow_mut() = Some(Vec::new()));
}

#[cfg(feature = "runtime-benchmarks")]
pub fn take_asset_balance_read_trace() -> Vec<(AccountId, TestAsset)> {
  ASSET_BALANCE_READ_TRACE.with(|trace| trace.borrow_mut().take().unwrap_or_default())
}

#[cfg(feature = "runtime-benchmarks")]
pub fn take_admission_authority_calls() -> u32 {
  ADMISSION_AUTHORITY_CALLS.with(|calls| core::mem::take(&mut *calls.borrow_mut()))
}

pub fn set_service_refusal_completion_weight(weight: Option<Weight>) {
  SERVICE_REFUSAL_COMPLETION_WEIGHT.with(|value| *value.borrow_mut() = weight);
}

impl crate::AdmissionCertificateAuthorityProvider for MockAdmissionCertificateAuthority {
  fn user_identity_capacity(authority: crate::AdmissionCertificateAuthority) -> Option<u32> {
    // Native conformance coordinates only, not a qualified production service envelope.
    if USER_CAPACITY_AUTHORITY.with(|expected| {
      expected
        .borrow()
        .is_some_and(|expected| expected != authority)
    }) {
      return None;
    }
    USER_IDENTITY_CAPACITY.with(|capacity| *capacity.borrow())
  }

  fn service_refusal_completion_weight() -> Option<Weight> {
    // Native declaration arithmetic only, never a qualified production coefficient.
    SERVICE_REFUSAL_COMPLETION_WEIGHT.with(|value| *value.borrow())
  }

  fn financial_wait_service_weight(bytes: u32) -> Option<Weight> {
    PREPARED_FINANCIAL_WAIT_SERVICE_WEIGHT
      .with(|enabled| (*enabled.borrow()).then_some(Weight::from_parts(300, u64::from(bytes))))
  }

  fn financial_wait_due_weight(bytes: u32) -> Option<Weight> {
    PREPARED_FINANCIAL_WAIT_DUE_WEIGHT
      .with(|enabled| (*enabled.borrow()).then_some(Weight::from_parts(200, u64::from(bytes))))
  }

  fn financial_wait_ingress_weight(bytes: u32) -> Option<Weight> {
    PREPARED_FINANCIAL_WAIT_INGRESS_WEIGHT
      .with(|enabled| (*enabled.borrow()).then_some(Weight::from_parts(400, u64::from(bytes))))
  }

  fn financial_wait_entry_weight(bytes: u32) -> Option<Weight> {
    // Opt-in native model only; no economic backing or production coefficient is asserted.
    PREPARED_FINANCIAL_WAIT_WEIGHTS
      .with(|enabled| (*enabled.borrow()).then_some(Weight::from_parts(100, u64::from(bytes))))
  }

  fn financial_wait_close_additional_weight(bytes: u32) -> Option<Weight> {
    PREPARED_FINANCIAL_WAIT_WEIGHTS
      .with(|enabled| (*enabled.borrow()).then_some(Weight::from_parts(10, u64::from(bytes))))
  }

  fn behavior_close_additional_weight(
    behavior: crate::BehaviorControlWeightContext,
  ) -> Option<Weight> {
    if MISSING_BEHAVIOR_CLOSE_WEIGHT.with(|missing| *missing.borrow()) {
      return None;
    }
    // Native model only; this is not a production coefficient or lifecycle certificate.
    Some(behavior_close_model_weight(
      behavior.atoms,
      behavior.metrics,
      behavior.policy_bytes,
      behavior.monitor_bytes,
    ))
  }

  fn current() -> Option<crate::AdmissionCertificateAuthority> {
    #[cfg(feature = "runtime-benchmarks")]
    ADMISSION_AUTHORITY_CALLS.with(|calls| *calls.borrow_mut() += 1);
    if ADMISSION_AUTHORITY_UNAVAILABLE.with(|value| *value.borrow()) {
      return None;
    }
    if let Some(authority) = ADMISSION_AUTHORITY_OVERRIDE.with(|value| *value.borrow()) {
      return Some(authority);
    }
    let runtime_actor_semantics_version =
      polkadot_sdk::sp_io::storage::get(ADMISSION_SEMANTICS_VERSION_KEY)
        .and_then(|encoded| u32::decode(&mut &encoded[..]).ok())
        .unwrap_or(1);
    let financial = PREPARED_FINANCIAL_WAIT_WEIGHTS.with(|enabled| *enabled.borrow());
    let behavior = PREPARED_BEHAVIOR_LIFECYCLE_WEIGHT.with(|enabled| *enabled.borrow());
    let maximum_lifecycle_weight = if financial || behavior {
      let bounds = crate::Pallet::<Test>::behavior_service_inspection_bounds()?;
      // Distinct metrics never exceed referenced atoms; bound both through configured ceilings.
      let policy = behavior_close_model_weight(
        bounds.maximum_atoms,
        bounds.maximum_atoms,
        bounds.maximum_policy_bytes,
        bounds.maximum_monitor_bytes,
      );
      let model = <crate::weights::TestWeightInfo as crate::weights::WeightInfo>::close_actor()
        .checked_add(&policy)?;
      // A host that prepared the behavior lifecycle weight also bounds the policy-bearing Close
      // owner, exactly as the runtime certificate does, so the model maximum covers every Close
      // owner the pallet charges for a policy Contract.
      let model = if behavior {
        let close =
          <crate::weights::TestWeightInfo as crate::weights::WeightInfo>::close_actor_policy_bearing();
        Weight::from_parts(
          model.ref_time().max(close.ref_time()),
          model.proof_size().max(close.proof_size()),
        )
      } else {
        model
      };
      // The financial wait supplement belongs to its own lifecycle and is charged on top of the
      // Close bound, so it is added after the Close owner maximum.
      model
        .checked_add(&if financial {
          Weight::from_parts(
            10,
            crate::FinancialWaitEpisode::<Balance>::max_encoded_len() as u64,
          )
        } else {
          Weight::zero()
        })?
        .max(Weight::from_parts(7_777, 8_888))
    } else {
      Weight::from_parts(77, 88)
    };
    Some(crate::AdmissionCertificateAuthority {
      runtime_actor_semantics_version,
      production_weight_identity:
        crate::AdmissionCertificateAuthority::compose_production_weight_identity([41; 32], [42; 32]),
      body_geometry_version: 1,
      configured_bounds_commitment: if financial {
        [80; 32]
      } else if behavior {
        [81; 32]
      } else {
        [6; 32]
      },
      maximum_lifecycle_weight,
    })
  }
}

pub fn set_step_control_actual_weight_override(weight: Option<Weight>) {
  STEP_CONTROL_ACTUAL_WEIGHT_OVERRIDE.with(|value| *value.borrow_mut() = weight);
}

pub fn last_step_control_execution() -> Option<crate::StepControlExecution> {
  LAST_STEP_CONTROL_EXECUTION.with(|value| *value.borrow())
}

pub fn set_missing_step_control_actual_weight(missing: bool) {
  MISSING_STEP_CONTROL_ACTUAL_WEIGHT.with(|value| *value.borrow_mut() = missing);
}

pub struct MockStepControlWeight;

pub fn set_missing_behavior_control_weight(missing: bool) {
  MISSING_BEHAVIOR_CONTROL_WEIGHT.with(|value| *value.borrow_mut() = missing);
}

pub fn set_behavior_control_maximum_override(weight: Option<Weight>) {
  BEHAVIOR_CONTROL_MAXIMUM_OVERRIDE.with(|value| *value.borrow_mut() = weight);
}

pub fn set_missing_behavior_close_weight(missing: bool) {
  MISSING_BEHAVIOR_CLOSE_WEIGHT.with(|value| *value.borrow_mut() = missing);
}

pub fn set_missing_behavior_inspection_weight(missing: bool) {
  MISSING_BEHAVIOR_INSPECTION_WEIGHT.with(|value| *value.borrow_mut() = missing);
}

pub fn set_prepared_financial_wait_weights(enabled: bool) {
  PREPARED_FINANCIAL_WAIT_WEIGHTS.with(|value| *value.borrow_mut() = enabled);
}

pub fn set_prepared_financial_wait_due_weight(enabled: bool) {
  PREPARED_FINANCIAL_WAIT_DUE_WEIGHT.with(|value| *value.borrow_mut() = enabled);
}

pub fn set_prepared_financial_wait_service_weight(enabled: bool) {
  PREPARED_FINANCIAL_WAIT_SERVICE_WEIGHT.with(|value| *value.borrow_mut() = enabled);
}

pub fn set_prepared_financial_wait_ingress_weight(enabled: bool) {
  PREPARED_FINANCIAL_WAIT_INGRESS_WEIGHT.with(|value| *value.borrow_mut() = enabled);
}

pub fn set_prepared_at_time_backing(enabled: bool) {
  PREPARED_AT_TIME_BACKING.with(|value| *value.borrow_mut() = enabled);
}

impl crate::StepControlWeightProvider<crate::StepOf<Test>> for MockStepControlWeight {
  fn maximum_behavior_zero_step_service_weight(
    bounds: crate::BehaviorServiceInspectionWeightContext,
  ) -> Option<Weight> {
    Self::maximum_behavior_zero_step_control_weight(crate::BehaviorControlWeightContext {
      policy_bytes: bounds.maximum_policy_bytes,
      monitor_bytes: bounds.maximum_monitor_bytes,
      clauses: bounds.maximum_clauses,
      atoms: bounds.maximum_atoms,
      metrics: bounds.maximum_atoms,
      counter_slots: bounds.maximum_atoms,
      requires_clean_cycle: true,
    })
  }

  fn maximum_behavior_service_inspection_weight(
    bounds: crate::BehaviorServiceInspectionWeightContext,
  ) -> Option<Weight> {
    if MISSING_BEHAVIOR_INSPECTION_WEIGHT.with(|missing| *missing.borrow()) {
      return None;
    }
    // Native model only; encoded ceilings are not trie-proof coefficients.
    Some(Weight::from_parts(
      u64::from(bounds.maximum_clauses) + u64::from(bounds.maximum_atoms) + 1,
      u64::from(bounds.maximum_policy_bytes) + u64::from(bounds.maximum_monitor_bytes),
    ))
  }

  fn production_weight_identity() -> Option<[u8; 32]> {
    Some([41; 32])
  }

  fn maximum_control_weight(
    context: crate::StepControlWeightContext,
    _: &crate::StepOf<Test>,
  ) -> Option<Weight> {
    Some(Weight::from_parts(
      100_000_011u64
        .saturating_add(u64::from(context.cursor))
        .saturating_add(u64::from(context.opening_tail_chunks))
        .saturating_add(u64::from(context.predicate_evaluation_units)),
      100_022u64.saturating_add(u64::from(context.steps_in_fragment)),
    ))
  }

  fn actual_control_weight(
    _: crate::StepControlWeightContext,
    _: &crate::StepOf<Test>,
    maximum: Weight,
    execution: crate::StepControlExecution,
  ) -> Option<Weight> {
    LAST_STEP_CONTROL_EXECUTION.with(|value| *value.borrow_mut() = Some(execution));
    if MISSING_STEP_CONTROL_ACTUAL_WEIGHT.with(|missing| *missing.borrow()) {
      return None;
    }
    STEP_CONTROL_ACTUAL_WEIGHT_OVERRIDE
      .with(|override_weight| (*override_weight.borrow()).or(Some(maximum)))
  }

  fn maximum_behavior_control_weight(
    context: crate::StepControlWeightContext,
    step: &crate::StepOf<Test>,
    behavior: crate::BehaviorControlWeightContext,
  ) -> Option<Weight> {
    if MISSING_BEHAVIOR_CONTROL_WEIGHT.with(|missing| *missing.borrow()) {
      return None;
    }
    if let Some(weight) = BEHAVIOR_CONTROL_MAXIMUM_OVERRIDE.with(|value| *value.borrow()) {
      return Some(weight);
    }
    // Native model coordinates only; these are not measured RefTime or trie-proof coefficients.
    Self::maximum_control_weight(context, step)?.checked_add(&Weight::from_parts(
      u64::from(behavior.atoms)
        + u64::from(behavior.metrics)
        + u64::from(behavior.counter_slots)
        + 1,
      u64::from(behavior.policy_bytes) + u64::from(behavior.monitor_bytes),
    ))
  }

  fn actual_behavior_control_weight(
    context: crate::StepControlWeightContext,
    step: &crate::StepOf<Test>,
    _behavior: crate::BehaviorControlWeightContext,
    maximum: Weight,
    execution: crate::StepControlExecution,
  ) -> Option<Weight> {
    if MISSING_BEHAVIOR_CONTROL_WEIGHT.with(|missing| *missing.borrow()) {
      return None;
    }
    Self::actual_control_weight(context, step, maximum, execution)
  }

  fn maximum_behavior_zero_step_control_weight(
    behavior: crate::BehaviorControlWeightContext,
  ) -> Option<Weight> {
    if MISSING_BEHAVIOR_CONTROL_WEIGHT.with(|missing| *missing.borrow()) {
      return None;
    }
    if let Some(weight) = BEHAVIOR_CONTROL_MAXIMUM_OVERRIDE.with(|value| *value.borrow()) {
      return Some(weight);
    }
    // Native model coordinates; no production RefTime or trie-proof coefficient is supplied.
    <crate::weights::TestWeightInfo as crate::weights::WeightInfo>::scheduler_inner_zero_step_complete().checked_add(&Weight::from_parts(
      u64::from(behavior.atoms) + u64::from(behavior.metrics) + u64::from(behavior.counter_slots) + 1,
      u64::from(behavior.policy_bytes) + u64::from(behavior.monitor_bytes),
    ))
  }

  fn actual_behavior_zero_step_control_weight(
    _behavior: crate::BehaviorControlWeightContext,
    maximum: Weight,
    _closed: bool,
  ) -> Option<Weight> {
    if MISSING_BEHAVIOR_CONTROL_WEIGHT.with(|missing| *missing.borrow())
      || MISSING_STEP_CONTROL_ACTUAL_WEIGHT.with(|missing| *missing.borrow())
    {
      return None;
    }
    STEP_CONTROL_ACTUAL_WEIGHT_OVERRIDE
      .with(|override_weight| (*override_weight.borrow()).or(Some(maximum)))
  }
}

pub fn set_task_effect_actual_weight_override(weight: Option<Weight>) {
  TASK_EFFECT_ACTUAL_WEIGHT_OVERRIDE.with(|value| *value.borrow_mut() = weight);
}

pub fn set_missing_task_effect_actual_weight(missing: bool) {
  MISSING_TASK_EFFECT_ACTUAL_WEIGHT.with(|value| *value.borrow_mut() = missing);
}

pub struct MockTaskEffectWeight;

impl crate::TaskEffectWeightProvider<crate::TaskOf<Test>> for MockTaskEffectWeight {
  fn production_weight_identity() -> Option<[u8; 32]> {
    Some([42; 32])
  }

  fn maximum_effect_weight(_: &crate::TaskOf<Test>) -> Option<Weight> {
    Some(Weight::from_parts(33, 44))
  }

  fn actual_effect_weight(
    _: &crate::TaskOf<Test>,
    execution: crate::TaskEffectExecution,
  ) -> Option<Weight> {
    if MISSING_TASK_EFFECT_ACTUAL_WEIGHT.with(|missing| *missing.borrow()) {
      return None;
    }
    TASK_EFFECT_ACTUAL_WEIGHT_OVERRIDE.with(|override_weight| {
      override_weight.borrow().or_else(|| {
        Some(match execution {
          crate::TaskEffectExecution::NotInvoked => Weight::zero(),
          crate::TaskEffectExecution::Invoked => Weight::from_parts(33, 44),
        })
      })
    })
  }
}

pub struct MockGenesisSystemActors;

impl crate::GenesisSystemActors<AccountId, crate::ActorContractOf<Test>>
  for MockGenesisSystemActors
{
  fn system_actors() -> Vec<TestGenesisActor> {
    GENESIS_ACTOR_SPECS.with(|actors| actors.borrow().clone())
  }
}

pub struct MockTime;

pub struct TestCadenceTickMillis;

impl Get<u64> for TestCadenceTickMillis {
  fn get() -> u64 {
    CADENCE_TICK_MILLIS.with(|value| *value.borrow())
  }
}

pub fn set_cadence_tick_millis(value: u64) {
  CADENCE_TICK_MILLIS.with(|period| *period.borrow_mut() = value);
}

impl Time for MockTime {
  type Moment = u64;

  fn now() -> Self::Moment {
    System::block_number().saturating_mul(500)
  }
}

impl pallet_deos_actors::Config for Test {
  type AssetId = TestAsset;
  type Balance = Balance;
  type FeeNativeAssetId = NativeAsset;
  type AssetOps = MockAssetOps;
  type AdmissionCertificateAuthority = MockAdmissionCertificateAuthority;
  type StepControlWeight = MockStepControlWeight;
  type PipelineControlWeight = ();
  type TaskEffectWeight = MockTaskEffectWeight;
  type ObservationFeedId = u32;
  type ObservationProvider = MockObservationProvider;
  type FundingAuthority = MockFundingAuthority;
  type SovereignAccountDeriver = MockSovereignAccountDeriver;
  type SovereignAccountPolicy = MockSovereignAccountPolicy;
  type DexOps = MockDexOps;
  type StakingOps = MockStakingOps;
  type LiquidityOps = MockLiquidityOps;
  type Time = MockTime;
  type CadenceTickMillis = TestCadenceTickMillis;
  type MinWindowLength = frame::traits::ConstU64<100>;
  type PalletId = ActorsPalletId;
  type SystemOrigin = EnsureRoot<AccountId>;
  type GlobalBreakerOrigin = EnsureRoot<AccountId>;
  type MaxParkedBalanceWatches = ConstU32<4>;
  type MaxContractSteps = ConstU32<12>;
  type MaxBehaviorClauses = ConstU32<4>;
  type MaxBehaviorAtomsPerClause = ConstU32<4>;
  type MaxFundingTrackedAssets = ConstU32<10>;
  type MaxPreconditionClauses = ConstU32<4>;
  type MaxPredicatesPerClause = ConstU32<4>;
  type MaxPredicatesPerStep = ConstU32<4>;
  type MaxOwnerSlots = ConstU8<255>;
  type MaxExecutionsPerBlock = ConstU32<3>;
  type MaxQueueLength = ConstU32<1024>;
  type QueuePageSize = ConstU32<32>;
  type WakeupPageSize = ConstU32<32>;
  type MaxQueueEntriesScannedPerBlock = TestMaxQueueEntriesScannedPerBlock;
  type WakeupWeightLimit = TestWakeupWeightLimit;
  type MaxWakeupsPerBlock = ConstU32<64>;
  type MaxSweepBatch = TestMaxSweepBatch;
  type MaxWhitelistSize = ConstU32<16>;
  type TargetBlockTime = ConstU64<63_116>;
  type MaxExecutionDelayBlocks = TestMaxExecutionDelayBlocks;
  type MaxTemporalDelayTicks = TestMaxTemporalDelayTicks;
  type MaxIdleStarvationBlocks = TestMaxIdleStarvationBlocks;
  type ActorOnIdleReserve = TestActorOnIdleReserve;
  type MaxAutoCloseNonceHorizon = TestMaxAutoCloseNonceHorizon;
  type MaxActiveActors = ConstU32<10_000>;
  type MaxActorIdentities = ConstU32<10_000>;
  type MaxSystemSovereigns = ConstU32<10_000>;
  type ActorCreationFee = TestActorCreationFee;
  type RuntimeHoldReason = RuntimeHoldReason;
  type StateHoldCurrency = Balances;
  type ActorStateHoldBase = ConstU128<1>;
  type ActorStateHoldPerByte = ConstU128<1>;
  type WeightToFee = TestWeightToFee;
  type FeeSink = TestFeeSink;
  type FeeCollector = MockFeeCollector;
  type FinancialWaitBacking = MockFinancialWaitBacking;
  type DeclarativeLifecycleGate = MockDeclarativeLifecycleGate;
  type MaxConsecutiveFailures = TestMaxConsecutiveFailures;
  type MaxRetryAttempts = ConstU32<10>;
  type MinUserBalance = TestMinUserBalance;
  type WeightInfo = crate::weights::TestWeightInfo;
  type BlockResourceBudget = TestBlockResourceBudget;
  type PrepassContext = ();
  type GenesisSystemActors = MockGenesisSystemActors;
  type SystemActorContractValidator = MockSystemValidator;
  #[cfg(feature = "runtime-benchmarks")]
  type BenchmarkHelper = MockBenchmarkHelper;
}

pub const TEST_INITIAL_BALANCE: Balance = 10_000_000_000_000;

pub fn new_test_ext() -> polkadot_sdk::sp_io::TestExternalities {
  new_test_ext_with_genesis_actors(Vec::new())
}

pub fn new_test_ext_with_genesis_actors(
  actors: Vec<TestGenesisActor>,
) -> polkadot_sdk::sp_io::TestExternalities {
  TestMaxQueueEntriesScannedPerBlock::set(1024);
  let mut t = polkadot_sdk::frame_system::GenesisConfig::<Test>::default()
    .build_storage()
    .unwrap();

  polkadot_sdk::pallet_balances::GenesisConfig::<Test> {
    balances: vec![
      (ALICE, TEST_INITIAL_BALANCE),
      (BOB, TEST_INITIAL_BALANCE),
      (CHARLIE, TEST_INITIAL_BALANCE),
      (0, TEST_INITIAL_BALANCE),
      (255, TEST_INITIAL_BALANCE),
      (999, 1), // FeeSink ED
    ],
    dev_accounts: None,
  }
  .assimilate_storage(&mut t)
  .unwrap();

  let previous = GENESIS_ACTOR_SPECS.with(|specs| specs.replace(actors));
  let genesis = crate::GenesisConfig::<Test> {
    user_creation_enabled: true,
    ..Default::default()
  }
  .assimilate_storage(&mut t);
  GENESIS_ACTOR_SPECS.with(|specs| specs.replace(previous));
  genesis.unwrap();

  let mut ext = polkadot_sdk::sp_io::TestExternalities::new(t);
  ext.execute_with(|| {
    reset_mock_adapters();
  });
  ext
}

#[test]
fn mock_asset_balances_preserve_presence_self_transfer_and_nested_rollback() {
  new_test_ext().execute_with(|| {
    let asset = TestAsset::Local(901);
    MockAssetOps::mint(&ALICE, asset, 10).unwrap();
    assert_eq!(MockAssetOps::stored_asset_balance(&BOB, asset), None);
    MockAssetOps::transfer(&ALICE, &ALICE, asset, 3).unwrap();
    assert_eq!(MockAssetOps::total_balance(&ALICE, asset), 10);
    let root = polkadot_sdk::sp_io::storage::root(polkadot_sdk::sp_runtime::StateVersion::V1);
    polkadot_sdk::frame_support::storage::with_transaction_unchecked(|| {
      MockAssetOps::transfer(&ALICE, &BOB, asset, 10).unwrap();
      assert_eq!(MockAssetOps::stored_asset_balance(&ALICE, asset), Some(0));
      assert_eq!(MockAssetOps::stored_asset_balance(&BOB, asset), Some(10));
      polkadot_sdk::frame_support::storage::with_transaction_unchecked(|| {
        MockAssetOps::transfer(&BOB, &ALICE, asset, 4).unwrap();
        polkadot_sdk::frame_support::storage::TransactionOutcome::Commit(())
      });
      assert_eq!(MockAssetOps::balance(&ALICE, asset), 4);
      assert_eq!(MockAssetOps::balance(&BOB, asset), 6);
      polkadot_sdk::frame_support::storage::TransactionOutcome::Rollback(())
    });
    assert_eq!(MockAssetOps::balance(&ALICE, asset), 10);
    assert_eq!(MockAssetOps::stored_asset_balance(&BOB, asset), None);
    assert_eq!(
      polkadot_sdk::sp_io::storage::root(polkadot_sdk::sp_runtime::StateVersion::V1),
      root
    );
    assert!(MockAssetOps::transfer(&ALICE, &BOB, asset, 11).is_err());
    assert_eq!(
      polkadot_sdk::sp_io::storage::root(polkadot_sdk::sp_runtime::StateVersion::V1),
      root
    );
  });
}

pub fn set_fail_create_checkpoint(value: bool) {
  FAIL_CREATE_CHECKPOINT.with(|v| *v.borrow_mut() = value);
}

pub fn fee_collections() -> alloc::vec::Vec<Balance> {
  FEE_COLLECTIONS.with(|collections| collections.borrow().clone())
}

pub fn clear_fee_collections() {
  FEE_COLLECTIONS.with(|collections| collections.borrow_mut().clear());
}

pub fn set_balance_read_hook(hook: impl FnOnce() + 'static) {
  BALANCE_READ_HOOK.with(|value| *value.borrow_mut() = Some(alloc::boxed::Box::new(hook)));
}

pub fn set_fee_collection_hook(hook: impl FnOnce() + 'static) {
  FEE_COLLECTION_HOOK.with(|value| *value.borrow_mut() = Some(alloc::boxed::Box::new(hook)));
}

pub fn set_fail_fee_sink_transfer(value: bool) {
  FAIL_FEE_SINK_TRANSFER.with(|v| *v.borrow_mut() = value);
}

pub fn set_fail_fee_sink_transfer_from(value: Option<AccountId>) {
  FAIL_FEE_SINK_TRANSFER_FROM.with(|v| *v.borrow_mut() = value);
}

pub(crate) fn control_atomicity_checkpoint(_actor_id: u64) -> DispatchResult {
  let should_fail = FAIL_CREATE_CHECKPOINT.with(|v| *v.borrow());
  if should_fail {
    return Err(DispatchError::Other("AtomicityCreateCheckpointFailed"));
  }
  Ok(())
}
