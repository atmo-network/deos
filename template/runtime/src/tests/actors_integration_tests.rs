use super::common::{
  ALICE, ASSET_A, BOB, CHARLIE, add_liquidity, create_pool, create_test_asset, deos_router_account,
  mint_tokens, seeded_synthetic_actor_test_ext, seeded_test_ext, set_consensus_timestamp,
  synthetic_actor_test_ext, update_actor_contract_partial,
};
#[cfg(feature = "runtime-benchmarks")]
#[test]
fn benchmark_liquidity_output_bound_recovers_from_real_funding() {
  use crate::configs::actor_config::RuntimeActorsBenchmarkHelper as Helper;
  use pallet_deos_actors::BenchmarkHelper;
  use polkadot_sdk::pallet_asset_conversion::PoolLocator;
  super::common::new_test_ext().execute_with(|| {
    let owner = AccountId::new([0x91; 32]);
    let (asset_a, asset_b, amount_a, amount_b) = Helper::setup_add_liquidity(&owner).unwrap();
    let minimum_lp = amount_a.min(amount_b);
    assert_eq!(asset_a, AssetKind::Native);
    let setup_fee: Balance =
      <Runtime as polkadot_sdk::pallet_asset_conversion::Config>::PoolSetupFee::get();
    assert_eq!(setup_fee, 0);
    let snapshot = || Helper::liquidity_snapshot(&owner, asset_a, asset_b).unwrap();
    let caps = || {
      (
        TmctolAssetOps::balance(&owner, asset_a) / 2,
        TmctolAssetOps::balance(&owner, asset_b) / 2,
      )
    };
    let root = || polkadot_sdk::sp_io::storage::root(polkadot_sdk::sp_runtime::StateVersion::V1);
    let initial = root();
    let initial_snapshot = snapshot();
    assert!(initial_snapshot.pool.is_none());
    assert_eq!(root(), initial);
    let first = caps();
    let failure =
      TmctolLiquidityOps::add_liquidity(&owner, asset_a, asset_b, first.0, first.1, minimum_lp)
        .unwrap_err();
    assert_eq!(failure.retry, pallet_deos_actors::RetryClass::Temporary);
    assert_eq!(failure.error, DispatchError::Other("MinimumLpOutputNotMet"));
    assert_eq!(root(), initial);
    assert_eq!(snapshot(), initial_snapshot);
    assert!(crate::AssetConversion::get_reserves(asset_a, asset_b).is_err());
    TmctolAssetOps::mint(&owner, asset_a, amount_a.checked_mul(2).unwrap()).unwrap();
    TmctolAssetOps::mint(&owner, asset_b, amount_b).unwrap();
    let second = caps();
    assert!(second.0 > first.0 && second.1 > first.1);
    let funded = root();
    let funded_snapshot = snapshot();
    assert_eq!(root(), funded);
    let verify = |outcome: (Balance, Balance, Balance)| {
      let before_query = root();
      let observed = snapshot();
      assert_eq!(root(), before_query);
      let observed_pool = observed.pool.as_ref().unwrap();
      assert_eq!(observed_pool.reserves, (outcome.0, outcome.1));
      assert_eq!(observed_pool.lp_balance, outcome.2);
      assert_eq!(
        funded_snapshot.input_balances.0 - observed.input_balances.0,
        outcome.0
      );
      assert_eq!(
        funded_snapshot.input_balances.1 - observed.input_balances.1,
        outcome.1
      );
      assert_eq!(
        funded_snapshot.native_free - observed.native_free,
        outcome.0 + (observed.native_reserved - funded_snapshot.native_reserved)
      );
      assert!(outcome.0 > 0 && outcome.0 <= second.0);
      assert!(outcome.1 > 0 && outcome.1 <= second.1);
      assert!(outcome.2 >= minimum_lp);
      let id = <Runtime as polkadot_sdk::pallet_asset_conversion::Config>::PoolLocator::pool_id(
        &asset_a, &asset_b,
      )
      .unwrap();
      let pool = polkadot_sdk::pallet_asset_conversion::Pools::<Runtime>::get(id).unwrap();
      assert_eq!(observed_pool.lp_asset, AssetKind::Local(pool.lp_token));
      assert_eq!(Assets::balance(pool.lp_token, &owner), outcome.2);
      assert!(crate::AssetConversion::get_reserves(asset_a, asset_b).is_ok());
    };
    polkadot_sdk::frame_support::storage::with_transaction_unchecked(|| {
      let outcome =
        TmctolLiquidityOps::add_liquidity(&owner, asset_a, asset_b, second.0, second.1, minimum_lp)
          .unwrap();
      verify(outcome);
      polkadot_sdk::frame_support::storage::TransactionOutcome::Rollback(())
    });
    assert_eq!(root(), funded);
    assert_eq!(snapshot(), funded_snapshot);
    let outcome =
      TmctolLiquidityOps::add_liquidity(&owner, asset_a, asset_b, second.0, second.1, minimum_lp)
        .unwrap();
    verify(outcome);
  });
}

#[cfg(feature = "runtime-benchmarks")]
#[test]
fn benchmark_small_liquidity_inputs_fail_permanently_without_pool_residue() {
  use crate::configs::actor_config::RuntimeActorsBenchmarkHelper as Helper;
  use pallet_deos_actors::BenchmarkHelper;
  super::common::new_test_ext().execute_with(|| {
    let owner = AccountId::new([0x92; 32]);
    let (asset_a, asset_b, amount_a, amount_b) = Helper::setup_add_liquidity(&owner).unwrap();
    let root = || polkadot_sdk::sp_io::storage::root(polkadot_sdk::sp_runtime::StateVersion::V1);
    let before = root();
    let snapshot = Helper::liquidity_snapshot(&owner, asset_a, asset_b).unwrap();
    assert!(snapshot.pool.is_none());
    let failure = TmctolLiquidityOps::add_liquidity(&owner, asset_a, asset_b, 1, 1, 1).unwrap_err();
    assert_eq!(
      failure.retry,
      pallet_deos_actors::RetryClass::Permanent,
      "{failure:?}"
    );
    assert_eq!(root(), before);
    assert_eq!(
      Helper::liquidity_snapshot(&owner, asset_a, asset_b).unwrap(),
      snapshot
    );
    assert_eq!(
      TmctolLiquidityOps::add_liquidity(&owner, asset_a, asset_b, 1, 1, 1).unwrap_err(),
      failure
    );
    assert_eq!(root(), before);
    polkadot_sdk::frame_support::storage::with_transaction_unchecked(|| {
      let outcome =
        TmctolLiquidityOps::add_liquidity(&owner, asset_a, asset_b, amount_a, amount_b, 1).unwrap();
      assert!(outcome.2 > 1);
      assert!(
        Helper::liquidity_snapshot(&owner, asset_a, asset_b)
          .unwrap()
          .pool
          .is_some()
      );
      polkadot_sdk::frame_support::storage::TransactionOutcome::Rollback(())
    });
    assert_eq!(root(), before);
    assert_eq!(
      Helper::liquidity_snapshot(&owner, asset_a, asset_b).unwrap(),
      snapshot
    );
  });
}

#[cfg(feature = "runtime-benchmarks")]
#[test]
fn benchmark_asset_account_presence_is_read_only_and_transactional() {
  use crate::configs::actor_config::RuntimeActorsBenchmarkHelper as Helper;
  use pallet_deos_actors::BenchmarkHelper;
  super::common::new_test_ext().execute_with(|| {
    let asset = Helper::setup_predicate_assets(&ALICE, 2)
      .unwrap()
      .into_iter()
      .find(|asset| matches!(asset, AssetKind::Local(_)))
      .unwrap();
    let root = || polkadot_sdk::sp_io::storage::root(polkadot_sdk::sp_runtime::StateVersion::V1);
    let absent = root();
    assert_eq!(Helper::asset_account_exists(&BOB, asset), Some(false));
    assert_eq!(Helper::asset_account_exists(&BOB, AssetKind::Native), None);
    assert_eq!(root(), absent);
    polkadot_sdk::frame_support::storage::with_transaction_unchecked(|| {
      TmctolAssetOps::mint(&BOB, asset, 100).unwrap();
      let populated = root();
      assert_eq!(Helper::asset_account_exists(&BOB, asset), Some(true));
      assert_eq!(root(), populated);
      polkadot_sdk::frame_support::storage::TransactionOutcome::Rollback(())
    });
    assert_eq!(Helper::asset_account_exists(&BOB, asset), Some(false));
    assert_eq!(root(), absent);
  });
}

macro_rules! update_actor_contract_partial {
  ($origin:expr, $actor:expr, $value:expr $(,)?) => {
    update_actor_contract_partial($origin, $actor, $value)
  };
  ($origin:expr, $actor:expr, $first:expr, $second:expr $(,)?) => {
    update_actor_contract_partial($origin, $actor, ($first, $second))
  };
}

use crate::{
  AccountId, Actors, Address, Assets, Balance, Balances, Executive, MessageQueue, Oracle, Runtime,
  RuntimeCall, RuntimeEvent, RuntimeHoldReason, RuntimeOrigin, Session, SessionRotation, Signature,
  Staking, System, TxExtension, UncheckedExtrinsic, XcmpQueue,
  configs::{
    AuraExtFixedWeight, AuraFixedWeight, AuthorshipFixedWeight, BlockResourceBudgetValue,
    DmpFixedWeight, FixedBlockWeight, FixedBlockWeightComponentsValue,
    MaxInboundDownwardMessagesPerContext, MaxInboundHorizontalChannelsPerContext,
    MaxInboundHorizontalMessagesPerContext, MaximumContextMeasuredWeight,
    MessageQueueServiceWeight, ReservedDmpWeight, ReservedXcmpWeight, RuntimeAddressEventIngress,
    SessionRotationFixedWeight, XcmMigrationMaximumWeight, XcmVersionDiscoveryFixedWeight,
    XcmpRegisteredFixedWeight,
    actor_config::{
      ActorControlInitializationWeight, ActorOnIdleReserve, RuntimeAdmissionCertificateAuthority,
      RuntimeStepControlWeight, TmctolAssetOps, TmctolDexOps, TmctolFeeCollector,
      TmctolGenesisSystemActors, TmctolLiquidityOps, TmctolTaskEffectWeight,
      classify_remove_liquidity_failure, classify_router_execution_failure,
      classify_router_failure, validate_remove_liquidity_output,
    },
    address_event_ingress::AddressEventIngressExtension,
    deos_router_config::{AssetConversionAdapter, market_execution_failure},
    governance_config::GovernanceFixedWeight,
    resource_meter::BlockResourceMeterExtension,
  },
};
use alloc::{
  boxed::Box,
  collections::{BTreeMap, BTreeSet},
};
use codec::Encode;
#[cfg(feature = "benchmark-authority-scaffolding")]
use pallet_deos_actors::StakingOps;
use pallet_deos_actors::adapters::SovereignAccountPolicy;
use pallet_deos_actors::{
  ActorContract, ActorId, ActorType, AdmissionCertificateAuthorityProvider, AmountResolution,
  AssetFilter, AssetFilterOf, AssetOps, AttemptDisposition, CloseReason, ContextMessageGeometry,
  ContextMessageLimits, ContractSteps, CycleResult, DexOps, Error, Event, ExecutionContext,
  FeeCollector, FundingSourcePolicy, IdleStarvationState, InputLimit, LiquidityOps, Mutability,
  OutcomeTotals, ParkedBalanceQualification, ProcessResidence, RetryClass, ScheduleWindow,
  SimulationMode, SourceFilter, SourceFilterOf, StepControlExecution, StepControlOutcome,
  StepControlPhase, StepControlPlacement, StepControlWeightContext, StepControlWeightProvider,
  StepErrorPolicy, StepOf, StepOutcome, StepSkippedReason, Task, TaskEffectExecution,
  TaskEffectWeightProvider, TaskOf, Trigger, WakeupKey, WeightInfo, certify_parked_balance_watch,
  classify_parked_balance_plan,
};
use pallet_deos_router::{AssetConversionApi, FeeRoutingAdapter};
use polkadot_sdk::frame_support::{
  BoundedVec, assert_noop, assert_ok,
  dispatch::{DispatchClass, GetDispatchInfo},
  traits::{
    Currency, ExistenceRequirement, Get, GetStorageVersion, Hooks, PalletInfoAccess,
    ReservableCurrency, StorageVersion,
    fungible::InspectHold,
    fungibles::{Inspect as FungiblesInspect, Mutate as FungiblesMutate},
    tokens::{
      Fortitude, Precision, Preservation,
      imbalance::{ImbalanceAccounting, UnsafeConstructorDestructor, UnsafeManualAccounting},
    },
  },
  weights::Weight,
};
use polkadot_sdk::sp_runtime::traits::{AccountIdConversion, TransactionExtension};
#[cfg(feature = "benchmark-authority-scaffolding")]
use polkadot_sdk::sp_runtime::transaction_validity::TransactionSource;
use polkadot_sdk::sp_runtime::{DispatchError, Perbill, generic};
use polkadot_sdk::sp_weights::WeightToFee;
use polkadot_sdk::{
  cumulus_primitives_core::{InboundDownwardMessage, InboundHrmpMessage, ParaId},
  sp_core::{Pair, crypto::Ss58Codec, sr25519},
};
use polkadot_sdk::{
  staging_xcm as xcm,
  staging_xcm_executor::{AssetsInHolding, traits::TransactAsset},
};
use primitives::AssetKind;

fn conservative_actor_resource_limits() -> (Weight, Weight) {
  let schedulable = ActorOnIdleReserve::get();
  let control = Perbill::from_percent(20) * schedulable;
  let shared = schedulable
    .checked_sub(&control)
    .expect("control share fits conservative schedulable reserve");
  let actor_base_turn = Perbill::from_percent(50) * shared;
  (control, actor_base_turn)
}

#[test]
fn admission_authority_is_storage_independent_and_covers_lifecycle_bindings() {
  use pallet_deos_actors::AdmissionCertificateAuthority;
  type Lifecycle = crate::weights::pallet_deos_actors::SubstrateWeight<Runtime>;

  // Calling without externalities rejects accidental dependence on runtime storage.
  let authority = RuntimeAdmissionCertificateAuthority::current().expect("configured authority");
  assert_eq!(
    authority.production_weight_identity,
    AdmissionCertificateAuthority::compose_production_weight_identity(
      RuntimeStepControlWeight::production_weight_identity().unwrap(),
      <TmctolTaskEffectWeight as TaskEffectWeightProvider<TaskOf<Runtime>>>::production_weight_identity().unwrap(),
    )
  );
  let lifecycle = [
    Lifecycle::create_user_actor(),
    Lifecycle::create_user_actor_at_slot(),
    Lifecycle::create_system_actor(),
    Lifecycle::create_system_actor_at_sovereign_id(),
    Lifecycle::create_dormant_system_actor(),
    Lifecycle::activate_actor(),
    Lifecycle::deactivate_actor(),
    Lifecycle::pause_actor(),
    Lifecycle::resume_actor(),
    Lifecycle::update_contract(),
    Lifecycle::close_actor(),
    // The certificate covers destruction authority too, so the policy-bearing Close owner belongs
    // to the lifecycle owners the maximum must dominate.
    Lifecycle::close_actor_policy_bearing(),
    Lifecycle::run_cancel(),
  ];
  let maximum = authority.maximum_lifecycle_weight;
  assert!(lifecycle.iter().all(|weight| weight.all_lte(maximum)));
  assert!(
    lifecycle
      .iter()
      .any(|weight| weight.ref_time() == maximum.ref_time())
  );
  assert!(
    lifecycle
      .iter()
      .any(|weight| weight.proof_size() == maximum.proof_size())
  );

  seeded_test_ext().execute_with(|| {
    for block in [1, 10_000] {
      System::set_block_number(block);
      let before = polkadot_sdk::sp_io::storage::root(polkadot_sdk::sp_runtime::StateVersion::V1);
      assert_eq!(
        RuntimeAdmissionCertificateAuthority::current(),
        Some(authority)
      );
      assert_eq!(
        polkadot_sdk::sp_io::storage::root(polkadot_sdk::sp_runtime::StateVersion::V1),
        before
      );
    }
  });
}

#[test]
fn admission_authority_binds_behavior_limits_to_certificate_identity() {
  let clauses = <Runtime as pallet_deos_actors::Config>::MaxBehaviorClauses::get();
  let atoms = <Runtime as pallet_deos_actors::Config>::MaxBehaviorAtomsPerClause::get();
  let authority = RuntimeAdmissionCertificateAuthority::current().expect("configured authority");
  assert_eq!(
    authority.configured_bounds_commitment,
    RuntimeAdmissionCertificateAuthority::configured_bounds_with_behavior_limits(clauses, atoms)
  );
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let steps = transfer_contract_steps(BOB, AssetKind::Native, crate::EXISTENTIAL_DEPOSIT);
    prefund_active_user_creation(&ALICE, &steps);
    let actor_id = Actors::next_actor_id();
    let contract = user_active_contract(manual_schedule(), None, steps);
    type Authority = <Runtime as pallet_deos_actors::Config>::AdmissionCertificateAuthority;
    if Authority::current()
      .and_then(Authority::user_identity_capacity)
      .is_some()
    {
      assert_ok!(Actors::create_user_actor(
        RuntimeOrigin::signed(ALICE),
        Mutability::Mutable,
        contract,
      ));
    } else {
      assert_noop!(
        Actors::create_user_actor(
          RuntimeOrigin::signed(ALICE),
          Mutability::Mutable,
          contract.clone(),
        ),
        Error::<Runtime>::UserAdmissionUnavailable
      );
      // Certificate identity is class-neutral; ordinary production capacity cannot create a
      // User fixture. Preserve the certificate assertions through independent System authority.
      assert_ok!(Actors::create_system_actor(
        RuntimeOrigin::root(),
        ALICE,
        Mutability::Mutable,
        contract,
      ));
    }
    let pallet_deos_actors::ActorSemanticState::Active(semantic) =
      pallet_deos_actors::ActorSemanticStates::<Runtime>::get(actor_id).unwrap()
    else {
      panic!("active test Actor")
    };
    let admitted = semantic.admission;
    assert_eq!(
      admitted.configured_bounds_commitment,
      authority.configured_bounds_commitment
    );
    let before = polkadot_sdk::sp_io::storage::root(crate::VERSION.state_version());
    for limits in [(clauses + 1, atoms), (clauses, atoms + 1)] {
      let changed = RuntimeAdmissionCertificateAuthority::configured_bounds_with_behavior_limits(
        limits.0, limits.1,
      );
      assert_ne!(changed, admitted.configured_bounds_commitment);
      let other = pallet_deos_actors::ActorAdmissionCertificateOf::<Runtime>::new(
        admitted.semantic_contract_id,
        admitted.body_commitment,
        admitted.wake_qualification,
        admitted.runtime_actor_semantics_version,
        admitted.production_weight_identity,
        admitted.body_geometry_version,
        changed,
        admitted.maximum_lifecycle_weight,
      );
      assert!(other.has_valid_identity());
      assert_ne!(other.admission_identity, admitted.admission_identity);
      assert_eq!(other.semantic_contract_id, admitted.semantic_contract_id);
      assert_eq!(other.body_commitment, admitted.body_commitment);
      assert_eq!(
        other.production_weight_identity,
        admitted.production_weight_identity
      );
    }
    assert_eq!(
      polkadot_sdk::sp_io::storage::root(crate::VERSION.state_version()),
      before
    );
  });
}

#[test]
fn task_effect_weight_provider_owns_all_task_families() {
  assert!(
    <TmctolTaskEffectWeight as TaskEffectWeightProvider<TaskOf<Runtime>>>::production_weight_identity()
      .is_some()
  );
  assert!(RuntimeAdmissionCertificateAuthority::current().is_some());
  let actor_base_turn = BlockResourceBudgetValue::get().limits().actor_base_turn();
  let assert_settlement = |task: &TaskOf<Runtime>| {
    // No externalities: any provider storage/ledger/observation access must fail here.
    let max_steps = <Runtime as pallet_deos_actors::Config>::MaxContractSteps::get();
    let max_predicates = <Runtime as pallet_deos_actors::Config>::MaxPredicatesPerStep::get();
    let chunk_size = pallet_deos_actors::MAX_STEPS_PER_TAIL_CHUNK;
    for predicates in 0..=max_predicates {
      let precondition = (predicates != 0).then(|| pallet_deos_actors::Precondition {
        clauses: (0..predicates)
          .map(|threshold| {
            BoundedVec::try_from(vec![pallet_deos_actors::Predicate::BlockNumberAbove {
              threshold,
            }])
            .expect("one predicate fits")
          })
          .collect::<Vec<_>>()
          .try_into()
          .expect("reference singleton DNF fits"),
      });
      let step = StepOf::<Runtime> {
        task: task.clone(),
        precondition,
        on_error: StepErrorPolicy::AbortCycle,
      };
      for step_count in 1..=max_steps {
        for cursor in 0..step_count {
          let steps_in_fragment = if cursor == 0 {
            1
          } else {
            let first = 1 + ((cursor - 1) / chunk_size) * chunk_size;
            (step_count - first).min(chunk_size)
          };
          let context = StepControlWeightContext {
            cursor,
            steps_in_fragment,
            opening_tail_chunks: if cursor == 0 {
              (step_count - 1).div_ceil(chunk_size)
            } else {
              0
            },
            predicate_evaluation_units: predicates,
          };
          let control = RuntimeStepControlWeight::maximum_control_weight(context, &step)
            .expect("every reference creation context has a pure control reservation");
          assert!(control.ref_time() > 0);
          assert!(control.proof_size() > 0);
        }
      }
    }
    let maximum = TmctolTaskEffectWeight::maximum_effect_weight(task)
      .expect("every runtime Task shape has a production effect reservation");
    assert_eq!(
      TmctolTaskEffectWeight::actual_effect_weight(task, TaskEffectExecution::NotInvoked),
      Some(Weight::zero()),
      "NotInvoked must release the complete effect reservation",
    );
    assert_eq!(
      TmctolTaskEffectWeight::actual_effect_weight(task, TaskEffectExecution::Invoked),
      Some(maximum),
      "Invoked must settle to the matching Task-family reservation",
    );
    assert!(maximum.all_lte(actor_base_turn));
    maximum
  };
  let swap = TaskOf::<Runtime>::SwapIn {
    asset_in: AssetKind::Native,
    amount_in: AmountResolution::Fixed(1),
    asset_out: AssetKind::Local(ASSET_A),
    slippage_tolerance: Perbill::zero(),
  };
  let swap_weight = assert_settlement(&swap);
  assert!(swap_weight.ref_time() > 0);
  assert!(swap_weight.proof_size() > 0);
  for task in [
    TaskOf::<Runtime>::Stake {
      asset: AssetKind::Native,
      amount: AmountResolution::Fixed(1),
    },
    TaskOf::<Runtime>::Unstake {
      asset: AssetKind::Native,
      shares: AmountResolution::Fixed(1),
    },
  ] {
    let weight = assert_settlement(&task);
    assert!(weight.ref_time() > 0);
    assert!(weight.proof_size() > 0);
  }
  assert_eq!(
    assert_settlement(&TaskOf::<Runtime>::StopCycle),
    Weight::zero()
  );
  let transfer = TaskOf::<Runtime>::Transfer {
    to: BOB,
    asset: AssetKind::Native,
    amount: AmountResolution::Fixed(1),
  };
  let transfer_weight = assert_settlement(&transfer);
  assert!(transfer_weight.ref_time() > 0);
  assert!(transfer_weight.proof_size() > 0);

  let remaining = alloc::vec![
    TaskOf::<Runtime>::SwapOut {
      asset_out: AssetKind::Local(ASSET_A),
      amount_out: AmountResolution::Fixed(1),
      asset_in: AssetKind::Native,
      input_limit: InputLimit::LiveQuote,
      slippage_tolerance: Perbill::zero(),
    },
    TaskOf::<Runtime>::AddLiquidity {
      asset_a: AssetKind::Native,
      asset_b: AssetKind::Local(ASSET_A),
      amount_a: AmountResolution::Fixed(1),
      amount_b: AmountResolution::Fixed(1),
      min_lp_out: 1,
    },
    TaskOf::<Runtime>::RemoveLiquidity {
      lp_asset: AssetKind::Local(ASSET_A),
      asset_a: AssetKind::Native,
      asset_b: AssetKind::Local(ASSET_A),
      lp_amount: AmountResolution::Fixed(1),
      min_amount_a: 1,
      min_amount_b: 1,
    },
    TaskOf::<Runtime>::Burn {
      asset: AssetKind::Native,
      amount: AmountResolution::Fixed(1),
    },
    TaskOf::<Runtime>::Mint {
      asset: AssetKind::Native,
      amount: AmountResolution::Fixed(1),
    },
    TaskOf::<Runtime>::DonateLiquidity {
      asset_a: AssetKind::Native,
      asset_b: AssetKind::Local(ASSET_A),
      max_amount_a: AmountResolution::Fixed(1),
      max_ratio_error: Perbill::zero(),
    },
  ];
  for task in remaining {
    let weight = assert_settlement(&task);
    assert!(weight.ref_time() > 0);
    assert!(weight.proof_size() > 0);
  }
}

#[test]
fn encoded_control_resource_boundary() {
  use codec::MaxEncodedLen;
  use pallet_deos_actors::ActorStepResourceEnvelope;
  fn compact_width(value: u64) -> usize {
    if value < 1 << 6 {
      1
    } else if value < 1 << 14 {
      2
    } else if value < 1 << 30 {
      4
    } else {
      1 + usize::try_from((64 - value.leading_zeros()).div_ceil(8)).unwrap()
    }
  }
  for value in [
    0,
    63,
    64,
    16_383,
    16_384,
    (1 << 30) - 1,
    1 << 30,
    u32::MAX.into(),
    1 << 32,
    u64::MAX,
  ] {
    assert_eq!(compact_width(value), codec::Compact(value).encoded_size());
  }
  assert_eq!(ActorStepResourceEnvelope::max_encoded_len(), 36);
  type W = crate::weights::pallet_deos_actors::SubstrateWeight<Runtime>;
  let service = Actors::guaranteed_actor_service_weight().expect("reference service");
  let capacity = service
    .checked_sub(&Actors::scheduler_admission_overhead())
    .and_then(|remaining| remaining.checked_sub(&Actors::close_cleanup_weight_upper()))
    .expect("reference per-Step capacity");
  let effects = vec![
    ("transfer", W::task_transfer()),
    ("swap-in", W::task_dex_exact_in()),
    ("swap-out", W::task_dex_exact_out()),
    ("add-liquidity", W::task_add_liquidity()),
    ("remove-liquidity", W::task_remove_liquidity()),
    ("donate-liquidity", W::task_donate_liquidity()),
    ("burn", W::task_burn()),
    ("mint", W::task_mint()),
    ("stake", W::task_stake()),
    ("unstake", W::task_unstake()),
  ];
  for (_, effect) in &effects {
    assert!(
      effect.ref_time() <= u32::MAX.into(),
      "requalify the current effect corpus above its 32-bit RefTime region"
    );
  }
  let component_ceiling = [
    compact_width(capacity.ref_time()),
    compact_width(capacity.proof_size()),
    compact_width(u32::MAX.into()),
    compact_width(capacity.proof_size()),
  ];
  assert_eq!(component_ceiling, [6, 4, 5, 4]);
  let corpus_ceiling = component_ceiling.into_iter().sum::<usize>();
  assert!(corpus_ceiling < ActorStepResourceEnvelope::max_encoded_len());
  let step = make_step(Task::Transfer {
    asset: AssetKind::Native,
    to: BOB,
    amount: AmountResolution::Fixed(1),
  });
  let mut widest = 0;
  let mut witness = None;
  let mut contexts = 0;
  let mut inspect = |context: StepControlWeightContext| {
    let step = RuntimeStep {
      precondition: all_preconditions(transfer_matrix_predicates(
        context.predicate_evaluation_units,
      )),
      ..step.clone()
    };
    let control = RuntimeStepControlWeight::maximum_control_weight(context, &step)
      .expect("declared source context fits typed bounds");
    contexts += 1;
    for (effect_owner, effect) in &effects {
      if control
        .checked_add(effect)
        .expect("declaration sum fits Weight")
        .all_lte(capacity)
      {
        let resource = ActorStepResourceEnvelope {
          control,
          effect: *effect,
        };
        let component_widths = [
          compact_width(control.ref_time()),
          compact_width(control.proof_size()),
          compact_width(effect.ref_time()),
          compact_width(effect.proof_size()),
        ];
        let width = resource.encoded_size();
        assert_eq!(width, component_widths.into_iter().sum::<usize>());
        assert!(
          component_widths
            .iter()
            .zip(component_ceiling)
            .all(|(actual, upper)| *actual <= upper)
        );
        if width > widest {
          widest = width;
          witness = Some((context, control, *effect_owner, *effect));
        }
      }
    }
  };
  // A diagnostic declaration corpus, not an authorability or full storage-domain proof.
  // StopCycle folding and independent placement/policy/wait increments are outside this corpus.
  let tails = <Runtime as pallet_deos_actors::Config>::MaxContractSteps::get()
    .saturating_sub(1)
    .div_ceil(pallet_deos_actors::MAX_STEPS_PER_TAIL_CHUNK);
  let units = <Runtime as pallet_deos_actors::Config>::MaxPredicatesPerStep::get();
  for opening_tail_chunks in (0..=tails).rev() {
    for predicate_evaluation_units in 0..=units {
      inspect(StepControlWeightContext {
        cursor: 0,
        steps_in_fragment: 1,
        opening_tail_chunks,
        predicate_evaluation_units,
      });
    }
  }
  for steps_in_fragment in 1..=pallet_deos_actors::MAX_STEPS_PER_TAIL_CHUNK {
    for predicate_evaluation_units in 0..=units {
      inspect(StepControlWeightContext {
        cursor: 1,
        steps_in_fragment,
        opening_tail_chunks: 0,
        predicate_evaluation_units,
      });
    }
  }
  assert_eq!(
    widest, corpus_ceiling,
    "the current bare declaration corpus must attain its independently derived compact ceiling"
  );
  assert!(witness.is_some());
  println!(
    "Encoded bare resource corpus: contexts={contexts}, capacity={capacity:?}, component_ceiling={component_ceiling:?}, widest={widest}, schema_ceiling={}, source candidate={witness:?}",
    ActorStepResourceEnvelope::max_encoded_len()
  );
  for effect in effects {
    println!("Effect encoding domain: {effect:?}");
  }
}

#[test]
fn action_collection_control_is_reserved_and_settled_once_in_each_phase() {
  let step = make_step(Task::Transfer {
    asset: AssetKind::Native,
    to: BOB,
    amount: AmountResolution::Fixed(1),
  });
  let stop = make_step(Task::StopCycle);
  let collection = crate::weights::pallet_deos_actors::SubstrateWeight::<Runtime>::fee_collection();
  let receipt =
    crate::weights::pallet_deos_actors::SubstrateWeight::<Runtime>::action_invocation_receipt();
  for phase in [
    StepControlPhase::Opening,
    StepControlPhase::Running,
    StepControlPhase::Suspended,
  ] {
    let context = StepControlWeightContext {
      cursor: u32::from(phase == StepControlPhase::Running),
      steps_in_fragment: 1,
      opening_tail_chunks: 0,
      predicate_evaluation_units: 0,
    };
    let maximum = RuntimeStepControlWeight::maximum_control_weight(context, &step).unwrap();
    let stop_maximum = RuntimeStepControlWeight::maximum_control_weight(context, &stop).unwrap();
    assert_eq!(
      maximum,
      stop_maximum
        .saturating_add(collection)
        .saturating_add(receipt)
    );
    let execution = StepControlExecution {
      phase,
      outcome: StepControlOutcome::Completed,
      placement: StepControlPlacement::None,
      task_effect: TaskEffectExecution::NotInvoked,
      action_fee_collected: false,
    };
    let without =
      RuntimeStepControlWeight::actual_control_weight(context, &step, maximum, execution).unwrap();
    let system_invoked = StepControlExecution {
      task_effect: TaskEffectExecution::Invoked,
      ..execution
    };
    let system =
      RuntimeStepControlWeight::actual_control_weight(context, &step, maximum, system_invoked)
        .unwrap();
    if phase == StepControlPhase::Suspended {
      assert_eq!(
        system, without,
        "the coupled Suspended-head envelope conservatively includes receipt coverage"
      );
    } else {
      assert_eq!(system, without.saturating_add(receipt));
    }
    // The specialized unpredicated StopCycle reports Invoked without emitting a receipt.
    let stop_without =
      RuntimeStepControlWeight::actual_control_weight(context, &stop, stop_maximum, execution)
        .unwrap();
    assert_eq!(RuntimeStepControlWeight::actual_control_weight(
      context, &stop, stop_maximum, system_invoked,
    ).unwrap(), stop_without);
    // The current model retains a receipt allowance for predicated StopCycle even though the
    // canonical emitter excludes every StopCycle. This checks quote algebra, not emitted work.
    let predicated_stop = RuntimeStep {
      precondition: all_preconditions(transfer_matrix_predicates(2)),
      ..stop.clone()
    };
    let predicated_context = StepControlWeightContext {
      predicate_evaluation_units: predicated_stop
        .precondition
        .as_ref()
        .unwrap()
        .evaluation_units(),
      ..context
    };
    let predicated_maximum =
      RuntimeStepControlWeight::maximum_control_weight(predicated_context, &predicated_stop)
        .unwrap();
    // Fix the model context to isolate the receipt allowance; this counterfactual unpredicated
    // Step is an arithmetic witness, not an execution or benchmark fixture.
    let without_receipt =
      RuntimeStepControlWeight::maximum_control_weight(predicated_context, &stop).unwrap();
    assert_eq!(predicated_maximum, without_receipt.saturating_add(receipt));
    let predicated_without = RuntimeStepControlWeight::actual_control_weight(
      predicated_context,
      &predicated_stop,
      predicated_maximum,
      execution,
    )
    .unwrap();
    let predicated_invoked = RuntimeStepControlWeight::actual_control_weight(
      predicated_context,
      &predicated_stop,
      predicated_maximum,
      system_invoked,
    )
    .unwrap();
    if phase == StepControlPhase::Suspended {
      assert_eq!(predicated_invoked, predicated_without);
    } else {
      assert_eq!(
        predicated_invoked,
        predicated_without.saturating_add(receipt)
      );
    }

    let collected = StepControlExecution {
      action_fee_collected: true,
      ..system_invoked
    };
    let with =
      RuntimeStepControlWeight::actual_control_weight(context, &step, maximum, collected).unwrap();
    assert_eq!(with, system.saturating_add(collection));
    assert!(with.all_lte(maximum));
    assert!(
      RuntimeStepControlWeight::actual_control_weight(
        context,
        &step,
        maximum,
        StepControlExecution {
          action_fee_collected: true,
          ..execution
        },
      )
      .is_none()
    );
    assert!(
      RuntimeStepControlWeight::actual_control_weight(context, &stop, stop_maximum, collected)
        .is_none()
    );
    assert!(
      RuntimeStepControlWeight::actual_control_weight(context, &step, Weight::zero(), collected)
        .is_none()
    );
    if phase == StepControlPhase::Opening {
      assert!(
        RuntimeStepControlWeight::actual_control_weight(
          context,
          &step,
          maximum.saturating_add(Weight::from_parts(1, 0)),
          collected
        )
        .is_none()
      );
    }
  }
}

#[test]
fn runtime_step_control_predicate_domain_matches_current_step_bound() {
  use crate::configs::actor_config::{ActorMaxContractSteps, ActorMaxPredicatesPerStep};

  let predicate_limit = ActorMaxPredicatesPerStep::get();
  let tail_limit = ActorMaxContractSteps::get()
    .saturating_sub(1)
    .div_ceil(pallet_deos_actors::MAX_STEPS_PER_TAIL_CHUNK);
  for predicate_count in 0..=predicate_limit {
    let step = RuntimeStep {
      precondition: all_preconditions(transfer_matrix_predicates(predicate_count)),
      ..make_step(Task::StopCycle)
    };
    let units = step
      .precondition
      .as_ref()
      .map_or(0, |p| p.evaluation_units());
    assert_eq!(
      units, predicate_count,
      "one current-Step evaluation, not two"
    );
    for tails in 0..=tail_limit {
      let context = StepControlWeightContext {
        cursor: 0,
        steps_in_fragment: 1,
        opening_tail_chunks: tails,
        predicate_evaluation_units: units,
      };
      assert!(RuntimeStepControlWeight::maximum_control_weight(context, &step).is_some());
    }
    for steps_in_fragment in 1..=pallet_deos_actors::MAX_STEPS_PER_TAIL_CHUNK {
      let context = StepControlWeightContext {
        cursor: 1,
        steps_in_fragment,
        opening_tail_chunks: 0,
        predicate_evaluation_units: units,
      };
      assert!(RuntimeStepControlWeight::maximum_control_weight(context, &step).is_some());
    }
  }
  let step = RuntimeStep {
    precondition: all_preconditions(transfer_matrix_predicates(predicate_limit)),
    ..make_step(Task::StopCycle)
  };
  for cursor in [0, 1] {
    for units in [predicate_limit + 1, predicate_limit * 2] {
      let context = StepControlWeightContext {
        cursor,
        steps_in_fragment: 1,
        opening_tail_chunks: 0,
        predicate_evaluation_units: units,
      };
      assert_eq!(
        RuntimeStepControlWeight::maximum_control_weight(context, &step),
        None,
        "cursor {cursor} must reject the unreachable {units}-unit predicate context",
      );
    }
  }
}

#[test]
fn retained_control_only_opening_profile_weights_fit_admission() {
  use crate::configs::actor_config::{ActorMaxContractSteps, ActorMaxPredicatesPerStep};
  type W = crate::weights::pallet_deos_actors::SubstrateWeight<Runtime>;

  // A necessary numeric floor over the retained no-effect Manual fixtures, not proof that
  // these profiles cover other Tasks, Actor classes, Triggers, headers or predicate sources.
  // Task assets are representative; this quote comparison does not execute the fixtures.
  // Inspection/placement overlap and the final source/Weight binding need separate evidence.
  let tails = ActorMaxContractSteps::get()
    .saturating_sub(1)
    .div_ceil(pallet_deos_actors::MAX_STEPS_PER_TAIL_CHUNK);
  for opening_tail_chunks in 0..=tails {
    let mut profiles = vec![
      (
        "failed",
        Task::Unstake {
          asset: AssetKind::Native,
          shares: AmountResolution::Percent(Perbill::from_percent(50)),
        },
        W::scheduler_inner_opening_failed_max(opening_tail_chunks),
      ),
      (
        "retry",
        Task::Transfer {
          asset: AssetKind::Local(ASSET_A),
          to: BOB,
          amount: AmountResolution::Fixed(1),
        },
        W::scheduler_inner_opening_retry_max(opening_tail_chunks),
      ),
      (
        "complete",
        Task::StopCycle,
        W::scheduler_inner_opening_complete_max(opening_tail_chunks),
      ),
    ];
    if opening_tail_chunks > 0 {
      profiles.push((
        "progress",
        Task::AddLiquidity {
          asset_a: AssetKind::Native,
          asset_b: AssetKind::Local(ASSET_A),
          amount_a: AmountResolution::Percent(Perbill::one()),
          amount_b: AmountResolution::Percent(Perbill::one()),
          min_lp_out: 1,
        },
        W::scheduler_inner_opening_progress_max(opening_tail_chunks),
      ));
    }
    for (profile, task, retained_weight) in profiles {
      let step = RuntimeStep {
        precondition: all_preconditions(transfer_matrix_predicates(
          ActorMaxPredicatesPerStep::get(),
        )),
        task,
        on_error: if profile == "retry" {
          StepErrorPolicy::RetryLater {
            max_attempts: <Runtime as pallet_deos_actors::Config>::MaxRetryAttempts::get(),
          }
        } else {
          StepErrorPolicy::AbortCycle
        },
      };
      let context = StepControlWeightContext {
        cursor: 0,
        steps_in_fragment: 1,
        opening_tail_chunks,
        predicate_evaluation_units: step.precondition.as_ref().unwrap().evaluation_units(),
      };
      let maximum = RuntimeStepControlWeight::maximum_control_weight(context, &step).unwrap();
      assert!(
        retained_weight.all_lte(maximum),
        "{profile}, tails={opening_tail_chunks}: retained profile {retained_weight:?} exceeds model {maximum:?}",
      );
    }
  }
}

#[test]
fn predicated_stop_quote_retains_conservative_receipt_allowance() {
  use crate::configs::actor_config::{ActorMaxContractSteps, ActorMaxPredicatesPerStep};
  type W = crate::weights::pallet_deos_actors::SubstrateWeight<Runtime>;
  let step = RuntimeStep {
    precondition: all_preconditions(transfer_matrix_predicates(4)),
    ..make_step(Task::StopCycle)
  };
  for tails in 0..=ActorMaxContractSteps::get()
    .saturating_sub(1)
    .div_ceil(pallet_deos_actors::MAX_STEPS_PER_TAIL_CHUNK)
  {
    let context = StepControlWeightContext {
      cursor: 0,
      steps_in_fragment: 1,
      opening_tail_chunks: tails,
      predicate_evaluation_units: ActorMaxPredicatesPerStep::get(),
    };
    assert_eq!(
      context.predicate_evaluation_units,
      step.precondition.as_ref().unwrap().evaluation_units()
    );
    let maximum = RuntimeStepControlWeight::maximum_control_weight(context, &step).unwrap();
    let execution = StepControlExecution {
      phase: StepControlPhase::Opening,
      outcome: StepControlOutcome::Completed,
      placement: StepControlPlacement::Queue,
      task_effect: TaskEffectExecution::NotInvoked,
      action_fee_collected: false,
    };
    let without =
      RuntimeStepControlWeight::actual_control_weight(context, &step, maximum, execution).unwrap();
    let invoked = StepControlExecution {
      task_effect: TaskEffectExecution::Invoked,
      ..execution
    };
    let with =
      RuntimeStepControlWeight::actual_control_weight(context, &step, maximum, invoked).unwrap();
    assert_eq!(
      with,
      without.saturating_add(<W as WeightInfo>::action_invocation_receipt())
    );
    assert!(with.all_lte(maximum));
    let transfer = RuntimeStep {
      task: Task::Transfer {
        asset: AssetKind::Native,
        to: BOB,
        amount: AmountResolution::Fixed(1),
      },
      ..step.clone()
    };
    let transfer_maximum =
      RuntimeStepControlWeight::maximum_control_weight(context, &transfer).unwrap();
    assert_eq!(
      transfer_maximum,
      maximum.saturating_add(<W as WeightInfo>::fee_collection())
    );
    let user = StepControlExecution {
      action_fee_collected: true,
      ..invoked
    };
    assert_eq!(
      RuntimeStepControlWeight::actual_control_weight(context, &transfer, transfer_maximum, user),
      Some(with.saturating_add(<W as WeightInfo>::fee_collection()))
    );
  }
}

#[test]
fn runtime_step_control_models_bound_current_step_quotes() {
  // These are model-algebra checks, not evidence that benchmark scopes contain physical work.
  let step = StepOf::<Runtime> {
    precondition: None,
    task: TaskOf::<Runtime>::StopCycle,
    on_error: StepErrorPolicy::AbortCycle,
  };
  assert!(RuntimeStepControlWeight::production_weight_identity().is_some());
  let simple_context = StepControlWeightContext {
    cursor: 0,
    steps_in_fragment: 1,
    opening_tail_chunks: 0,
    predicate_evaluation_units: 0,
  };
  let simple = RuntimeStepControlWeight::maximum_control_weight(simple_context, &step)
    .expect("the production head branch is bounded");
  let simple_actual = RuntimeStepControlWeight::actual_control_weight(
    simple_context,
    &step,
    simple,
    StepControlExecution {
      task_effect: TaskEffectExecution::NotInvoked,
      action_fee_collected: false,
      phase: StepControlPhase::Opening,
      outcome: StepControlOutcome::Completed,
      placement: StepControlPlacement::None,
    },
  )
  .expect("simple completed branch has actual control evidence");
  assert!(simple_actual.all_lte(simple));
  assert!(simple_actual.ref_time() < simple.ref_time());
  let suspended_head_retry = RuntimeStepControlWeight::actual_control_weight(
    simple_context,
    &step,
    simple,
    StepControlExecution {
      task_effect: TaskEffectExecution::NotInvoked,
      action_fee_collected: false,
      phase: StepControlPhase::Suspended,
      outcome: StepControlOutcome::Suspended,
      placement: StepControlPlacement::Wakeup,
    },
  )
  .expect("Suspended-head retry actual evidence exists");
  assert_eq!(suspended_head_retry, simple);
  assert!(suspended_head_retry.all_lte(simple));
  let suspended_head_complete = RuntimeStepControlWeight::actual_control_weight(
    simple_context,
    &step,
    simple,
    StepControlExecution {
      task_effect: TaskEffectExecution::NotInvoked,
      action_fee_collected: false,
      phase: StepControlPhase::Suspended,
      outcome: StepControlOutcome::Completed,
      placement: StepControlPlacement::None,
    },
  )
  .expect("Suspended-head completion actual evidence exists");
  assert_eq!(suspended_head_complete, simple);
  assert!(suspended_head_complete.all_lte(simple));
  let suspended_head_progress_context = StepControlWeightContext {
    opening_tail_chunks: 1,
    ..simple_context
  };
  let suspended_head_progress_maximum =
    RuntimeStepControlWeight::maximum_control_weight(suspended_head_progress_context, &step)
      .expect("Suspended-head progress maximum exists");
  let suspended_head_progress = RuntimeStepControlWeight::actual_control_weight(
    suspended_head_progress_context,
    &step,
    suspended_head_progress_maximum,
    StepControlExecution {
      task_effect: TaskEffectExecution::NotInvoked,
      action_fee_collected: false,
      phase: StepControlPhase::Suspended,
      outcome: StepControlOutcome::Continued,
      placement: StepControlPlacement::Queue,
    },
  )
  .expect("Suspended-head progress actual evidence exists");
  assert_eq!(suspended_head_progress, suspended_head_progress_maximum);
  assert!(suspended_head_progress.all_lte(suspended_head_progress_maximum));
  let two_tail_chunks = RuntimeStepControlWeight::maximum_control_weight(
    StepControlWeightContext {
      cursor: 0,
      steps_in_fragment: 1,
      opening_tail_chunks: 2,
      predicate_evaluation_units: 0,
    },
    &step,
  )
  .expect("authored Opening tail reconstruction is bounded");
  assert!(simple.all_lte(two_tail_chunks));
  let maximum_opening_tail_chunks =
    <Runtime as pallet_deos_actors::Config>::MaxContractSteps::get()
      .saturating_sub(1)
      .div_ceil(pallet_deos_actors::MAX_STEPS_PER_TAIL_CHUNK);
  let authored_step = RuntimeStep {
    precondition: all_preconditions(transfer_matrix_predicates(
      <Runtime as pallet_deos_actors::Config>::MaxPredicatesPerStep::get(),
    )),
    ..step.clone()
  };
  let authored_context = StepControlWeightContext {
    cursor: 0,
    steps_in_fragment: 1,
    opening_tail_chunks: maximum_opening_tail_chunks,
    predicate_evaluation_units: authored_step
      .precondition
      .as_ref()
      .unwrap()
      .evaluation_units(),
  };
  let authored = RuntimeStepControlWeight::maximum_control_weight(authored_context, &authored_step)
    .expect("maximum current-Step predicate geometry has a quote");
  for (outcome, placement) in [
    (StepControlOutcome::Continued, StepControlPlacement::Queue),
    (StepControlOutcome::Completed, StepControlPlacement::Queue),
    (StepControlOutcome::Failed, StepControlPlacement::Queue),
    (StepControlOutcome::Suspended, StepControlPlacement::Wakeup),
  ] {
    let actual = RuntimeStepControlWeight::actual_control_weight(
      authored_context,
      &authored_step,
      authored,
      StepControlExecution {
        task_effect: TaskEffectExecution::NotInvoked,
        action_fee_collected: false,
        phase: StepControlPhase::Opening,
        outcome,
        placement,
      },
    )
    .expect("current predicate-domain model quote exists");
    assert!(actual.all_lte(authored));
  }
  let minimal_opening_context = StepControlWeightContext {
    cursor: 0,
    steps_in_fragment: 1,
    opening_tail_chunks: maximum_opening_tail_chunks,
    predicate_evaluation_units: 0,
  };
  let minimal_opening_maximum =
    RuntimeStepControlWeight::maximum_control_weight(minimal_opening_context, &step)
      .expect("minimal Opening progress maximum exists");
  let minimal_opening_actual = RuntimeStepControlWeight::actual_control_weight(
    minimal_opening_context,
    &step,
    minimal_opening_maximum,
    StepControlExecution {
      task_effect: TaskEffectExecution::NotInvoked,
      action_fee_collected: false,
      phase: StepControlPhase::Opening,
      outcome: StepControlOutcome::Continued,
      placement: StepControlPlacement::Queue,
    },
  )
  .expect("minimal Opening progress actual evidence exists");
  assert_eq!(
    minimal_opening_actual,
    crate::weights::pallet_deos_actors::SubstrateWeight::<Runtime>::scheduler_inner_opening_progress_min(
      maximum_opening_tail_chunks,
    ).max(crate::weights::pallet_deos_actors::SubstrateWeight::<Runtime>::scheduler_inner_opening_user_progress_min(
      maximum_opening_tail_chunks,
    )),
  );
  assert!(minimal_opening_actual.all_lte(minimal_opening_maximum));
  let minimal_failed_actual = RuntimeStepControlWeight::actual_control_weight(
    minimal_opening_context,
    &step,
    minimal_opening_maximum,
    StepControlExecution {
      task_effect: TaskEffectExecution::NotInvoked,
      action_fee_collected: false,
      phase: StepControlPhase::Opening,
      outcome: StepControlOutcome::Failed,
      placement: StepControlPlacement::None,
    },
  )
  .expect("minimal Opening failure actual evidence exists");
  assert_eq!(
    minimal_failed_actual,
    crate::weights::pallet_deos_actors::SubstrateWeight::<Runtime>::scheduler_inner_opening_failed_min(
      maximum_opening_tail_chunks,
    ),
  );
  assert!(minimal_failed_actual.all_lte(minimal_opening_maximum));
  let minimal_retry_actual = RuntimeStepControlWeight::actual_control_weight(
    minimal_opening_context,
    &step,
    minimal_opening_maximum,
    StepControlExecution {
      task_effect: TaskEffectExecution::NotInvoked,
      action_fee_collected: false,
      phase: StepControlPhase::Opening,
      outcome: StepControlOutcome::Suspended,
      placement: StepControlPlacement::Wakeup,
    },
  )
  .expect("minimal Opening retry actual evidence exists");
  assert_eq!(
    minimal_retry_actual,
    crate::weights::pallet_deos_actors::SubstrateWeight::<Runtime>::scheduler_inner_opening_retry_min(
      maximum_opening_tail_chunks,
    ),
  );
  assert!(minimal_retry_actual.all_lte(minimal_opening_maximum));
  let minimal_completion_actual = RuntimeStepControlWeight::actual_control_weight(
    minimal_opening_context,
    &step,
    minimal_opening_maximum,
    StepControlExecution {
      task_effect: TaskEffectExecution::NotInvoked,
      action_fee_collected: false,
      phase: StepControlPhase::Opening,
      outcome: StepControlOutcome::Completed,
      placement: StepControlPlacement::None,
    },
  )
  .expect("minimal Opening completion actual evidence exists");
  assert_eq!(
    minimal_completion_actual,
    crate::weights::pallet_deos_actors::SubstrateWeight::<Runtime>::scheduler_inner_opening_user_complete_header_max_tail(
      maximum_opening_tail_chunks,
    ),
  );
  assert!(minimal_completion_actual.all_lte(minimal_opening_maximum));
  let zero_tail_context = StepControlWeightContext {
    opening_tail_chunks: 0,
    ..minimal_opening_context
  };
  let zero_tail_maximum =
    RuntimeStepControlWeight::maximum_control_weight(zero_tail_context, &step).unwrap();
  let zero_tail_completion = RuntimeStepControlWeight::actual_control_weight(
    zero_tail_context,
    &step,
    zero_tail_maximum,
    StepControlExecution {
      task_effect: TaskEffectExecution::NotInvoked,
      action_fee_collected: false,
      phase: StepControlPhase::Opening,
      outcome: StepControlOutcome::Completed,
      placement: StepControlPlacement::None,
    },
  )
  .unwrap();
  assert_eq!(
    zero_tail_completion,
    crate::weights::pallet_deos_actors::SubstrateWeight::<Runtime>::scheduler_inner_opening_user_complete_header_max(),
  );
  assert!(zero_tail_completion.all_lte(zero_tail_maximum));
  let (control_limit, _) = conservative_actor_resource_limits();
  assert!(
    authored.all_lte(control_limit),
    "maximum control {authored:?} exceeds conservative limit {control_limit:?}"
  );
  assert_eq!(
    RuntimeStepControlWeight::maximum_control_weight(
      StepControlWeightContext {
        cursor: 1,
        steps_in_fragment: 5,
        opening_tail_chunks: 0,
        predicate_evaluation_units: 0,
      },
      &step,
    ),
    None
  );
  let tail_context = StepControlWeightContext {
    cursor: 1,
    steps_in_fragment: 4,
    opening_tail_chunks: 0,
    predicate_evaluation_units: 0,
  };
  let tail_maximum = RuntimeStepControlWeight::maximum_control_weight(tail_context, &step)
    .expect("tail control maximum exists");
  let running_complete = RuntimeStepControlWeight::actual_control_weight(
    tail_context,
    &step,
    tail_maximum,
    StepControlExecution {
      task_effect: TaskEffectExecution::NotInvoked,
      action_fee_collected: false,
      phase: StepControlPhase::Running,
      outcome: StepControlOutcome::Completed,
      placement: StepControlPlacement::None,
    },
  )
  .expect("Running completion actual evidence exists");
  assert_eq!(
    running_complete,
    crate::weights::pallet_deos_actors::SubstrateWeight::<Runtime>::scheduler_inner_running_complete(
      4, 0,
    ),
  );
  assert!(running_complete.all_lte(tail_maximum));
  let running_progress = RuntimeStepControlWeight::actual_control_weight(
    tail_context,
    &step,
    tail_maximum,
    StepControlExecution {
      task_effect: TaskEffectExecution::NotInvoked,
      action_fee_collected: false,
      phase: StepControlPhase::Running,
      outcome: StepControlOutcome::Continued,
      placement: StepControlPlacement::Queue,
    },
  )
  .expect("Running progress actual evidence exists");
  assert_eq!(
    running_progress,
    crate::weights::pallet_deos_actors::SubstrateWeight::<Runtime>::scheduler_inner_running_progress(
      4, 0,
    ),
  );
  assert!(running_progress.all_lte(tail_maximum));
  let suspended_complete = RuntimeStepControlWeight::actual_control_weight(
    tail_context,
    &step,
    tail_maximum,
    StepControlExecution {
      task_effect: TaskEffectExecution::NotInvoked,
      action_fee_collected: false,
      phase: StepControlPhase::Suspended,
      outcome: StepControlOutcome::Completed,
      placement: StepControlPlacement::None,
    },
  )
  .expect("Suspended completion actual evidence exists");
  assert_eq!(
    suspended_complete,
    crate::weights::pallet_deos_actors::SubstrateWeight::<Runtime>::scheduler_inner_suspended_tail_complete(
      4, 0,
    ),
  );
  assert!(suspended_complete.all_lte(tail_maximum));
  let suspended_progress = RuntimeStepControlWeight::actual_control_weight(
    tail_context,
    &step,
    tail_maximum,
    StepControlExecution {
      task_effect: TaskEffectExecution::NotInvoked,
      action_fee_collected: false,
      phase: StepControlPhase::Suspended,
      outcome: StepControlOutcome::Continued,
      placement: StepControlPlacement::Queue,
    },
  )
  .expect("Suspended progress actual evidence exists");
  assert_eq!(
    suspended_progress,
    // The shared context has no Actor class axis, so both complete profiles must fit.
    crate::weights::pallet_deos_actors::SubstrateWeight::<Runtime>::scheduler_inner_suspended_tail_progress(
      4, 0,
    )
    .max(
      crate::weights::pallet_deos_actors::SubstrateWeight::<Runtime>::scheduler_inner_suspended_user_tail_progress(
        4, 0,
      ),
    ),
  );
  assert!(suspended_progress.all_lte(tail_maximum));
  let suspended = RuntimeStepControlWeight::actual_control_weight(
    tail_context,
    &step,
    tail_maximum,
    StepControlExecution {
      task_effect: TaskEffectExecution::NotInvoked,
      action_fee_collected: false,
      phase: StepControlPhase::Suspended,
      outcome: StepControlOutcome::Suspended,
      placement: StepControlPlacement::Wakeup,
    },
  )
  .expect("Suspended branch actual evidence exists");
  assert_eq!(
    suspended,
    crate::weights::pallet_deos_actors::SubstrateWeight::<Runtime>::scheduler_inner_suspended_tail_retry(
      4, 0,
    )
    .max(
      crate::weights::pallet_deos_actors::SubstrateWeight::<Runtime>::scheduler_inner_suspended_user_tail_retry(
        4, 0,
      ),
    ),
  );
  assert!(suspended.all_lte(tail_maximum));
  assert!(RuntimeAdmissionCertificateAuthority::current().is_some());
}

#[test]
fn current_predicate_weights_cover_host_models() {
  let step = make_step(Task::Transfer {
    to: BOB,
    asset: AssetKind::Native,
    amount: AmountResolution::Fixed(1),
  });
  let context = StepControlWeightContext {
    cursor: 0,
    steps_in_fragment: 1,
    opening_tail_chunks: 1,
    predicate_evaluation_units: 0,
  };
  let actual = |units, phase, cursor| {
    let step = RuntimeStep {
      precondition: all_preconditions(transfer_matrix_predicates(units)),
      ..step.clone()
    };
    let context = StepControlWeightContext {
      predicate_evaluation_units: units,
      cursor,
      opening_tail_chunks: u32::from(cursor == 0),
      ..context
    };
    let maximum = RuntimeStepControlWeight::maximum_control_weight(context, &step).unwrap();
    let actual = RuntimeStepControlWeight::actual_control_weight(
      context,
      &step,
      maximum,
      StepControlExecution {
        task_effect: TaskEffectExecution::NotInvoked,
        action_fee_collected: false,
        phase,
        outcome: StepControlOutcome::Failed,
        placement: StepControlPlacement::None,
      },
    )
    .unwrap();
    assert!(actual.all_lte(maximum));
    actual
  };
  // Generated host models: total counts 1..4; the Oracle-heavy axis counts only observations.
  let expected = [
    Weight::from_parts(68_099_666, 5_530),
    Weight::from_parts(130_697_712, 7_220),
    Weight::from_parts(190_769_296, 9_859),
    Weight::from_parts(251_559_821, 12_697),
  ];
  let limit = <Runtime as pallet_deos_actors::Config>::MaxPredicatesPerStep::get();
  assert_eq!(limit as usize, expected.len());
  for units in 0..=limit {
    let _ = actual(units, StepControlPhase::Opening, 0);
  }
  for (phase, cursor) in [
    (StepControlPhase::Running, 1),
    (StepControlPhase::Suspended, 0),
    (StepControlPhase::Suspended, 1),
  ] {
    let baseline = actual(0, phase, cursor);
    for units in 1..=limit {
      let delta = actual(units, phase, cursor)
        .checked_sub(&baseline)
        .expect("predicate delta remains non-negative");
      let host_model = expected[(units - 1) as usize];
      assert!(delta.all_lte(host_model));
    }
  }
}

fn system_transfer_steps(target_actor_id: ActorId) -> pallet_deos_actors::ContractSteps<Runtime> {
  alloc::vec![StepOf::<Runtime> {
    precondition: None,
    task: Task::Transfer {
      to: Actors::sovereign_account_id_system(target_actor_id),
      asset: AssetKind::Native,
      amount: AmountResolution::Fixed(1),
    },
    on_error: StepErrorPolicy::AbortCycle,
  }]
  .try_into()
  .expect("one System transfer step fits")
}

#[test]
fn deos_reference_actor_contract_bounds_are_structural_and_genesis_is_resource_admitted() {
  use crate::configs::actor_config::ActorMaxContractSteps;

  assert_eq!(ActorMaxContractSteps::get(), 12);
  seeded_test_ext().execute_with(|| {
    let service = Actors::guaranteed_actor_service_weight().expect("reference service exists");
    let mut system_contracts = 0u32;
    for (actor_id, state) in pallet_deos_actors::ActorSemanticStates::<Runtime>::iter() {
      let pallet_deos_actors::ActorSemanticState::Active(record) = state else {
        continue;
      };
      if record.identity.actor_class.actor_type() != ActorType::System {
        continue;
      }
      let contract = Actors::actor_contract(actor_id).expect("genesis System Contract exists");
      assert!(contract.steps.len() <= ActorMaxContractSteps::get() as usize);
      let required =
        Actors::contract_steps_admission_weight_upper(ActorType::System, &contract.steps);
      assert!(
        required.all_lte(service),
        "genesis actor_id={actor_id}, required={required:?}, service={service:?}",
      );
      system_contracts = system_contracts.saturating_add(1);
    }
    assert!(system_contracts > 0);
  });
}

#[test]
fn maximum_current_state_contract_is_selected_by_complete_contract_weight() {
  use crate::configs::actor_config::{ActorMaxContractSteps, ActorMaxPredicatesPerStep};

  let steps = ActorMaxContractSteps::get();
  let sparse: RuntimeContractSteps = (0..steps)
    .map(|_| {
      make_step(Task::Mint {
        asset: AssetKind::Native,
        amount: AmountResolution::Fixed(1),
      })
    })
    .collect::<Vec<_>>()
    .try_into()
    .expect("structural Step ceiling fits");
  let dense: RuntimeContractSteps = (0..steps)
    .map(|index| {
      let asset_a = AssetKind::Local(40_000 + index * 2);
      let asset_b = AssetKind::Local(40_001 + index * 2);
      RuntimeStep {
        precondition: all_preconditions(
          (0..ActorMaxPredicatesPerStep::get())
            .map(|predicate| pallet_deos_actors::Predicate::BalanceAbove {
              asset: if predicate % 2 == 0 { asset_a } else { asset_b },
              threshold: u128::from(predicate + 1),
            })
            .collect(),
        ),
        task: Task::AddLiquidity {
          asset_a,
          asset_b,
          amount_a: AmountResolution::Percent(Perbill::one()),
          amount_b: AmountResolution::Percent(Perbill::one()),
          min_lp_out: 1,
        },
        on_error: StepErrorPolicy::AbortCycle,
      }
    })
    .collect::<Vec<_>>()
    .try_into()
    .expect("maximum current-state Contract geometry fits");
  let service = Actors::guaranteed_actor_service_weight().expect("reference service exists");
  let sparse_required = Actors::contract_steps_admission_weight_upper(ActorType::System, &sparse);
  let dense_required = Actors::contract_steps_admission_weight_upper(ActorType::System, &dense);

  println!(
    "ACTOR_CURRENT_STATE_ADMISSION_V1 sparse={sparse_required:?} dense={dense_required:?} service={service:?}"
  );
  assert_eq!(dense.len() as u32, ActorMaxContractSteps::get());
  assert!(sparse_required.all_lte(dense_required));
  assert!(sparse_required != dense_required);
  assert!(dense_required.all_lte(service));
}

#[test]
fn host_system_activation_manifest_is_ranked_and_rejects_undeclared_cycle_edges_before_commit() {
  seeded_test_ext().execute_with(|| {
    use crate::configs::actor_config::{
      DeosSystemActorContractValidator, SystemActivationEdge, SystemActivationEffect,
    };
    use primitives::ecosystem::actor_ids;

    let topology = DeosSystemActorContractValidator::manifest().expect("DAG manifest");
    let projection = DeosSystemActorContractValidator::projection().expect("derived topology");
    assert!(
      projection
        .edges
        .iter()
        .all(|edge| topology.edges.contains(edge))
    );
    assert!(projection.nodes.iter().all(|node| {
      topology
        .nodes
        .iter()
        .any(|manifest_node| manifest_node.actor_id == node.actor_id)
    }));
    assert!(topology.edges.contains(&SystemActivationEdge {
      source: actor_ids::FEE_SINK_ACTORS_ID,
      target: actor_ids::NATIVE_STAKING_LIQUIDITY_ACTOR_ID,
      effect: SystemActivationEffect::CertifiedActorTransfer,
    }));
    let fee_sink_rank = topology
      .nodes
      .iter()
      .find(|node| node.actor_id == actor_ids::FEE_SINK_ACTORS_ID)
      .expect("Fee Sink node")
      .rank;
    let liquidity_rank = topology
      .nodes
      .iter()
      .find(|node| node.actor_id == actor_ids::NATIVE_STAKING_LIQUIDITY_ACTOR_ID)
      .expect("Native staking liquidity node")
      .rank;
    assert!(fee_sink_rank < liquidity_rank);

    System::set_block_number(1);
    let splitter_before =
      Actors::actor_contract(actor_ids::BLDR_SPLITTER_ACTORS_ID).expect("Splitter contract");
    assert_noop!(
      update_actor_contract_partial(
        RuntimeOrigin::root(),
        actor_ids::BLDR_SPLITTER_ACTORS_ID,
        (system_transfer_steps(actor_ids::BURN_ACTOR_ID), None),
      ),
      Error::<Runtime>::SystemActorTopologyInvalid
    );
    assert_eq!(
      Actors::actor_contract(actor_ids::BLDR_SPLITTER_ACTORS_ID),
      Some(splitter_before),
      "cycle rejection must precede contract mutation"
    );
  });
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn actor_produced_address_event_waits_one_additional_block() {
  seeded_test_ext().execute_with(|| {
    let first_account = Actors::sovereign_account_id(&ALICE, 0);
    let second_account = Actors::sovereign_account_id(&ALICE, 1);
    let first = create_user(
      ALICE,
      on_address_event_schedule(SourceFilter::Any, AssetFilter::Any),
      None,
      transfer_contract_steps(second_account.clone(), AssetKind::Native, 10),
    );
    let second = create_user(
      ALICE,
      on_address_event_schedule(SourceFilter::Any, AssetFilter::Any),
      None,
      transfer_contract_steps(first_account.clone(), AssetKind::Native, 10),
    );
    fund_native(first, 1_000_000_000_000);
    fund_native(second, 1_000_000_000_000);

    System::set_block_number(1);
    Actors::on_initialize(1);
    ensure_actor_prepass_context();
    assert_ok!(Actors::actor_prepass(RuntimeOrigin::none()));
    assert_ok!(TmctolAssetOps::transfer(
      &ALICE,
      &first_account,
      AssetKind::Native,
      100,
    ));
    run_current_idle(Weight::MAX);
    assert_eq!(
      Actors::active_actor_state(first)
        .expect("first Actor")
        .identity
        .cycle_nonce,
      0
    );
    assert_eq!(
      Actors::active_actor_state(second)
        .expect("second Actor")
        .identity
        .cycle_nonce,
      0
    );
    assert!(Actors::pending_signal(first));

    System::set_block_number(2);
    Actors::on_initialize(2);
    run_current_idle(Weight::MAX);
    assert_eq!(
      Actors::active_actor_state(first)
        .expect("first Actor")
        .identity
        .cycle_nonce,
      1
    );
    assert_eq!(
      Actors::active_actor_state(second)
        .expect("second Actor")
        .identity
        .cycle_nonce,
      0
    );
    assert!(Actors::pending_signal(second));

    System::set_block_number(3);
    Actors::on_initialize(3);
    run_current_idle(Weight::MAX);
    assert_eq!(
      Actors::active_actor_state(second)
        .expect("second Actor")
        .identity
        .cycle_nonce,
      1
    );
  });
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn paid_user_two_actor_cycle_is_fifo_bounded_and_cannot_recurse_in_one_block() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let first_account = Actors::sovereign_account_id(&ALICE, 0);
    let second_account = Actors::sovereign_account_id(&ALICE, 1);
    let first = create_user(
      ALICE,
      on_address_event_schedule(SourceFilter::Any, AssetFilter::Any),
      None,
      transfer_contract_steps(second_account.clone(), AssetKind::Native, 10),
    );
    let second = create_user(
      ALICE,
      on_address_event_schedule(SourceFilter::Any, AssetFilter::Any),
      None,
      transfer_contract_steps(first_account.clone(), AssetKind::Native, 10),
    );
    fund_native(first, 1_000_000_000_000);
    fund_native(second, 1_000_000_000_000);
    let fee_sink =
      Actors::sovereign_account_id_system(primitives::ecosystem::actor_ids::FEE_SINK_ACTORS_ID);
    let fees_before = Balances::free_balance(&fee_sink);

    assert_ok!(TmctolAssetOps::transfer(
      &ALICE,
      &first_account,
      AssetKind::Native,
      100,
    ));
    // A repeated detection before service retains one canonical B+1 publication.
    let first_service = Actors::service_nodes(first).expect("first Actor service residence");
    assert_eq!(first_service.eligible_from, 2);
    assert_ok!(TmctolAssetOps::transfer(
      &ALICE,
      &first_account,
      AssetKind::Native,
      100,
    ));
    assert_eq!(
      Actors::service_nodes(first).expect("first Actor service residence"),
      first_service
    );
    assert!(
      Actors::actor_hot(first)
        .expect("first Actor")
        .queue_ticket
        .is_none()
    );

    System::set_block_number(2);
    Actors::on_initialize(2);
    run_current_idle(Weight::MAX);
    assert_eq!(
      Actors::active_actor_state(first)
        .expect("first Actor")
        .identity
        .cycle_nonce,
      1
    );
    assert_eq!(
      Actors::active_actor_state(second)
        .expect("second Actor")
        .identity
        .cycle_nonce,
      0
    );
    assert!(Actors::pending_signal(second));
    assert_eq!(
      Actors::service_nodes(second)
        .expect("second Actor owns next-block service")
        .eligible_from,
      3
    );
    assert_eq!(Actors::combined_queue_occupancy(), 0);

    System::set_block_number(3);
    Actors::on_initialize(3);
    run_current_idle(Weight::MAX);
    assert_eq!(
      Actors::active_actor_state(second)
        .expect("second Actor")
        .identity
        .cycle_nonce,
      1
    );
    assert_eq!(
      Actors::active_actor_state(first)
        .expect("first Actor")
        .identity
        .cycle_nonce,
      1
    );
    assert!(Actors::pending_signal(first));
    assert_eq!(
      Actors::service_nodes(first)
        .expect("first Actor owns next-block service")
        .eligible_from,
      4
    );
    assert_eq!(Actors::combined_queue_occupancy(), 0);
    assert!(Balances::free_balance(&fee_sink) > fees_before);

    for block in 4..=9 {
      System::set_block_number(block);
      Actors::on_initialize(block);
      run_current_idle(Weight::MAX);
      assert_eq!(Actors::combined_queue_occupancy(), 0);
    }
    let first_nonce = Actors::active_actor_state(first)
      .expect("first Actor solvent")
      .identity
      .cycle_nonce;
    let second_nonce = Actors::active_actor_state(second)
      .expect("second Actor solvent")
      .identity
      .cycle_nonce;
    assert_eq!(first_nonce, 4);
    assert_eq!(second_nonce, 4);
  });
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn externally_closed_user_self_cycle_remains_paid_and_economically_apoptotic() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let account = Actors::sovereign_account_id(&ALICE, 0);
    let reserved_before =
      <Balances as ReservableCurrency<crate::AccountId>>::reserved_balance(&ALICE);
    let actor_id = create_user(
      ALICE,
      on_address_event_schedule(SourceFilter::Any, AssetFilter::Any),
      None,
      transfer_contract_steps(BOB, AssetKind::Native, 1),
    );
    let fee_sink =
      Actors::sovereign_account_id_system(primitives::ecosystem::actor_ids::FEE_SINK_ACTORS_ID);
    let fees_before = Balances::free_balance(&fee_sink);
    for block in 1..=3 {
      System::set_block_number(block);
      assert_ok!(TmctolAssetOps::transfer(
        &ALICE,
        &account,
        AssetKind::Native,
        1_000_000_000,
      ));
      run_idle(Weight::MAX);
      assert_eq!(
        Actors::active_actor_state(actor_id)
          .expect("funded Actor")
          .identity
          .cycle_nonce,
        u64::from(block),
      );
    }
    assert!(Balances::free_balance(&fee_sink) > fees_before);

    let balance = Balances::free_balance(&account);
    let protected_floor = crate::configs::actor_config::ActorMinUserBalance::get();
    deplete_user_sovereign(actor_id, balance.saturating_sub(protected_floor));
    fund_native(actor_id, address_event_trigger_fee());
    System::set_block_number(4);
    assert_ok!(Actors::notify_address_event(
      actor_id,
      AssetKind::Native,
      1,
      &ALICE,
    ));
    run_idle(Weight::MAX);
    assert!(Actors::active_actor_state(actor_id).is_none());
    assert_eq!(
      <Balances as ReservableCurrency<crate::AccountId>>::reserved_balance(&ALICE),
      reserved_before,
      "process cleanup never mutates owner reserve custody"
    );
    assert!(System::events().iter().any(|record| matches!(
      &record.event,
      RuntimeEvent::Actors(Event::ActorClosed {
        actor_id: closed,
        reason: CloseReason::CycleAdmissionInsufficient,
      }) if *closed == actor_id
    )));
  });
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn paid_user_long_cycle_preserves_fifo_under_queue_pressure_and_closes_insolvent_member() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    const ACTOR_COUNT: u8 = 8;
    let accounts = (0..ACTOR_COUNT)
      .map(|slot| Actors::sovereign_account_id(&ALICE, slot))
      .collect::<alloc::vec::Vec<_>>();
    let mut actors = alloc::vec::Vec::new();
    for slot in 0..ACTOR_COUNT {
      let next = accounts[(usize::from(slot) + 1) % usize::from(ACTOR_COUNT)].clone();
      let actor_id = create_user(
        ALICE,
        on_address_event_schedule(SourceFilter::Any, AssetFilter::Any),
        None,
        transfer_contract_steps(next, AssetKind::Native, 10),
      );
      assert_eq!(actor_account(actor_id), accounts[usize::from(slot)]);
      fund_native(actor_id, 2_000_000_000_000);
      actors.push(actor_id);
    }
    let fee_sink =
      Actors::sovereign_account_id_system(primitives::ecosystem::actor_ids::FEE_SINK_ACTORS_ID);
    let fees_before = Balances::free_balance(&fee_sink);
    for account in &accounts {
      assert_ok!(TmctolAssetOps::transfer(
        &CHARLIE,
        account,
        AssetKind::Native,
        100,
      ));
    }
    assert_eq!(Actors::combined_queue_occupancy(), 0);
    assert!(
      actors
        .iter()
        .all(|actor_id| Actors::pending_signal(*actor_id))
    );

    run_next_current_idle(Weight::MAX);
    assert_eq!(Actors::combined_queue_occupancy(), 0);
    assert_eq!(
      actors
        .iter()
        .filter(|actor_id| Actors::pending_signal(**actor_id))
        .count(),
      1
    );
    for actor_id in &actors {
      assert_eq!(
        Actors::active_actor_state(*actor_id)
          .expect("solvent ring member")
          .identity
          .cycle_nonce,
        1,
        "the initial queue-pressure cohort executes once in ticket order"
      );
    }
    for _ in 0..8 {
      run_next_current_idle(Weight::MAX);
      assert_eq!(Actors::combined_queue_occupancy(), 0);
      assert_eq!(
        actors
          .iter()
          .filter(|actor_id| Actors::pending_signal(**actor_id))
          .count(),
        1
      );
    }
    assert!(actors.iter().all(|actor_id| {
      Actors::active_actor_state(*actor_id)
        .expect("solvent ring member")
        .identity
        .cycle_nonce
        == 2
    }));
    assert!(Balances::free_balance(&fee_sink) > fees_before);

    let insolvent = actors[3];
    let balance = Balances::free_balance(actor_account(insolvent));
    let protected_floor = crate::configs::actor_config::ActorMinUserBalance::get();
    deplete_user_sovereign(insolvent, balance.saturating_sub(protected_floor));
    fund_native(insolvent, address_event_trigger_fee());
    System::set_block_number(10);
    assert_ok!(Actors::notify_address_event(
      insolvent,
      AssetKind::Native,
      1,
      &ALICE,
    ));
    for block in 10..=13 {
      System::set_block_number(block);
      run_idle(Weight::MAX);
    }
    assert!(Actors::active_actor_state(insolvent).is_none());
    assert!(System::events().iter().any(|record| matches!(
      &record.event,
      RuntimeEvent::Actors(Event::ActorClosed {
        actor_id,
        reason: CloseReason::CycleAdmissionInsufficient,
      }) if *actor_id == insolvent
    )));
    assert!(
      actors
        .iter()
        .filter(|actor_id| **actor_id != insolvent)
        .all(|actor_id| Actors::active_actor_state(*actor_id).is_some())
    );
  });
}

#[derive(Clone)]
pub(super) struct RuntimeSchedule {
  trigger: pallet_deos_actors::TriggerOf<Runtime>,
  pub(super) cooldown_blocks: u32,
}
type Schedule = RuntimeSchedule;
type RuntimeSourceFilter = SourceFilterOf<Runtime>;

#[test]
fn canonical_actors_seed_derives_documented_accounts() {
  let pallet_account: AccountId =
    crate::configs::actor_config::ActorsPalletId::get().into_account_truncating();
  assert_eq!(
    pallet_account,
    AccountId::from_ss58check("5EYCAe5fiQWMqjyVakD96Nwxv8toW2XYiWaTHmnmop8X9u5J").unwrap()
  );
  let expected = [
    "5HG3S6PLHrykv65Vw8j19zRaEx2Bmb37iywfo2qK3cHosGKX",
    "5Eiik51gjANLwbjZUXnVJv8pPpoTTVVic2x5sNwy8NaoVaJ9",
    "5EL8uyEoZA3JQkhCC3ackopXhdujtKjHHRYVSM1BVrf5x6LW",
    "5DHChJzyAY9pz54d6PXLmScG5vhdiarfNY2VjhkP4pG8vqSs",
    "5F6w8Jd8mHTPphhHgBdUJdkTaT2hQ8mKYojDhzCre5TJqGPg",
    "5CMBGiT8bLjfecCBLf7jSeWXoHKwEXtF7epoFHaLSTmxPhyp",
    "5Epu2U8sJbpBH1AQhc2KW6yuPA62Hst9r3zSdEHx4vS386JW",
    "5CvGRScqAYFFZRymun1fNJogwgUZCigd2ncmxCGvpquWy4nM",
    "5FZaRybmQEh2eHXM95zB2tyty3vxBZPyrCYTekHu5YxuCKj8",
    "5CeoQfeA6zkG7yToYZm3L8g5gjR5aMikm4b1gVLK69CgYzsC",
    "5H3KvwhcEmU5QZNcXWjwwmtduXdrKTrR5WYZqjrJm23KK14u",
    "5D7ZRz4hMphgVdq9UYBA9Gtk1q2cBjKTgoDCqpBETQi6Ziq4",
    "5EoWnoVuB925BHs9UwHUfLkcm5rSbmqzrHgFZRzY5nA4M5B6",
    "5CE6WsJ12vyyjAPMuvaqf2cdSQMVzAAxVjZDvXZK99VswFGe",
    "5CX93X5agA9cbvbv4JKpXmR8RF9ywdLbyg6WR9qY15evri5L",
  ];
  for (actor_id, expected) in expected.into_iter().enumerate() {
    assert_eq!(
      Actors::sovereign_account_id_system(actor_id as u64),
      AccountId::from_ss58check(expected).unwrap()
    );
  }
}
type RuntimeAssetFilter = AssetFilterOf<Runtime>;
type RuntimeTask = TaskOf<Runtime>;
type RuntimeStep = StepOf<Runtime>;
type RuntimeContractSteps = pallet_deos_actors::ContractSteps<Runtime>;

#[test]
fn native_flow_anchor_topology_is_unique_and_funded_with_one_ed() {
  super::common::new_test_ext().execute_with(|| {
    let anchors = TmctolGenesisSystemActors::native_flow_anchor_accounts();
    let unique = anchors.iter().collect::<alloc::collections::BTreeSet<_>>();
    assert_eq!(unique.len(), anchors.len());
    for (index, account) in anchors.into_iter().enumerate() {
      assert_eq!(
        Balances::free_balance(&account),
        crate::EXISTENTIAL_DEPOSIT,
        "native-flow anchor {index} ({account:?}) must start with one ED"
      );
    }
  });
}

#[test]
fn genesis_fee_sink_tick_bootstrap_uses_canonical_prepass_frontier() {
  super::common::new_test_ext().execute_with(|| {
    let actor_id = primitives::ecosystem::actor_ids::FEE_SINK_ACTORS_ID;
    let before = Actors::active_actor_state(actor_id).unwrap();
    assert!(
      before
        .hot
        .trigger_runtime_state
        .temporal_anchor_tick()
        .is_none()
    );
    assert_eq!(
      pallet_deos_actors::TriggerDeadlineHandles::<Runtime>::get(actor_id)
        .unwrap()
        .key,
      WakeupKey::Tick(0)
    );
    let cadence = primitives::ecosystem::params::FEE_SINK_CADENCE_TICKS;
    assert_eq!(before.contract.trigger, Trigger::cadenced(cadence));
    let custody = Balances::free_balance(&before.identity.sovereign_account);
    set_consensus_timestamp(1_000);
    assert_eq!(
      pallet_deos_actors::TriggerDeadlineHandles::<Runtime>::get(actor_id)
        .unwrap()
        .key,
      WakeupKey::Tick(0),
      "timestamp publication alone does not consume bootstrap"
    );
    ensure_actor_prepass_context();
    assert_ok!(Actors::actor_prepass(RuntimeOrigin::none()));
    let after = Actors::active_actor_state(actor_id).unwrap();
    assert_eq!(after.identity, before.identity);
    assert_eq!(after.contract, before.contract);
    assert_eq!(
      after.hot.trigger_runtime_state.temporal_anchor_tick(),
      Some(2)
    );
    assert_eq!(
      pallet_deos_actors::TriggerDeadlineHandles::<Runtime>::get(actor_id)
        .unwrap()
        .key,
      WakeupKey::Tick(2 + cadence)
    );
    assert!(!pallet_deos_actors::DeadlineHeaders::<Runtime>::contains_key(WakeupKey::Tick(0)));
    assert!(
      !pallet_deos_actors::DeadlineIndexPositions::<Runtime>::contains_key(WakeupKey::Tick(0))
    );
    assert!(!after.hot.pending_signal);
    assert!(Actors::actor_run_state(actor_id).is_none());
    assert_eq!(
      Balances::free_balance(&after.identity.sovereign_account),
      custody
    );
    #[cfg(feature = "try-runtime")]
    assert_ok!(Actors::try_state(System::block_number()));
  });
}

#[test]
fn genesis_fee_sink_namespace_terminal_uses_original_prepass_authority() {
  super::common::new_test_ext().execute_with(|| {
    let actor_id = primitives::ecosystem::actor_ids::FEE_SINK_ACTORS_ID;
    let before = Actors::active_actor_state(actor_id).unwrap();
    assert!(before.hot.trigger_runtime_state.temporal_anchor_tick().is_none());
    assert_eq!(pallet_deos_actors::TriggerDeadlineHandles::<Runtime>::get(actor_id).unwrap().key, WakeupKey::Tick(0));
    let custody = Balances::free_balance(&before.identity.sovereign_account);
    let cadence = primitives::ecosystem::params::FEE_SINK_CADENCE_TICKS;
    set_consensus_timestamp(1_000);
    let destination = WakeupKey::Tick(2 + cadence);
    let peers = (0..32).map(|_| {
      let mut schedule = manual_schedule();
      schedule.trigger = Trigger::cadenced(cadence);
      let id = Actors::next_actor_id();
      let contract = system_active_contract(schedule, None, BoundedVec::default()).unwrap();
      assert_ok!(Actors::create_system_actor(
        RuntimeOrigin::root(), ALICE, Mutability::Mutable, Some(contract),
      ));
      id
    }).collect::<Vec<_>>();
    let header = pallet_deos_actors::DeadlineHeaders::<Runtime>::get(destination).unwrap();
    assert_eq!((header.count, header.page_count, header.first_vacant_page), (32, 1, None));
    // Explicit scalar endpoint over public peers; not evidence of a u64 production lifetime.
    pallet_deos_actors::DeadlineHeaders::<Runtime>::mutate(destination, |header| header.as_mut().unwrap().next_page = u64::MAX);
    let header = pallet_deos_actors::DeadlineHeaders::<Runtime>::get(destination);
    let page = pallet_deos_actors::DeadlinePages::<Runtime>::get(destination, 0);
    let peers = peers.into_iter().map(|id| (id, Actors::active_actor_state(id).unwrap(), pallet_deos_actors::TriggerDeadlineHandles::<Runtime>::get(id))).collect::<Vec<_>>();
    ensure_actor_prepass_context();
    assert_ok!(Actors::actor_prepass(RuntimeOrigin::none()));
    assert!(Actors::active_actor_state(actor_id).is_none());
    assert!(Actors::actor_run_state(actor_id).is_none());
    assert!(!pallet_deos_actors::TriggerDeadlineHandles::<Runtime>::contains_key(actor_id));
    assert!(!pallet_deos_actors::DeadlineHeaders::<Runtime>::contains_key(WakeupKey::Tick(0)));
    assert_eq!(Balances::free_balance(&before.identity.sovereign_account), custody);
    assert_eq!(pallet_deos_actors::DeadlineHeaders::<Runtime>::get(destination), header);
    assert_eq!(pallet_deos_actors::DeadlinePages::<Runtime>::get(destination, 0), page);
    for (id, state, handle) in peers {
      assert_eq!(Actors::active_actor_state(id), Some(state));
      assert_eq!(pallet_deos_actors::TriggerDeadlineHandles::<Runtime>::get(id), handle);
    }
    assert!(System::events().iter().any(|record| matches!(record.event, RuntimeEvent::Actors(pallet_deos_actors::Event::ActorClosed { actor_id: id, reason: pallet_deos_actors::CloseReason::SchedulerIndexExhausted }) if id == actor_id)));
    #[cfg(feature = "try-runtime")]
    assert_ok!(Actors::try_state(System::block_number()));
  });
}

#[test]
fn actor_0_7_storage_schema_is_a_fresh_genesis_baseline() {
  seeded_test_ext().execute_with(|| {
    let baseline = StorageVersion::new(15);
    assert_eq!(Actors::in_code_storage_version(), baseline);
    assert_eq!(Actors::on_chain_storage_version(), baseline);
  });
}

pub(super) fn ensure_actor_prepass_context() {
  if crate::Timestamp::get() == 0 {
    set_consensus_timestamp(1);
  }
  if !polkadot_sdk::cumulus_pallet_parachain_system::ValidationData::<Runtime>::exists() {
    polkadot_sdk::cumulus_pallet_parachain_system::ValidationData::<Runtime>::put(
      polkadot_sdk::cumulus_primitives_core::PersistedValidationData::default(),
    );
  }
}

fn ensure_current_resource_state() {
  ensure_actor_prepass_context();
  let now = System::block_number();
  if Actors::block_resource_state().is_some_and(|state| state.ensure_block(now).is_err()) {
    pallet_deos_actors::CurrentBlockResourceState::<Runtime>::kill();
  }
  if Actors::block_resource_state().is_none() {
    let _ = Actors::on_initialize(now);
    assert_ok!(Actors::actor_prepass(RuntimeOrigin::none()));
  }
}

/// Prepare the Actor test context before signing.
pub(super) fn signed_extrinsic(
  signer: &sr25519::Pair,
  nonce: crate::Nonce,
  call: RuntimeCall,
) -> UncheckedExtrinsic {
  ensure_current_resource_state();
  signed_extrinsic_in_current_context(signer, nonce, call)
}

/// Sign against current state without creating or repairing consensus context.
pub(super) fn signed_extrinsic_in_current_context(
  signer: &sr25519::Pair,
  nonce: crate::Nonce,
  call: RuntimeCall,
) -> UncheckedExtrinsic {
  signed_extrinsic_with_era(signer, nonce, call, generic::Era::Immortal)
}

/// Sign the same call under an explicit era so mortality checkpoints can vary.
pub(super) fn signed_extrinsic_with_era(
  signer: &sr25519::Pair,
  nonce: crate::Nonce,
  call: RuntimeCall,
  era: generic::Era,
) -> UncheckedExtrinsic {
  let tx_ext = TxExtension::new((
    polkadot_sdk::frame_system::AuthorizeCall::<Runtime>::new(),
    polkadot_sdk::frame_system::CheckNonZeroSender::<Runtime>::new(),
    polkadot_sdk::frame_system::CheckSpecVersion::<Runtime>::new(),
    polkadot_sdk::frame_system::CheckTxVersion::<Runtime>::new(),
    polkadot_sdk::frame_system::CheckGenesis::<Runtime>::new(),
    polkadot_sdk::frame_system::CheckEra::<Runtime>::from(era),
    polkadot_sdk::frame_system::CheckNonce::<Runtime>::from(nonce),
    polkadot_sdk::frame_system::CheckWeight::<Runtime>::new(),
    (BlockResourceMeterExtension, AddressEventIngressExtension),
    polkadot_sdk::pallet_transaction_payment::ChargeTransactionPayment::<Runtime>::from(0),
    polkadot_sdk::frame_metadata_hash_extension::CheckMetadataHash::<Runtime>::new(false),
  ));
  let payload =
    generic::SignedPayload::new(call.clone(), tx_ext.clone()).expect("signed payload must encode");
  let signature = payload.using_encoded(|encoded| signer.sign(encoded));
  let account = crate::AccountId::from(signer.public());
  UncheckedExtrinsic::new_signed(
    call,
    Address::Id(account),
    Signature::Sr25519(signature),
    tx_ext,
  )
}

fn make_step(task: RuntimeTask) -> RuntimeStep {
  StepOf::<Runtime> {
    precondition: None,
    task,
    on_error: StepErrorPolicy::AbortCycle,
  }
}

fn all_preconditions(
  predicates: Vec<pallet_deos_actors::Predicate<AssetKind, u128, u32, primitives::OracleFeedId>>,
) -> Option<pallet_deos_actors::PreconditionOf<Runtime>> {
  if predicates.is_empty() {
    return None;
  }
  let clause = BoundedVec::try_from(predicates).expect("runtime predicates fit");
  Some(pallet_deos_actors::Precondition {
    clauses: BoundedVec::try_from(vec![clause]).expect("runtime clause fits"),
  })
}

#[cfg(feature = "benchmark-authority-scaffolding")]
fn any_preconditions(
  predicates: Vec<pallet_deos_actors::Predicate<AssetKind, u128, u32, primitives::OracleFeedId>>,
) -> Option<pallet_deos_actors::PreconditionOf<Runtime>> {
  let clauses = predicates
    .into_iter()
    .map(|predicate| BoundedVec::try_from(vec![predicate]).expect("runtime predicate fits"))
    .collect::<Vec<_>>();
  Some(pallet_deos_actors::Precondition {
    clauses: BoundedVec::try_from(clauses).expect("runtime clauses fit"),
  })
}

fn inert_task() -> RuntimeTask {
  Task::StopCycle
}

fn contract_geometry_false_steps(step_count: u32) -> RuntimeContractSteps {
  let step = RuntimeStep {
    precondition: all_preconditions(vec![pallet_deos_actors::Predicate::BlockNumberBelow {
      threshold: 0,
    }]),
    task: inert_task(),
    on_error: StepErrorPolicy::AbortCycle,
  };
  BoundedVec::try_from(vec![step; step_count as usize]).expect("profile Contract Steps fit")
}

pub(super) fn manual_schedule() -> RuntimeSchedule {
  RuntimeSchedule {
    trigger: Trigger::manual(),
    cooldown_blocks: 0,
  }
}

pub(super) fn cadenced_schedule(every_ticks: u64) -> RuntimeSchedule {
  RuntimeSchedule {
    trigger: Trigger::cadenced(every_ticks),
    cooldown_blocks: 0,
  }
}

pub(super) fn at_time_schedule(after_ticks: u64) -> RuntimeSchedule {
  RuntimeSchedule {
    trigger: Trigger::at_time(after_ticks),
    cooldown_blocks: 0,
  }
}

fn on_address_event_schedule(
  source_filter: RuntimeSourceFilter,
  asset_filter: RuntimeAssetFilter,
) -> RuntimeSchedule {
  RuntimeSchedule {
    trigger: Trigger::address_event(source_filter, asset_filter),
    cooldown_blocks: 0,
  }
}

pub(super) fn transfer_contract_steps(
  to: crate::AccountId,
  asset: AssetKind,
  amount: u128,
) -> RuntimeContractSteps {
  BoundedVec::try_from(vec![make_step(Task::Transfer {
    to,
    asset,
    amount: AmountResolution::Fixed(amount),
  })])
  .expect("steps fits")
}

pub(super) fn transfer_contract_steps_with_opening_predicates(
  to: crate::AccountId,
  asset: AssetKind,
  amount: u128,
  step_count: u32,
  predicates_per_step: u32,
) -> RuntimeContractSteps {
  assert!(step_count > 0, "W3 Contract must contain a Step");
  let steps = (0..step_count)
    .map(|step_index| RuntimeStep {
      precondition: all_preconditions(
        (0..predicates_per_step)
          .map(
            |predicate_index| pallet_deos_actors::Predicate::BalanceNotEquals {
              asset,
              threshold: 10_000u128
                .saturating_mul(crate::EXISTENTIAL_DEPOSIT)
                .saturating_add(u128::from(
                  step_index
                    .saturating_mul(predicates_per_step)
                    .saturating_add(predicate_index)
                    .saturating_add(1),
                )),
            },
          )
          .collect(),
      ),
      task: Task::Transfer {
        to: to.clone(),
        asset,
        amount: AmountResolution::Fixed(amount),
      },
      on_error: StepErrorPolicy::AbortCycle,
    })
    .collect::<Vec<_>>();
  BoundedVec::try_from(steps).expect("W3 Contract fits runtime Step bounds")
}

pub(super) fn one_step_fifo_attempt_maxima(steps: &RuntimeContractSteps) -> (Weight, Weight) {
  assert_eq!(steps.len(), 1, "one-Step profile has one Step");
  let step = steps.first().expect("one-Step profile has one Step");
  let effect = TmctolTaskEffectWeight::maximum_effect_weight(&step.task)
    .expect("one-Step profile Task has a production effect envelope");
  let control = Actors::contract_steps_admission_weight_upper(ActorType::System, steps)
    .checked_sub(&effect)
    .expect("canonical admission envelope contains the effect envelope");
  (control, effect)
}

fn user_active_contract(
  schedule: RuntimeSchedule,
  window: Option<ScheduleWindow<u32>>,
  steps: RuntimeContractSteps,
) -> Option<pallet_deos_actors::ActorContractOf<Runtime>> {
  Some(ActorContract {
    trigger: schedule.trigger,
    cooldown_blocks: schedule.cooldown_blocks,
    window,
    steps,
    on_unfunded: pallet_deos_actors::OnUnfunded::Close,
    close_when: None,
    parked_balance_activation: None,
    funding: pallet_deos_actors::FundingSourcePolicy::OwnerOnly,
    auto_close_at_cycle_nonce: None,
  })
}

fn system_active_contract(
  schedule: RuntimeSchedule,
  window: Option<ScheduleWindow<u32>>,
  steps: RuntimeContractSteps,
) -> Option<pallet_deos_actors::ActorContractOf<Runtime>> {
  Some(ActorContract {
    trigger: schedule.trigger,
    cooldown_blocks: schedule.cooldown_blocks,
    window,
    steps,
    on_unfunded: pallet_deos_actors::OnUnfunded::Close,
    close_when: None,
    parked_balance_activation: None,
    funding: pallet_deos_actors::FundingSourcePolicy::RuntimePolicy,
    auto_close_at_cycle_nonce: None,
  })
}

/// Positive User fixture requiring an explicitly supplied native capacity authority.
/// Ordinary-profile refusal tests call the public creation entrypoints directly.
pub(super) fn create_user(
  who: crate::AccountId,
  schedule: RuntimeSchedule,
  schedule_window: Option<ScheduleWindow<u32>>,
  steps: RuntimeContractSteps,
) -> ActorId {
  prefund_active_user_creation(&who, &steps);
  let id = Actors::next_actor_id();
  assert_ok!(Actors::create_user_actor(
    RuntimeOrigin::signed(who),
    Mutability::Mutable,
    user_active_contract(schedule, schedule_window, steps),
  ));
  age_fixture_control_clock(id);
  id
}

pub(super) fn create_system(
  owner: crate::AccountId,
  schedule: RuntimeSchedule,
  schedule_window: Option<ScheduleWindow<u32>>,
  steps: RuntimeContractSteps,
) -> ActorId {
  create_system_with_close_when(owner, schedule, schedule_window, steps, None)
}

pub(super) fn create_system_with_close_when(
  owner: crate::AccountId,
  schedule: RuntimeSchedule,
  schedule_window: Option<ScheduleWindow<u32>>,
  steps: RuntimeContractSteps,
  close_when: Option<pallet_deos_actors::CloseWhenOf<Runtime>>,
) -> ActorId {
  let id = Actors::next_actor_id();
  let mut contract = system_active_contract(schedule, schedule_window, steps)
    .expect("active System Contract exists");
  contract.close_when = close_when;
  assert_ok!(Actors::create_system_actor(
    RuntimeOrigin::root(),
    owner,
    Mutability::Mutable,
    Some(contract),
  ));
  age_fixture_control_clock(id);
  id
}

fn age_fixture_control_clock(actor_id: ActorId) {
  let now = System::block_number();
  if now == 0 {
    System::set_block_number(1);
    return;
  }
  let aged_at = now.saturating_sub(1);
  pallet_deos_actors::ActorSemanticStates::<Runtime>::mutate(actor_id, |maybe| {
    let Some(pallet_deos_actors::ActorSemanticState::Active(record)) = maybe else {
      panic!("fixture active Actor semantic state exists");
    };
    record.identity.last_control_mutation_block = aged_at;
  });
  Actors::active_actor_state(actor_id)
    .expect("fixture control-clock aging preserves semantic/physical identity equality");
}

fn actor_account(actor_id: ActorId) -> crate::AccountId {
  Actors::active_actor_state(actor_id)
    .map(|state| state.identity.sovereign_account)
    .expect("Actors must exist")
}

pub(super) fn fund_native(actor_id: ActorId, amount: u128) {
  let actor_acc = actor_account(actor_id);
  let _ = <Balances as Currency<crate::AccountId>>::deposit_creating(&actor_acc, amount);
}

#[cfg(feature = "benchmark-authority-scaffolding")]
fn address_event_trigger_fee() -> Balance {
  let weight =
    <<Runtime as pallet_deos_actors::Config>::WeightInfo as WeightInfo>::address_event_trigger_occurrence();
  <Runtime as pallet_deos_actors::Config>::WeightToFee::weight_to_fee(&weight)
}

/// User Active prefunding requirement: floor plus the maximum opening-Step fee.
fn user_prefunding_requirement(plan: &RuntimeContractSteps) -> u128 {
  Actors::user_pipeline_machine_capacity_requirement(plan)
    .expect("fixture plan has a checked opening-Step fee")
}

/// Lowest free owner slot for the deterministic prospective User sovereign; mirrors the
/// pallet's `available_owner_slot(None)` lowest-free-slot scan over the public bitmap.
fn lowest_free_owner_slot(owner: &crate::AccountId) -> u8 {
  let bitmap = pallet_deos_actors::OwnerSlotBitmaps::<Runtime>::get(owner);
  let max_slots = <Runtime as pallet_deos_actors::Config>::MaxOwnerSlots::get();
  for (byte_index, byte) in bitmap.iter().enumerate() {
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
    let free_bits = !*byte & valid_bits;
    if free_bits != 0 {
      return (first_slot + free_bits.trailing_zeros() as usize) as u8;
    }
  }
  panic!("fixture owner has no free User owner slot");
}

/// Pre-funds the deterministic User sovereign so Active creation/activation admits
/// without mutating any pallet state.
fn prefund_user_sovereign(owner: &crate::AccountId, slot: u8, plan: &RuntimeContractSteps) {
  let sovereign = Actors::sovereign_account_id(owner, slot);
  let _ = <Balances as Currency<crate::AccountId>>::deposit_creating(
    &sovereign,
    user_prefunding_requirement(plan),
  );
}

/// Pre-funds the next automatically allocated User slot for a direct Active creation fixture.
pub(super) fn prefund_active_user_creation(owner: &crate::AccountId, plan: &RuntimeContractSteps) {
  let slot = lowest_free_owner_slot(owner);
  prefund_user_sovereign(owner, slot, plan);
}

/// Depletes the sovereign fee-native balance after creation, restoring the historical
/// unfunded post-creation fixture state while keeping creation itself admitted.
#[cfg(feature = "benchmark-authority-scaffolding")]
fn deplete_user_sovereign(actor_id: ActorId, amount: u128) {
  let acc = actor_account(actor_id);
  let (_, remainder) = <Balances as Currency<crate::AccountId>>::slash(&acc, amount);
  assert_eq!(
    remainder, 0,
    "fixture depletion must not overdraw the sovereign"
  );
}

#[test]
fn zero_step_pipeline_quote_excludes_creation_backed_cleanup_without_reducing_admission() {
  seeded_test_ext().execute_with(|| {
    type ActorWeights = crate::weights::pallet_deos_actors::SubstrateWeight<Runtime>;
    let steps = RuntimeContractSteps::default();
    let service = ActorWeights::service_round_begin_populated()
      .checked_add(&ActorWeights::service_round_probe_eligible())
      .and_then(|weight| weight.checked_add(&ActorWeights::scheduler_actor_state_probe()))
      .and_then(|weight| {
        weight.checked_add(
          &ActorWeights::service_round_admit_eligible()
            .max(ActorWeights::service_member_retire_interior())
            .max(ActorWeights::service_member_retire_pair_cursor())
            .max(ActorWeights::service_member_retire_singleton()),
        )
      })
      .unwrap();
    let machine = <Runtime as pallet_deos_actors::Config>::WeightToFee::weight_to_fee(
      &ActorWeights::scheduler_inner_zero_step_complete()
        .checked_add(&service)
        .unwrap(),
    );
    let expected =
      <Runtime as pallet_deos_actors::Config>::MinUserBalance::get().saturating_add(machine);
    assert_eq!(
      Actors::user_pipeline_machine_capacity_requirement(&steps)
        .expect("zero-Step Pipeline quote fits"),
      expected
    );
    assert!(machine > 0);
    assert_eq!(
      Actors::close_cleanup_weight_upper(),
      ActorWeights::close_actor()
    );
    assert_eq!(
      Actors::contract_steps_admission_weight_upper(ActorType::User, &steps),
      Actors::scheduler_admission_overhead()
        .saturating_add(ActorWeights::scheduler_inner_zero_step_complete())
        .saturating_add(ActorWeights::close_actor())
        .max(Actors::scheduler_complete_outer_weight_upper())
    );
  });
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn pipeline_stop_cycle_quote_preserves_full_geometry_and_excludes_unreachable_visits() {
  seeded_test_ext().execute_with(|| {
    type ActorWeights = crate::weights::pallet_deos_actors::SubstrateWeight<Runtime>;
    System::set_block_number(1);
    let mut stop = make_step(Task::StopCycle);
    stop.on_error = StepErrorPolicy::RetryLater { max_attempts: 3 };
    let mut tail = make_step(Task::Transfer {
      to: BOB,
      asset: AssetKind::Native,
      amount: AmountResolution::Fixed(1),
    });
    tail.on_error = StepErrorPolicy::RetryLater { max_attempts: 3 };
    let steps = RuntimeContractSteps::try_from(vec![stop, tail]).unwrap();
    let actor_id = create_user(ALICE, manual_schedule(), None, steps.clone());
    let head = pallet_deos_actors::ActorContractHeads::<Runtime>::get(actor_id).unwrap();
    assert_eq!(head.header.step_count, 2);
    assert!(pallet_deos_actors::ActorContractTailChunks::<Runtime>::contains_key(actor_id, 0));
    let first = head.first_step_resources.unwrap();
    assert_eq!(
      first.control,
      RuntimeStepControlWeight::maximum_control_weight(
        StepControlWeightContext {
          cursor: 0,
          steps_in_fragment: 1,
          opening_tail_chunks: 1,
          predicate_evaluation_units: 0,
        },
        &steps[0],
      )
      .unwrap(),
      "Opening retains the complete authored body's loading geometry"
    );
    let service = ActorWeights::service_round_begin_populated()
      .checked_add(&ActorWeights::service_round_probe_eligible())
      .and_then(|weight| weight.checked_add(&ActorWeights::scheduler_actor_state_probe()))
      .and_then(|weight| {
        weight.checked_add(
          &ActorWeights::service_round_admit_eligible()
            .max(ActorWeights::service_member_retire_interior())
            .max(ActorWeights::service_member_retire_pair_cursor())
            .max(ActorWeights::service_member_retire_singleton()),
        )
      })
      .unwrap();
    let expected = <Runtime as pallet_deos_actors::Config>::WeightToFee::weight_to_fee(
      &first
        .control
        .checked_add(&first.effect)
        .unwrap()
        .checked_add(&service)
        .unwrap(),
    );
    assert_eq!(
      head
        .header
        .pipeline_machine_envelope
        .pipeline_machine_fee_upper,
      expected
    );
    assert_eq!(
      Actors::user_pipeline_machine_capacity_requirement(&steps).unwrap(),
      <Runtime as pallet_deos_actors::Config>::MinUserBalance::get() + expected
    );
    let quote = Actors::actor_cost_quote(actor_id).unwrap();
    assert_eq!(quote.prospective_pipeline_fee.unwrap().total_fee, expected);
    assert_eq!(quote.maximum_next_action_fee.maximum_effect_fee, 0);
    assert_eq!(
      Actors::active_actor_state(actor_id).unwrap().contract.steps,
      steps
    );
  });
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn deos_runtime_executes_unconditional_and_dnf_with_fixed_successors() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let transfer = |amount| Task::Transfer {
      to: BOB,
      asset: AssetKind::Native,
      amount: AmountResolution::Fixed(amount),
    };
    let plan = BoundedVec::try_from(vec![
      pallet_deos_actors::Step {
        precondition: None,
        task: transfer(7),
        on_error: StepErrorPolicy::AbortCycle,
      },
      pallet_deos_actors::Step {
        precondition: all_preconditions(vec![pallet_deos_actors::Predicate::BlockNumberAbove {
          threshold: 0,
        }]),
        task: transfer(11),
        on_error: StepErrorPolicy::AbortCycle,
      },
      pallet_deos_actors::Step {
        precondition: any_preconditions(vec![pallet_deos_actors::Predicate::BlockNumberAbove {
          threshold: 0,
        }]),
        task: transfer(13),
        on_error: StepErrorPolicy::AbortCycle,
      },
    ])
    .expect("three-step User plan fits");
    let actor_id = create_user(ALICE, manual_schedule(), None, plan);
    fund_native(actor_id, 10_000_000_000_000);
    let bob_before = Balances::free_balance(BOB);
    assert_ok!(Actors::manual_trigger(
      RuntimeOrigin::signed(ALICE),
      actor_id
    ));
    run_idle(Weight::MAX);
    assert_eq!(Balances::free_balance(BOB), bob_before.saturating_add(31));
    assert_eq!(
      Actors::active_actor_state(actor_id)
        .expect("actor remains active")
        .identity
        .cycle_nonce,
      1
    );
  });
}

#[test]
fn user_creation_control_runtime_uses_privileged_calls_and_preserves_freeze() {
  for frozen in [false, true] {
    seeded_test_ext().execute_with(|| {
      System::set_block_number(1);
      assert_ok!(Actors::set_user_creation_enabled(
        RuntimeOrigin::root(),
        false
      ));
      assert!(!Actors::user_creation_enabled());
      assert_noop!(
        Actors::create_user_actor(RuntimeOrigin::signed(ALICE), Mutability::Mutable, None),
        Error::<Runtime>::UserCreationDisabled
      );
      let actor_id = Actors::next_actor_id();
      assert_ok!(Actors::set_global_circuit_breaker(
        RuntimeOrigin::root(),
        frozen
      ));
      let root = polkadot_sdk::sp_io::storage::root(crate::VERSION.state_version());
      assert_noop!(
        Actors::set_user_creation_enabled(RuntimeOrigin::signed(ALICE), true),
        polkadot_sdk::sp_runtime::DispatchError::BadOrigin
      );
      assert_eq!(
        polkadot_sdk::sp_io::storage::root(crate::VERSION.state_version()),
        root
      );
      assert_ok!(Actors::set_user_creation_enabled(
        RuntimeOrigin::root(),
        true
      ));
      System::assert_last_event(RuntimeEvent::Actors(
        pallet_deos_actors::Event::UserCreationEnabledSet { enabled: true },
      ));
      assert!(Actors::user_creation_enabled());
      assert_eq!(Actors::global_circuit_breaker(), frozen);
      assert_eq!(Actors::next_actor_id(), actor_id);
      if frozen {
        assert_noop!(
          Actors::create_user_actor(RuntimeOrigin::signed(ALICE), Mutability::Mutable, None),
          Error::<Runtime>::GlobalCircuitBreakerActive
        );
        assert_ok!(Actors::set_global_circuit_breaker(
          RuntimeOrigin::root(),
          false
        ));
      }
      type Authority = <Runtime as pallet_deos_actors::Config>::AdmissionCertificateAuthority;
      let qualified = Authority::current().and_then(Authority::user_identity_capacity);
      if qualified.is_none() {
        for contract in [
          None,
          user_active_contract(manual_schedule(), None, RuntimeContractSteps::default()),
        ] {
          assert_noop!(
            Actors::create_user_actor(
              RuntimeOrigin::signed(ALICE),
              Mutability::Mutable,
              contract.clone()
            ),
            Error::<Runtime>::UserAdmissionUnavailable
          );
          assert_noop!(
            Actors::create_user_actor_at_slot(
              RuntimeOrigin::signed(ALICE),
              0,
              Mutability::Mutable,
              contract
            ),
            Error::<Runtime>::UserAdmissionUnavailable
          );
        }
        assert_eq!(Actors::next_actor_id(), actor_id);
        return;
      }
      assert_ok!(Actors::create_user_actor(
        RuntimeOrigin::signed(ALICE),
        Mutability::Mutable,
        None
      ));
      let identity =
        Actors::actor_identity(actor_id).expect("qualified fixture enablement admits identity");
      let hold = Actors::actor_state_hold(actor_id);
      let custody_account = identity.sovereign_account.clone();
      let custody = native_balance(&custody_account);
      assert_ok!(Actors::set_user_creation_enabled(
        RuntimeOrigin::root(),
        false
      ));
      assert_eq!(Actors::actor_identity(actor_id), Some(identity));
      assert_eq!(Actors::actor_state_hold(actor_id), hold);
      assert_eq!(native_balance(&custody_account), custody);
      assert_noop!(
        Actors::create_user_actor(RuntimeOrigin::signed(ALICE), Mutability::Mutable, None),
        Error::<Runtime>::UserCreationDisabled
      );
    });
  }
}

#[test]
fn frozen_creation_runtime_refuses_before_geometry_locator_and_actor_payment() {
  for mutability in [Mutability::Mutable, Mutability::Immutable] {
    for active in [false, true] {
      seeded_test_ext().execute_with(|| {
        System::set_block_number(1);
        let contract = active.then(|| {
          user_active_contract(
            cadenced_schedule(0),
            None,
            transfer_contract_steps(BOB, AssetKind::Native, 0),
          )
          .expect("malformed but encodable Active Contract")
        });
        let sink = <Runtime as pallet_deos_actors::Config>::FeeSink::get();
        assert_ok!(Actors::set_global_circuit_breaker(
          RuntimeOrigin::root(),
          true
        ));
        let owner_balance = native_balance(&ALICE);
        let owner_hold = actors_owner_hold(&ALICE);
        let sink_balance = native_balance(&sink);
        let next_id = Actors::next_actor_id();
        let slots = Actors::owner_slot_bitmap(ALICE);
        let before = polkadot_sdk::sp_io::storage::root(crate::VERSION.state_version());
        assert_noop!(
          Actors::create_user_actor(RuntimeOrigin::signed(ALICE), mutability, contract.clone()),
          Error::<Runtime>::GlobalCircuitBreakerActive
        );
        for slot in [0, u8::MAX] {
          assert_noop!(
            Actors::create_user_actor_at_slot(
              RuntimeOrigin::signed(ALICE),
              slot,
              mutability,
              contract.clone()
            ),
            Error::<Runtime>::GlobalCircuitBreakerActive
          );
        }
        assert_noop!(
          Actors::create_system_actor(RuntimeOrigin::root(), ALICE, mutability, contract.clone()),
          Error::<Runtime>::GlobalCircuitBreakerActive
        );
        for locator in [primitives::ecosystem::actor_ids::BURN_ACTOR_ID, u64::MAX] {
          assert_noop!(
            Actors::create_system_actor_at_sovereign_id(
              RuntimeOrigin::root(),
              locator,
              ALICE,
              mutability,
              contract.clone()
            ),
            Error::<Runtime>::GlobalCircuitBreakerActive
          );
        }
        assert_noop!(
          Actors::create_user_actor(RuntimeOrigin::root(), mutability, contract.clone()),
          DispatchError::BadOrigin
        );
        assert_noop!(
          Actors::create_user_actor_at_slot(RuntimeOrigin::none(), 0, mutability, contract.clone()),
          DispatchError::BadOrigin
        );
        assert_noop!(
          Actors::create_system_actor(
            RuntimeOrigin::signed(ALICE),
            ALICE,
            mutability,
            contract.clone()
          ),
          DispatchError::BadOrigin
        );
        assert_noop!(
          Actors::create_system_actor_at_sovereign_id(
            RuntimeOrigin::signed(ALICE),
            u64::MAX,
            ALICE,
            mutability,
            contract
          ),
          DispatchError::BadOrigin
        );
        assert_eq!(native_balance(&ALICE), owner_balance);
        assert_eq!(actors_owner_hold(&ALICE), owner_hold);
        assert_eq!(native_balance(&sink), sink_balance);
        assert_eq!(Actors::next_actor_id(), next_id);
        assert_eq!(Actors::owner_slot_bitmap(ALICE), slots);
        assert_eq!(
          polkadot_sdk::sp_io::storage::root(crate::VERSION.state_version()),
          before
        );
      });
    }
  }
}

#[test]
fn frozen_creation_runtime_preserves_funded_vacant_custody_and_hold_until_thaw() {
  for system in [false, true] {
    seeded_test_ext().execute_with(|| {
      System::set_block_number(1);
      let actor_id = Actors::next_actor_id();
      type Authority = <Runtime as pallet_deos_actors::Config>::AdmissionCertificateAuthority;
      if !system
        && Authority::current()
          .and_then(Authority::user_identity_capacity)
          .is_none()
      {
        // Ordinary capacity cannot install a new User identity. Its vacant custody remains
        // usable and intact; admitted-User hold/recreation below uses explicit scaffolding.
        let custody = Actors::sovereign_account_id(&ALICE, 0);
        let _ = Balances::deposit_creating(&custody, 10 * crate::EXISTENTIAL_DEPOSIT);
        let custody_balance = native_balance(&custody);
        let owner_balance = native_balance(&ALICE);
        let owner_hold = actors_owner_hold(&ALICE);
        let sink = <Runtime as pallet_deos_actors::Config>::FeeSink::get();
        let sink_balance = native_balance(&sink);
        for frozen in [false, true, false] {
          assert_ok!(Actors::set_global_circuit_breaker(
            RuntimeOrigin::root(),
            frozen
          ));
          assert_noop!(
            Actors::create_user_actor_at_slot(
              RuntimeOrigin::signed(ALICE),
              0,
              Mutability::Mutable,
              None
            ),
            if frozen {
              Error::<Runtime>::GlobalCircuitBreakerActive
            } else {
              Error::<Runtime>::UserAdmissionUnavailable
            }
          );
          assert_eq!(native_balance(&custody), custody_balance);
          assert_eq!(native_balance(&ALICE), owner_balance);
          assert_eq!(actors_owner_hold(&ALICE), owner_hold);
          assert_eq!(native_balance(&sink), sink_balance);
          assert_eq!(Actors::next_actor_id(), actor_id);
          assert_eq!(Actors::actor_state_hold(actor_id), None);
        }
        return;
      }
      if system {
        assert_ok!(Actors::create_system_actor(
          RuntimeOrigin::root(),
          ALICE,
          Mutability::Mutable,
          None
        ));
      } else {
        assert_ok!(Actors::create_user_actor_at_slot(
          RuntimeOrigin::signed(ALICE),
          0,
          Mutability::Mutable,
          None
        ));
      }
      let identity = Actors::actor_identity(actor_id).expect("Dormant identity");
      let custody = identity.sovereign_account;
      let _ = Balances::deposit_creating(&custody, 10 * crate::EXISTENTIAL_DEPOSIT);
      assert_eq!(Actors::actor_state_hold(actor_id).is_some(), !system);
      System::set_block_number(2);
      assert_ok!(Actors::close_actor(
        if system {
          RuntimeOrigin::root()
        } else {
          RuntimeOrigin::signed(ALICE)
        },
        actor_id
      ));
      assert_eq!(Actors::actor_state_hold(actor_id), None);
      let next_id = Actors::next_actor_id();
      let custody_balance = native_balance(&custody);
      let owner_hold = actors_owner_hold(&ALICE);
      let owner_balance = native_balance(&ALICE);
      let sink = <Runtime as pallet_deos_actors::Config>::FeeSink::get();
      let sink_balance = native_balance(&sink);
      let recreate = || {
        if system {
          Actors::create_system_actor_at_sovereign_id(
            RuntimeOrigin::root(),
            actor_id,
            ALICE,
            Mutability::Mutable,
            None,
          )
        } else {
          Actors::create_user_actor_at_slot(
            RuntimeOrigin::signed(ALICE),
            0,
            Mutability::Mutable,
            None,
          )
        }
      };
      assert_ok!(Actors::set_global_circuit_breaker(
        RuntimeOrigin::root(),
        true
      ));
      let before = polkadot_sdk::sp_io::storage::root(crate::VERSION.state_version());
      assert_noop!(recreate(), Error::<Runtime>::GlobalCircuitBreakerActive);
      assert_eq!(native_balance(&custody), custody_balance);
      assert_eq!(native_balance(&ALICE), owner_balance);
      assert_eq!(actors_owner_hold(&ALICE), owner_hold);
      assert_eq!(native_balance(&sink), sink_balance);
      assert_eq!(Actors::next_actor_id(), next_id);
      assert_eq!(Actors::actor_state_hold(next_id), None);
      assert_eq!(
        polkadot_sdk::sp_io::storage::root(crate::VERSION.state_version()),
        before
      );
      assert_ok!(Actors::set_global_circuit_breaker(
        RuntimeOrigin::root(),
        false
      ));
      assert_ok!(recreate());
      let fresh = Actors::actor_identity(next_id).expect("fresh identity after thaw");
      assert_ne!(actor_id, next_id);
      assert_eq!(fresh.sovereign_account, custody);
      assert_eq!(fresh.actor_class, identity.actor_class);
      assert_eq!(fresh.cycle_nonce, 0);
      assert_eq!(native_balance(&fresh.sovereign_account), custody_balance);
      assert_eq!(Actors::actor_run_state(next_id), None);
      assert_eq!(Actors::actor_state_hold(next_id).is_some(), !system);
      if system {
        assert_eq!(actors_owner_hold(&ALICE), owner_hold);
        assert_eq!(native_balance(&ALICE), owner_balance);
        assert_eq!(native_balance(&sink), sink_balance);
      } else {
        let fee = <Runtime as pallet_deos_actors::Config>::ActorCreationFee::get();
        let new_hold = actors_owner_hold(&ALICE);
        assert!(new_hold > owner_hold);
        assert_eq!(
          native_balance(&ALICE),
          owner_balance - fee - (new_hold - owner_hold)
        );
        assert_eq!(native_balance(&sink), sink_balance + fee);
      }
    });
  }
}

#[test]
fn system_only_pause_resume_preserves_runtime_authority_and_committed_prefix() {
  for governance in [false, true] {
    seeded_test_ext().execute_with(|| {
      System::set_block_number(1);
      let amount = crate::EXISTENTIAL_DEPOSIT;
      let step = make_step(Task::Transfer {
        to: BOB,
        asset: AssetKind::Native,
        amount: AmountResolution::Fixed(amount),
      });
      let actor_id = create_system(
        ALICE,
        manual_schedule(),
        None,
        BoundedVec::try_from(vec![step.clone(), step]).expect("two-Step System Contract"),
      );
      fund_native(actor_id, 10 * amount);
      let sovereign = actor_account(actor_id);
      let bob_before = native_balance(&BOB);
      assert_ok!(Actors::manual_trigger(
        RuntimeOrigin::signed(ALICE),
        actor_id
      ));
      run_next_current_idle(Weight::MAX);
      let run = Actors::actor_run_state(actor_id).expect("committed first Step");
      assert_eq!(run.cursor, 1);
      assert_eq!(
        Actors::actor_hot(actor_id).unwrap().cycle_state,
        pallet_deos_actors::CycleState::Running
      );
      assert_eq!(native_balance(&BOB), bob_before + amount);
      let custody = native_balance(&sovereign);
      assert_noop!(
        Actors::pause_actor(RuntimeOrigin::signed(BOB), actor_id),
        Error::<Runtime>::NotOwner
      );
      assert_noop!(
        Actors::resume_actor(RuntimeOrigin::signed(BOB), actor_id),
        Error::<Runtime>::NotOwner
      );
      let origin = if governance {
        RuntimeOrigin::root()
      } else {
        RuntimeOrigin::signed(ALICE)
      };
      assert_ok!(Actors::pause_actor(origin.clone(), actor_id));
      assert!(Actors::actor_hot(actor_id).unwrap().lifecycle.is_paused());
      assert_eq!(Actors::actor_run_state(actor_id), Some(run.clone()));
      run_next_current_idle(Weight::MAX);
      assert_eq!(Actors::actor_run_state(actor_id), Some(run.clone()));
      assert_eq!(native_balance(&sovereign), custody);
      assert_eq!(native_balance(&BOB), bob_before + amount);
      assert_ok!(Actors::resume_actor(origin, actor_id));
      assert_eq!(Actors::actor_run_state(actor_id), Some(run));
      assert!(!Actors::actor_hot(actor_id).unwrap().lifecycle.is_paused());
      run_next_current_idle(Weight::MAX);
      assert!(Actors::actor_run_state(actor_id).is_none());
      assert_eq!(Actors::actor_identity(actor_id).unwrap().cycle_nonce, 1);
      assert_eq!(native_balance(&BOB), bob_before + 2 * amount);
      assert!(Actors::actor_state_hold(actor_id).is_none());
    });
  }
}

#[test]
fn system_only_pause_resume_rejects_active_immutable_runtime_systems() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let actor_id = Actors::next_actor_id();
    assert_ok!(Actors::create_system_actor(
      RuntimeOrigin::root(),
      ALICE,
      Mutability::Immutable,
      system_active_contract(
        cadenced_schedule(1_000),
        None,
        transfer_contract_steps(BOB, AssetKind::Native, crate::EXISTENTIAL_DEPOSIT)
      )
    ));
    let before = polkadot_sdk::sp_io::storage::root(crate::VERSION.state_version());
    for origin in [RuntimeOrigin::root(), RuntimeOrigin::signed(ALICE)] {
      assert_noop!(
        Actors::pause_actor(origin.clone(), actor_id),
        Error::<Runtime>::ImmutableActor
      );
      assert_noop!(
        Actors::resume_actor(origin, actor_id),
        Error::<Runtime>::ImmutableActor
      );
    }
    assert_eq!(
      polkadot_sdk::sp_io::storage::root(crate::VERSION.state_version()),
      before
    );
  });
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn system_only_pause_resume_rejects_runtime_users_before_noop_and_expiry() {
  for mutability in [Mutability::Mutable, Mutability::Immutable] {
    for expired in [false, true] {
      seeded_test_ext().execute_with(|| {
        System::set_block_number(1);
        let steps = transfer_contract_steps(BOB, AssetKind::Native, crate::EXISTENTIAL_DEPOSIT);
        prefund_active_user_creation(&ALICE, &steps);
        let actor_id = Actors::next_actor_id();
        assert_ok!(Actors::create_user_actor(
          RuntimeOrigin::signed(ALICE),
          mutability,
          user_active_contract(
            manual_schedule(),
            Some(ScheduleWindow { start: 1, end: 101 }),
            steps
          )
        ));
        System::set_block_number(if expired { 102 } else { 2 });
        let actor = Actors::active_actor_state(actor_id).expect("canonical User");
        let hold = Actors::actor_state_hold(actor_id).expect("User hold");
        let owner_hold = actors_owner_hold(&ALICE);
        let custody = native_balance(&actor_account(actor_id));
        if expired {
          let pallet_deos_actors::ActorEligibility::Active(activation) =
            Actors::actor_eligibility(actor_id).expect("User eligibility computes")
          else {
            panic!("Active User eligibility");
          };
          assert_eq!(
            activation.eligibility.terminal_reason,
            Some(CloseReason::WindowExpired)
          );
        }
        let before = polkadot_sdk::sp_io::storage::root(crate::VERSION.state_version());
        assert_noop!(
          Actors::pause_actor(RuntimeOrigin::signed(ALICE), actor_id),
          DispatchError::BadOrigin
        );
        assert_noop!(
          Actors::resume_actor(RuntimeOrigin::signed(ALICE), actor_id),
          DispatchError::BadOrigin
        );
        assert_noop!(
          Actors::pause_actor(RuntimeOrigin::root(), actor_id),
          Error::<Runtime>::NotGovernance
        );
        assert_noop!(
          Actors::resume_actor(RuntimeOrigin::root(), actor_id),
          Error::<Runtime>::NotGovernance
        );
        assert_eq!(Actors::active_actor_state(actor_id), Some(actor));
        assert_eq!(Actors::actor_state_hold(actor_id), Some(hold));
        assert_eq!(actors_owner_hold(&ALICE), owner_hold);
        assert_eq!(native_balance(&actor_account(actor_id)), custody);
        assert_eq!(
          polkadot_sdk::sp_io::storage::root(crate::VERSION.state_version()),
          before
        );
      });
    }
  }
}

#[test]
fn genesis_anchors_are_sealed_immutable_system_actors() {
  seeded_test_ext().execute_with(|| {
    for actor_id in [
      primitives::ecosystem::actor_ids::TOL_BUCKET_A_ACTORS_ID,
      primitives::ecosystem::actor_ids::BLDR_ANCHOR_ACTORS_ID,
    ] {
      let sovereign = Actors::sovereign_account_id_system(actor_id);
      let identity = Actors::actor_identity(actor_id).expect("Anchor identity must exist");
      assert_eq!(identity.actor_class.actor_type(), ActorType::System);
      assert_eq!(identity.mutability, Mutability::Immutable);
      assert!(Actors::active_actor_state(actor_id).is_none());
      assert_eq!(Actors::sovereign_index(sovereign), Some(actor_id));

      let plan = transfer_contract_steps(BOB, AssetKind::Native, 1);
      let contract = ActorContract {
        trigger: Trigger::address_event(SourceFilter::Any, AssetFilter::Any),
        cooldown_blocks: 0,
        window: None,
        steps: plan.clone(),
        funding: FundingSourcePolicy::RuntimePolicy,
        on_unfunded: pallet_deos_actors::OnUnfunded::Close,
        close_when: None,
        parked_balance_activation: None,
        auto_close_at_cycle_nonce: None,
      };
      assert_noop!(
        Actors::activate_actor(RuntimeOrigin::root(), actor_id, contract),
        Error::<Runtime>::ImmutableActor
      );
      assert_noop!(
        update_actor_contract_partial!(RuntimeOrigin::root(), actor_id, (plan, None,)),
        Error::<Runtime>::ActorNotFound
      );
      assert_noop!(
        Actors::pause_actor(RuntimeOrigin::root(), actor_id),
        Error::<Runtime>::ActorNotFound
      );
      assert_noop!(
        Actors::deactivate_actor(RuntimeOrigin::root(), actor_id),
        Error::<Runtime>::ActorDormant
      );
      assert_noop!(
        Actors::manual_trigger(RuntimeOrigin::root(), actor_id),
        Error::<Runtime>::ActorNotFound
      );
      assert_noop!(
        Actors::close_actor(RuntimeOrigin::root(), actor_id),
        Error::<Runtime>::ImmutableActor
      );
    }
  });
}

#[test]
fn immutable_anchor_lp_freezer_blocks_every_debit_and_asset_destruction() {
  seeded_test_ext().execute_with(|| {
    let lp_asset = primitives::assets::TYPE_LP | 777;
    assert_ok!(create_test_asset(lp_asset, &ALICE));
    assert_ok!(mint_tokens(lp_asset, &ALICE, &ALICE, 2_000));

    for actor_id in [
      primitives::ecosystem::actor_ids::TOL_BUCKET_A_ACTORS_ID,
      primitives::ecosystem::actor_ids::BLDR_ANCHOR_ACTORS_ID,
    ] {
      let anchor = Actors::sovereign_account_id_system(actor_id);
      assert_ok!(Assets::transfer(
        RuntimeOrigin::signed(ALICE),
        lp_asset,
        anchor.clone().into(),
        1_000,
      ));
      let before = Assets::balance(lp_asset, &anchor);
      assert_eq!(before, 1_000);

      assert_noop!(
        Assets::transfer(
          RuntimeOrigin::signed(anchor.clone()),
          lp_asset,
          BOB.into(),
          1,
        ),
        polkadot_sdk::pallet_assets::Error::<Runtime>::BalanceLow
      );
      assert_noop!(
        Assets::force_transfer(
          RuntimeOrigin::signed(ALICE),
          lp_asset,
          anchor.clone().into(),
          BOB.into(),
          1,
        ),
        polkadot_sdk::pallet_assets::Error::<Runtime>::BalanceLow
      );
      assert!(
        <Assets as FungiblesMutate<AccountId>>::transfer(
          lp_asset,
          &anchor,
          &BOB,
          1,
          Preservation::Expendable,
        )
        .is_err(),
        "runtime-internal transfer must observe the Anchor LP freeze",
      );
      assert!(
        <Assets as FungiblesMutate<AccountId>>::burn_from(
          lp_asset,
          &anchor,
          1,
          Preservation::Expendable,
          Precision::Exact,
          Fortitude::Force,
        )
        .is_err(),
        "runtime-internal forced burn must observe the Anchor LP freeze",
      );
      assert_eq!(Assets::balance(lp_asset, &anchor), before);
    }

    assert_noop!(
      Assets::start_destroy(RuntimeOrigin::signed(ALICE), lp_asset),
      polkadot_sdk::pallet_assets::Error::<Runtime>::ContainsFreezes
    );
  });
}

fn fund_native_via_call(funder: crate::AccountId, actor_id: ActorId, amount: u128) {
  let instance = Actors::active_actor_state(actor_id).expect("Actors exists");
  let provenance = pallet_deos_actors::FundingProvenance::Signed;
  assert_ok!(Actors::preflight_funding_event(
    actor_id,
    AssetKind::Native,
    amount,
    Some(&funder),
    Some(&provenance),
  ));
  assert_ok!(<Balances as Currency<crate::AccountId>>::transfer(
    &funder,
    &instance.identity.sovereign_account,
    amount,
    polkadot_sdk::frame_support::traits::ExistenceRequirement::AllowDeath,
  ));
  assert_ok!(Actors::notify_address_event(
    actor_id,
    AssetKind::Native,
    amount,
    &funder
  ));
}

fn native_balance(who: &crate::AccountId) -> u128 {
  Balances::free_balance(who)
}

#[cfg(feature = "benchmark-authority-scaffolding")]
fn actor_state_hold_total(actor_id: ActorId) -> Balance {
  let record = Actors::actor_state_hold(actor_id).expect("User Actor state hold exists");
  record
    .breakdown
    .identity
    .saturating_add(record.breakdown.contract_head)
    .saturating_add(record.breakdown.contract_body)
    .saturating_add(record.breakdown.detector)
    .saturating_add(record.breakdown.run)
}

fn actors_owner_hold(owner: &AccountId) -> Balance {
  Balances::balance_on_hold(
    &RuntimeHoldReason::Actors(pallet_deos_actors::HoldReason::ActorState),
    owner,
  )
}

fn account_location(who: crate::AccountId) -> xcm::latest::Location {
  let mut id = [0u8; 32];
  id.copy_from_slice(who.as_ref());
  xcm::latest::Location::new(
    0,
    [xcm::latest::Junction::AccountId32 { network: None, id }],
  )
}

fn native_xcm_asset(amount: u128) -> xcm::latest::Asset {
  xcm::latest::Asset {
    id: xcm::latest::AssetId(xcm::latest::Location::here()),
    fun: xcm::latest::Fungibility::Fungible(amount),
  }
}

#[derive(Clone)]
struct MockCredit(u128);

impl UnsafeConstructorDestructor<u128> for MockCredit {
  fn unsafe_clone(&self) -> Box<dyn ImbalanceAccounting<u128>> {
    Box::new(Self(self.0))
  }

  fn forget_imbalance(&mut self) -> u128 {
    core::mem::take(&mut self.0)
  }
}

impl UnsafeManualAccounting<u128> for MockCredit {
  fn saturating_subsume(&mut self, mut other: Box<dyn ImbalanceAccounting<u128>>) {
    self.0 = self.0.saturating_add(other.amount());
    let _ = other.forget_imbalance();
  }
}

impl ImbalanceAccounting<u128> for MockCredit {
  fn amount(&self) -> u128 {
    self.0
  }

  fn saturating_take(&mut self, amount: u128) -> Box<dyn ImbalanceAccounting<u128>> {
    let taken = self.0.min(amount);
    self.0 -= taken;
    Box::new(Self(taken))
  }
}

fn asset_to_holding(asset: xcm::latest::Asset) -> AssetsInHolding {
  let mut holding = AssetsInHolding::new();
  match asset.fun {
    xcm::latest::Fungibility::Fungible(amount) => {
      holding
        .fungible
        .insert(asset.id, Box::new(MockCredit(amount)));
    }
    xcm::latest::Fungibility::NonFungible(instance) => {
      holding.non_fungible.insert((asset.id, instance));
    }
  }
  holding
}

fn advance_idle_block() {
  let now = System::block_number()
    .checked_add(1)
    .expect("test block advances");
  System::set_block_number(now);
  set_consensus_timestamp(
    u64::from(now)
      .saturating_mul(primitives::ecosystem::params::ACTOR_CADENCE_TICK_MILLIS)
      .max(
        crate::Timestamp::get()
          .checked_add(primitives::ecosystem::params::ACTOR_CADENCE_TICK_MILLIS)
          .expect("test timestamp advances"),
      ),
  );
  Actors::on_initialize(now);
}

fn run_next_idle(weight: Weight) {
  advance_idle_block();
  run_idle(weight);
}

fn run_next_current_idle(weight: Weight) {
  advance_idle_block();
  run_current_idle(weight);
}

fn run_current_idle(weight: Weight) {
  let now = System::block_number();
  let block_time =
    u64::from(now).saturating_mul(primitives::ecosystem::params::ACTOR_CADENCE_TICK_MILLIS);
  if crate::Timestamp::get() < block_time {
    set_consensus_timestamp(block_time);
  }
  ensure_current_resource_state();
  Actors::on_idle(now, weight);
}

fn run_idle(weight: Weight) {
  run_current_idle(weight);
  let mut now = System::block_number();
  for _ in 1..<Runtime as pallet_deos_actors::Config>::MaxContractSteps::get().saturating_mul(2) {
    let running = pallet_deos_actors::ActorSemanticStates::<Runtime>::iter_values().any(|state| {
      matches!(
        state,
        pallet_deos_actors::ActorSemanticState::Active(record)
          if record.hot.cycle_state == pallet_deos_actors::CycleState::Running
      )
    });
    let future_service = pallet_deos_actors::ServiceNodes::<Runtime>::iter_values()
      .any(|node| node.eligible_from > now);
    if !running && !future_service {
      break;
    }
    now = now.checked_add(1).expect("test block advances");
    System::set_block_number(now);
    set_consensus_timestamp(
      u64::from(now)
        .saturating_mul(primitives::ecosystem::params::ACTOR_CADENCE_TICK_MILLIS)
        .max(
          crate::Timestamp::get()
            .checked_add(primitives::ecosystem::params::ACTOR_CADENCE_TICK_MILLIS)
            .expect("test timestamp advances"),
        ),
    );
    Actors::on_initialize(now);
    ensure_current_resource_state();
    Actors::on_idle(now, weight);
  }
}

#[test]
fn idle_fixture_keeps_distant_consensus_time_monotonic_through_q1() {
  seeded_synthetic_actor_test_ext().execute_with(|| {
    System::set_block_number(1);
    let actor_id = create_system(
      ALICE,
      manual_schedule(),
      None,
      contract_geometry_false_steps(2),
    );
    let distant_time = 1_000_000;
    set_consensus_timestamp(distant_time);
    assert_ok!(Actors::manual_trigger(
      RuntimeOrigin::signed(ALICE),
      actor_id
    ));
    run_next_idle(Weight::MAX);
    assert_eq!(
      Actors::active_actor_state(actor_id)
        .expect("completed Actor")
        .identity
        .cycle_nonce,
      1
    );
    assert!(
      System::block_number() >= 3,
      "two Steps require distinct blocks"
    );
    let tick = primitives::ecosystem::params::ACTOR_CADENCE_TICK_MILLIS;
    assert!(crate::Timestamp::get() >= distant_time + u64::from(System::block_number() - 1) * tick);
    let before = crate::Timestamp::get();
    run_next_idle(Weight::MAX);
    assert!(crate::Timestamp::get() >= before + tick);
  });
}

fn starvation_observation_weight() -> Weight {
  <<Runtime as pallet_deos_actors::Config>::WeightInfo as WeightInfo>::scheduler_on_idle_base()
}

/// Proof-limited on_idle budget one unit short of the complete canonical outer Service owner. This
/// reaches an eligible Service head but cannot admit an attempt, the spec 8.6.3 starvation trigger.
fn starvation_blocked_budget(_actor_id: ActorId) -> Weight {
  let full =
    starvation_observation_weight().saturating_add(Actors::scheduler_complete_outer_weight_upper());
  Weight::from_parts(u64::MAX, full.proof_size().saturating_sub(1))
}

fn run_idle_until_cycle_nonce(actor_id: ActorId, target_cycle_nonce: u64) {
  for _ in 0..20 {
    run_next_idle(Weight::MAX);
    if Actors::active_actor_state(actor_id)
      .map(|state| state.identity.cycle_nonce >= target_cycle_nonce)
      .unwrap_or(false)
    {
      return;
    }
  }
  panic!("cycle nonce did not reach target");
}

fn actor_events() -> alloc::vec::Vec<Event<Runtime>> {
  System::events()
    .into_iter()
    .filter_map(|record| match record.event {
      RuntimeEvent::Actors(event) => Some(event),
      _ => None,
    })
    .collect()
}

pub fn has_actor_event(predicate: impl Fn(&Event<Runtime>) -> bool) -> bool {
  actor_events().iter().any(predicate)
}

// --- Actors Platform: Lifecycle ---

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn manual_trigger_executes_transfer_contract_steps() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let amount = 5_000_000_000_000u128;
    let actor_id = create_user(
      ALICE,
      manual_schedule(),
      None,
      transfer_contract_steps(BOB, AssetKind::Native, amount),
    );
    fund_native(actor_id, 100_000_000_000_000);
    let bob_before = native_balance(&BOB);
    assert_ok!(Actors::manual_trigger(
      RuntimeOrigin::signed(ALICE),
      actor_id
    ));
    run_next_idle(Weight::MAX);
    assert_eq!(native_balance(&BOB), bob_before.saturating_add(amount));
    assert!(has_actor_event(|event| {
      matches!(
        event,
        Event::CycleSummary {
          actor_id: id,
          cycle_nonce: 1,
          result: CycleResult::Completed,
          outcomes: OutcomeTotals {
            executed_steps: 1,
            committed_effectful_tasks: 1,
            precondition_skips: 0,
            skipped_resolution: 0,
            skipped_funding_unavailable: 0,
            failed_steps: 0,
          },
        } if *id == actor_id
      )
    }));
  });
}

#[test]
fn contract_geometry_ceiling_semantics_profile_commits_exactly_one_step_per_block() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let step_count = <Runtime as pallet_deos_actors::Config>::MaxContractSteps::get();
    let actor_id = create_system(
      ALICE,
      manual_schedule(),
      None,
      contract_geometry_false_steps(step_count),
    );
    let expected_tail_chunks = step_count
      .saturating_sub(1)
      .div_ceil(pallet_deos_actors::MAX_STEPS_PER_TAIL_CHUNK)
      as usize;
    assert_eq!(
      pallet_deos_actors::ActorContractTailChunks::<Runtime>::iter_prefix(actor_id).count(),
      expected_tail_chunks
    );
    assert_ok!(Actors::manual_trigger(
      RuntimeOrigin::signed(ALICE),
      actor_id
    ));
    assert!(Actors::actor_run_state(actor_id).is_none());
    assert_eq!(
      Actors::active_actor_state(actor_id)
        .expect("profile actor is active")
        .identity
        .cycle_nonce,
      0
    );

    let mut now = System::block_number();
    for step_index in 0..step_count {
      now = now.checked_add(1).expect("profile block advances");
      System::set_block_number(now);
      set_consensus_timestamp(
        u64::from(now).saturating_mul(primitives::ecosystem::params::ACTOR_CADENCE_TICK_MILLIS),
      );
      assert_eq!(Actors::on_initialize(now), Weight::zero());
      ensure_actor_prepass_context();
      assert_ok!(Actors::actor_prepass(RuntimeOrigin::none()));
      Actors::on_idle(now, Weight::MAX);
      assert!(has_actor_event(|event| matches!(
        event,
        Event::StepSkipped {
          actor_id: id,
          step_index: index,
          reason: StepSkippedReason::PreconditionFalse,
          ..
        } if *id == actor_id && *index == step_index
      )));
      let state = Actors::active_actor_state(actor_id).expect("profile actor remains active");
      if step_index + 1 < step_count {
        let run = Actors::actor_run_state(actor_id).expect("profile run remains open");
        assert_eq!(run.cursor, step_index + 1);
        assert_eq!(run.last_committed_step_block, Some(now));
        assert_eq!(run.eligible_at, now + 1);
        assert_eq!(state.identity.cycle_nonce, 0);
      } else {
        assert!(Actors::actor_run_state(actor_id).is_none());
        assert_eq!(state.identity.cycle_nonce, 1);
      }
    }
    assert!(has_actor_event(|event| matches!(
      event,
      Event::CycleSummary {
        actor_id: id,
        cycle_nonce: 1,
        result: CycleResult::Completed,
        outcomes,
      } if *id == actor_id
        && outcomes.executed_steps == 0
        && outcomes.precondition_skips == step_count
        && outcomes.committed_effectful_tasks == 0
    )));
  });
}

#[test]
#[ignore = "deterministic Contract storage profile; run explicitly with --nocapture"]
fn profile_contract_storage_footprint() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let step_count = <Runtime as pallet_deos_actors::Config>::MaxContractSteps::get();
    let short_actor = create_system(
      ALICE,
      manual_schedule(),
      None,
      contract_geometry_false_steps(1),
    );
    let max_actor = create_system(
      BOB,
      manual_schedule(),
      None,
      contract_geometry_false_steps(step_count),
    );
    let geometry = |actor_id| {
      let head = pallet_deos_actors::ActorContractHeads::<Runtime>::get(actor_id)
        .expect("profile head exists");
      let certificate = pallet_deos_actors::ActorUnsignaledControlCells::<Runtime>::get(actor_id)
        .expect("manual profile control cell exists")
        .admission;
      let tails = pallet_deos_actors::ActorContractTailChunks::<Runtime>::iter_prefix(actor_id)
        .collect::<Vec<_>>();
      let tail_bytes = tails
        .iter()
        .map(|(_, chunk)| chunk.encode().len())
        .sum::<usize>();
      (
        head.encode().len(),
        certificate.encode().len(),
        tails.len(),
        tail_bytes,
      )
    };
    let short = geometry(short_actor);
    let maximum = geometry(max_actor);
    assert_eq!(short.2, 0);
    assert_eq!(
      maximum.2,
      step_count
        .saturating_sub(1)
        .div_ceil(pallet_deos_actors::MAX_STEPS_PER_TAIL_CHUNK) as usize
    );
    println!(
      "CONTRACT_GEOMETRY_PROFILE steps={} funding={} short_head={} short_certificate={} short_tail_chunks={} short_tail_bytes={} max_head={} max_certificate={} max_tail_chunks={} max_tail_bytes={}",
      step_count,
      <Runtime as pallet_deos_actors::Config>::MaxFundingTrackedAssets::get(),
      short.0,
      short.1,
      short.2,
      short.3,
      maximum.0,
      maximum.1,
      maximum.2,
      maximum.3,
    );
  });
}

#[test]
fn productive_run_completion_closes_runtime_actor_after_committed_transfer() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let amount = 5_000_000_000_000u128;
    let actor_id = Actors::next_actor_id();
    let schedule = manual_schedule();
    let contract = ActorContract {
      trigger: schedule.trigger,
      cooldown_blocks: schedule.cooldown_blocks,
      window: None,
      steps: transfer_contract_steps(BOB, AssetKind::Native, amount),
      on_unfunded: pallet_deos_actors::OnUnfunded::Close,
      close_when: Some(crate::tests::common::close_when_action_and_normal_cycle()),
      parked_balance_activation: None,
      funding: FundingSourcePolicy::RuntimePolicy,
      auto_close_at_cycle_nonce: None,
    };
    assert_ok!(Actors::create_system_actor(
      RuntimeOrigin::root(),
      ALICE,
      Mutability::Mutable,
      Some(contract.clone()),
    ));
    let actor = Actors::sovereign_account_id_system(actor_id);
    fund_native(actor_id, 100_000_000_000_000);
    let actor_before = native_balance(&actor);
    let bob_before = native_balance(&BOB);

    assert_ok!(Actors::manual_trigger(RuntimeOrigin::root(), actor_id));
    assert_eq!(
      Actors::service_nodes(actor_id)
        .expect("manual trigger publishes canonical Service work")
        .eligible_from,
      2
    );
    assert!(
      Actors::actor_hot(actor_id)
        .expect("productive actor remains hot before service")
        .queue_ticket
        .is_none()
    );
    assert!(
      Actors::actor_hot(actor_id)
        .expect("productive actor remains hot before service")
        .wakeup_pointer
        .is_none()
    );

    advance_idle_block();
    let simulation = Actors::simulate_current_contract(
      actor_id,
      ActorType::System,
      Mutability::Mutable,
      contract,
      SimulationMode::FreshCurrentPlan,
      pallet_deos_actors::SimulationBudget {
        actor_control: Weight::from_parts(u64::MAX / 2, u64::MAX / 2),
        shared_economic: Weight::from_parts(u64::MAX / 2, u64::MAX / 2),
      },
    )
    .expect("ready productive contract simulates");
    assert_eq!(
      simulation.status,
      AttemptDisposition::Closed(CloseReason::BehaviorPolicySatisfied)
    );
    assert!(Actors::active_actor_state(actor_id).is_some());
    assert_eq!(native_balance(&BOB), bob_before);
    assert_eq!(native_balance(&actor), actor_before);

    run_current_idle(Weight::MAX);

    assert!(Actors::active_actor_state(actor_id).is_none());
    assert!(Actors::service_nodes(actor_id).is_none());
    assert!(Actors::deadline_handles(actor_id).is_none());
    assert_eq!(native_balance(&BOB), bob_before.saturating_add(amount));
    assert_eq!(native_balance(&actor), actor_before.saturating_sub(amount));
    assert!(has_actor_event(|event| matches!(
      event,
      Event::ActorClosed {
        actor_id: id,
        reason: CloseReason::BehaviorPolicySatisfied,
      } if *id == actor_id
    )));
  });
}

#[test]
fn native_staking_liquidity_actor_activation_requires_initialized_pool() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    assert_noop!(
      TmctolGenesisSystemActors::activate_native_staking_liquidity_actor(1),
      DispatchError::Other("StakedAssetUnavailable")
    );
    assert_ok!(create_test_asset(0, &ALICE));
    assert_ok!(mint_tokens(0, &ALICE, &BOB, 1_000));
    assert_ok!(Staking::register_staking_asset(RuntimeOrigin::root(), 0));
    assert_noop!(
      TmctolGenesisSystemActors::activate_native_staking_liquidity_actor(1),
      DispatchError::Other("NativeStakingAmmUnavailable")
    );
    assert_ok!(Staking::stake(RuntimeOrigin::signed(BOB), 0, 500));
    let staked_asset_id = Staking::staked_asset_id(0).expect("staked asset id must resolve");
    let base_asset = AssetKind::Local(0);
    let staked_asset = AssetKind::Local(staked_asset_id);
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
    assert_ok!(TmctolGenesisSystemActors::activate_native_staking_liquidity_actor(1));
    let actor = Actors::active_actor_state(
      primitives::ecosystem::actor_ids::NATIVE_STAKING_LIQUIDITY_ACTOR_ID,
    )
    .expect("Native Staking Liquidity Actor must exist");
    assert!(matches!(
      actor.contract.steps.first().map(|step| &step.task),
      Some(Task::DonateLiquidity { .. })
    ));
  });
}

#[test]
fn pool_creation_owns_an_exact_lp_reverse_index() {
  seeded_test_ext().execute_with(|| {
    const INDEXED_ASSET: u32 = 901_001;
    System::set_block_number(1);
    assert_ok!(create_test_asset(INDEXED_ASSET, &ALICE));
    let pair = (AssetKind::Native, AssetKind::Local(INDEXED_ASSET));
    assert_ok!(create_pool(RuntimeOrigin::signed(ALICE), pair.0, pair.1));
    let pool = polkadot_sdk::pallet_asset_conversion::Pools::<Runtime>::get(pair)
      .expect("created pool must exist");
    assert_eq!(
      crate::DeosRouter::lp_pair_by_token_id(pool.lp_token),
      Some(pair)
    );
    assert_noop!(
      crate::DeosRouter::register_lp_pair(
        pool.lp_token,
        (
          AssetKind::Native,
          AssetKind::Local(INDEXED_ASSET.saturating_add(1))
        ),
      ),
      pallet_deos_router::Error::<Runtime>::LpTokenPairCollision
    );
  });
}

#[test]
fn remove_liquidity_requires_and_uses_the_exact_lp_reverse_index() {
  seeded_test_ext().execute_with(|| {
    const INDEXED_ASSET: u32 = 901_002;
    System::set_block_number(1);
    assert_ok!(create_test_asset(INDEXED_ASSET, &ALICE));
    let liquidity = 1_000_000_000_000_000u128;
    assert_ok!(mint_tokens(
      INDEXED_ASSET,
      &ALICE,
      &ALICE,
      liquidity.saturating_mul(2),
    ));
    let pair = (AssetKind::Native, AssetKind::Local(INDEXED_ASSET));
    assert_ok!(create_pool(RuntimeOrigin::signed(ALICE), pair.0, pair.1));
    assert_ok!(add_liquidity(
      RuntimeOrigin::signed(ALICE),
      pair.0,
      pair.1,
      liquidity,
      liquidity,
      1,
      1,
      &ALICE,
    ));
    let pool = polkadot_sdk::pallet_asset_conversion::Pools::<Runtime>::get(pair)
      .expect("created pool must exist");
    let lp_before_add_bound = Assets::balance(pool.lp_token, &ALICE);
    let root_before_add_failure =
      polkadot_sdk::sp_io::storage::root(polkadot_sdk::sp_runtime::StateVersion::V1);
    assert_eq!(
      <TmctolLiquidityOps as LiquidityOps<AccountId, AssetKind, Balance>>::add_liquidity(
        &ALICE,
        pair.0,
        pair.1,
        liquidity / 10,
        liquidity / 10,
        Balance::MAX,
      ),
      Err(pallet_deos_actors::TaskFailure::temporary(
        DispatchError::Other("MinimumLpOutputNotMet")
      ))
    );
    assert_eq!(
      polkadot_sdk::sp_io::storage::root(polkadot_sdk::sp_runtime::StateVersion::V1),
      root_before_add_failure,
      "late LP-output rejection restores ledgers, pool, LP index, events, and issuance"
    );
    assert_eq!(Assets::balance(pool.lp_token, &ALICE), lp_before_add_bound);
    let lp_amount = Assets::balance(pool.lp_token, &ALICE) / 2;
    let root_before_remove_failure =
      polkadot_sdk::sp_io::storage::root(polkadot_sdk::sp_runtime::StateVersion::V1);
    assert!(
      <TmctolLiquidityOps as LiquidityOps<AccountId, AssetKind, Balance>>::remove_liquidity(
        &ALICE,
        AssetKind::Local(pool.lp_token),
        pair.0,
        pair.1,
        lp_amount,
        Balance::MAX,
        Balance::MAX,
      )
      .is_err()
    );
    assert_eq!(
      polkadot_sdk::sp_io::storage::root(polkadot_sdk::sp_runtime::StateVersion::V1),
      root_before_remove_failure,
      "late minimum-output rejection restores ledgers, pool, LP index, events, and issuance"
    );
    pallet_deos_router::LpPairByTokenId::<Runtime>::mutate(|pairs| {
      pairs.remove(&pool.lp_token);
    });
    assert_noop!(
      <TmctolLiquidityOps as LiquidityOps<AccountId, AssetKind, Balance>>::remove_liquidity(
        &ALICE,
        AssetKind::Local(pool.lp_token),
        pair.0,
        pair.1,
        lp_amount,
        1,
        1,
      ),
      DispatchError::Other("Pool not found for LP token")
    );
    assert_ok!(crate::DeosRouter::register_lp_pair(pool.lp_token, pair));
    let lp_before_bound_failure = Assets::balance(pool.lp_token, &ALICE);
    assert_eq!(
      <TmctolLiquidityOps as LiquidityOps<AccountId, AssetKind, Balance>>::remove_liquidity(
        &ALICE,
        AssetKind::Local(pool.lp_token),
        pair.0,
        pair.1,
        lp_amount,
        Balance::MAX,
        Balance::MAX,
      ),
      Err(pallet_deos_actors::TaskFailure::temporary(
        crate::pallet_asset_conversion::Error::<Runtime>::AssetOneWithdrawalDidNotMeetMinimum
      ))
    );
    assert_eq!(
      Assets::balance(pool.lp_token, &ALICE),
      lp_before_bound_failure
    );
    assert_ok!(<TmctolLiquidityOps as LiquidityOps<
      AccountId,
      AssetKind,
      Balance,
    >>::remove_liquidity(
      &ALICE,
      AssetKind::Local(pool.lp_token),
      pair.0,
      pair.1,
      lp_amount,
      1,
      1,
    ));
  });
}

#[test]
fn executive_canonical_pool_creation_commits_complete_topology() {
  seeded_test_ext().execute_with(|| {
    const INDEXED_ASSET: u32 = 901_003;
    System::set_block_number(1);
    let signer = sr25519::Pair::from_seed(&[43u8; 32]);
    let signer_account = crate::AccountId::from(signer.public());
    let _ = <Balances as Currency<crate::AccountId>>::deposit_creating(
      &signer_account,
      1_000_000_000_000_000_000_000_000,
    );
    assert_ok!(create_test_asset(INDEXED_ASSET, &ALICE));
    crate::configs::AssetConversionAdapter::ensure_lp_asset_namespace();
    let pair = (AssetKind::Native, AssetKind::Local(INDEXED_ASSET));
    let call = RuntimeCall::DeosRouter(pallet_deos_router::Call::create_pool {
      asset_a: pair.0,
      asset_b: pair.1,
    });
    let result = Executive::apply_extrinsic(signed_extrinsic(&signer, 0, call));
    assert!(matches!(result, Ok(Ok(_))), "{result:?}");
    let pool = polkadot_sdk::pallet_asset_conversion::Pools::<Runtime>::get(pair)
      .expect("created pool must exist");
    assert_eq!(
      crate::DeosRouter::lp_pair_by_token_id(pool.lp_token),
      Some(pair)
    );
  });
}

#[test]
fn executive_canonical_pool_creation_rolls_back_when_oracle_admission_fails() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let producer = deos_router_account();
    for index in 0..1_000 {
      let feed = crate::configs::oracle_config::deos_router_pool_feed(
        AssetKind::Local(20_000 + index),
        AssetKind::Native,
      );
      assert_ok!(Oracle::register_feed(
        RuntimeOrigin::root(),
        feed,
        producer.clone(),
        feed.meaning(),
        primitives::OracleProvenance::DeosRouterPreExecutionReserves,
        feed.scale,
        pallet_oracle::Aggregation::Ema {
          half_life_blocks: 100,
        },
        pallet_oracle::ZeroPolicy::Reject,
        false,
      ));
    }
    const INDEXED_ASSET: u32 = 901_004;
    assert_ok!(create_test_asset(INDEXED_ASSET, &ALICE));
    let signer = sr25519::Pair::from_seed(&[44u8; 32]);
    let signer_account = crate::AccountId::from(signer.public());
    let _ = <Balances as Currency<crate::AccountId>>::deposit_creating(
      &signer_account,
      1_000_000_000_000_000_000_000_000,
    );
    AssetConversionAdapter::ensure_lp_asset_namespace();
    let next_lp_before = polkadot_sdk::pallet_asset_conversion::NextPoolAssetId::<Runtime>::get();
    let pair = (AssetKind::Native, AssetKind::Local(INDEXED_ASSET));
    let call = RuntimeCall::DeosRouter(pallet_deos_router::Call::create_pool {
      asset_a: pair.0,
      asset_b: pair.1,
    });

    let result = Executive::apply_extrinsic(signed_extrinsic(&signer, 0, call));

    assert!(matches!(result, Ok(Err(_))), "{result:?}");
    assert!(!polkadot_sdk::pallet_asset_conversion::Pools::<Runtime>::contains_key(pair));
    assert_eq!(
      polkadot_sdk::pallet_asset_conversion::NextPoolAssetId::<Runtime>::get(),
      next_lp_before
    );
    assert_eq!(pallet_oracle::FeedIds::<Runtime>::decode_len(), Some(1_000));
  });
}

#[test]
fn system_actor_executes_native_staking_lp_donation_task() {
  seeded_test_ext().execute_with(|| {
    use polkadot_sdk::pallet_asset_conversion::PoolLocator;
    System::set_block_number(1);
    assert_ok!(create_test_asset(0, &ALICE));
    assert_ok!(mint_tokens(0, &ALICE, &BOB, 1_000));
    assert_ok!(Staking::register_staking_asset(RuntimeOrigin::root(), 0));
    assert_ok!(Staking::stake(RuntimeOrigin::signed(BOB), 0, 500));
    let staked_asset_id = Staking::staked_asset_id(0).expect("staked asset id must resolve");
    let base_asset = AssetKind::Local(0);
    let staked_asset = AssetKind::Local(staked_asset_id);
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
    let pool_id = <Runtime as polkadot_sdk::pallet_asset_conversion::Config>::PoolLocator::pool_id(
      &base_asset,
      &staked_asset,
    )
    .expect("NTVE/stNTVE pool id must resolve");
    let pool_account =
      <Runtime as polkadot_sdk::pallet_asset_conversion::Config>::PoolLocator::address(&pool_id)
        .expect("NTVE/stNTVE pool account must resolve");
    let pool = polkadot_sdk::pallet_asset_conversion::Pools::<Runtime>::get(&pool_id)
      .expect("NTVE/stNTVE pool must exist");
    let ratio_failure =
      crate::configs::AssetConversionAdapter::donate_balanced_liquidity_classified(
        &BOB,
        base_asset,
        staked_asset,
        40,
        20,
        Perbill::from_percent(1),
      )
      .expect_err("ratio movement must fail before transfer");
    assert_eq!(
      ratio_failure.retry,
      pallet_deos_actors::RetryClass::Temporary
    );
    let lp_supply_before =
      <Runtime as polkadot_sdk::pallet_asset_conversion::Config>::PoolAssets::total_issuance(
        pool.lp_token,
      );
    let steps = TmctolGenesisSystemActors::build_native_staking_liquidity_contract_steps(1);
    let actor_id = create_system(ALICE, manual_schedule(), None, steps);
    let sovereign = actor_account(actor_id);
    assert_ok!(Assets::transfer(
      RuntimeOrigin::signed(BOB),
      0,
      sovereign.clone().into(),
      81,
    ));
    assert_ok!(Actors::manual_trigger(
      RuntimeOrigin::signed(ALICE),
      actor_id
    ));
    run_idle(Weight::MAX);
    let usage = Actors::block_resource_state()
      .expect("liquidity service resource usage exists")
      .usage();
    assert!(usage.actor_control_used().all_gt(Weight::zero()));
    assert_eq!(
      usage.actor_effect_used(),
      <crate::weights::pallet_deos_actors::SubstrateWeight<Runtime> as pallet_deos_actors::WeightInfo>::task_donate_liquidity(),
      "one Donation effect is accounted separately from Control"
    );
    assert_eq!(usage.user_dispatch_used(), Weight::zero());
    let limits = BlockResourceBudgetValue::get().limits();
    assert!(usage.actor_control_used().all_lte(limits.actor_control()));
    assert!(usage.actor_effect_used().all_lte(limits.shared_economic()));
    assert!(usage.actor_effect_used().all_lte(limits.actor_base_turn()));
    let lp_supply_after =
      <Runtime as polkadot_sdk::pallet_asset_conversion::Config>::PoolAssets::total_issuance(
        pool.lp_token,
      );
    assert_eq!(lp_supply_after, lp_supply_before);
    assert_eq!(Assets::balance(0, pool_account.clone()), 440);
    assert_eq!(Assets::balance(staked_asset_id, pool_account), 440);
    assert_eq!(Assets::balance(0, sovereign.clone()), 1);
    assert_eq!(Assets::balance(staked_asset_id, sovereign), 0);
    let completed = Actors::active_actor_state(actor_id).unwrap();
    assert_eq!(completed.identity.cycle_nonce, 1);
    assert_eq!(completed.hot.cycle_state, pallet_deos_actors::CycleState::Idle);
    assert!(!completed.hot.pending_signal);
    assert!(Actors::actor_run_state(actor_id).is_none());
    assert!(Actors::service_nodes(actor_id).is_none());
    assert!(has_actor_event(|event| {
      matches!(
        event,
        Event::LiquidityDonated {
          actor_id: id,
          asset_a: AssetKind::Local(0),
          asset_b,
          max_amount_a: 80,
          amount_a: 40,
          amount_b: 40,
          ..
        } if *id == actor_id && *asset_b == AssetKind::Local(staked_asset_id)
      )
    }));
  });
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn user_direct_tasks_preserve_paid_action_and_asset_floors() {
  use polkadot_sdk::frame_support::traits::{LockableCurrency, WithdrawReasons};

  for is_native in [true, false] {
    for transfer in [true, false] {
      seeded_test_ext().execute_with(|| {
        System::set_block_number(1);
        let asset = if is_native {
          AssetKind::Native
        } else {
          assert_ok!(create_test_asset(0, &ALICE));
          let details = crate::pallet_assets::Asset::<Runtime>::get(0).unwrap();
          assert_eq!(details.accounts, 0);
          assert_ok!(Assets::force_asset_status(
            RuntimeOrigin::root(),
            0,
            details.owner.into(),
            details.issuer.into(),
            details.admin.into(),
            details.freezer.into(),
            2,
            false,
            false,
          ));
          assert_ok!(mint_tokens(0, &ALICE, &BOB, 100));
          AssetKind::Local(0)
        };
        let amount = AmountResolution::Percent(Perbill::one());
        let task = if transfer {
          Task::Transfer { to: BOB, asset, amount }
        } else {
          Task::Burn { asset, amount }
        };
        let actor_id = create_user(
          ALICE,
          manual_schedule(),
          None,
          vec![make_step(task)].try_into().unwrap(),
        );
        let actor = actor_account(actor_id);
        let quote = Actors::actor_cost_quote(actor_id).unwrap();
        let trigger = quote.prospective_trigger_fee.unwrap().fee;
        let pipeline = quote.prospective_pipeline_fee.unwrap().total_fee;
        let action = quote.maximum_next_action_fee.maximum_effect_fee;
        let floor = <Runtime as pallet_deos_actors::Config>::MinUserBalance::get();
        let ed = crate::EXISTENTIAL_DEPOSIT;
        let expected_debit = if is_native { 20 * ed } else { 15 };
        let target = floor + trigger + pipeline + action
          + if is_native { 10 * ed + expected_debit } else { ed };
        assert!(native_balance(&actor) <= target);
        fund_native_via_call(ALICE, actor_id, target - native_balance(&actor));
        if is_native {
          assert_ok!(<Balances as ReservableCurrency<AccountId>>::reserve(&actor, 3 * ed));
          <Balances as LockableCurrency<AccountId>>::set_lock(
            *b"dir-task", &actor, 10 * ed, WithdrawReasons::all(),
          );
        } else {
          assert_ok!(mint_tokens(0, &ALICE, &actor, 17));
          assert_eq!(System::consumers(&actor), 1);
        }
        assert_eq!(
          TmctolAssetOps::balance(&actor, AssetKind::Native),
          floor + trigger + pipeline + action + if is_native { expected_debit } else { 0 },
        );
        assert_ok!(Actors::manual_trigger(RuntimeOrigin::signed(ALICE), actor_id));
        let state = Actors::active_actor_state(actor_id).unwrap();
        let references = System::account(&actor);
        let reserved = Balances::reserved_balance(&actor);
        let sink = <Runtime as pallet_deos_actors::Config>::FeeSink::get();
        let sink_before = native_balance(&sink);
        let recipient_before = TmctolAssetOps::total_balance(&BOB, asset);
        let native_issuance = Balances::total_issuance();
        let local_issuance = Assets::total_issuance(0);
        advance_idle_block();
        let root = polkadot_sdk::sp_io::storage::root(crate::VERSION.state_version());
        let simulated = Actors::simulate_current_contract(
          actor_id, ActorType::User, Mutability::Mutable, state.contract,
          SimulationMode::FreshCurrentPlan,
          pallet_deos_actors::SimulationBudget {
            actor_control: Weight::from_parts(u64::MAX / 2, u64::MAX / 2),
            shared_economic: Weight::from_parts(u64::MAX / 2, u64::MAX / 2),
          },
        ).unwrap();
        assert_eq!(simulated.steps[0].outcome, StepOutcome::Executed);
        assert_eq!(polkadot_sdk::sp_io::storage::root(crate::VERSION.state_version()), root);
        run_current_idle(Weight::MAX);
        assert_eq!(TmctolAssetOps::balance(&actor, AssetKind::Native), floor);
        assert_eq!(native_balance(&sink), sink_before + pipeline + action);
        assert_eq!(Balances::reserved_balance(&actor), reserved);
        let after = System::account(&actor);
        assert_eq!((after.providers, after.consumers, after.sufficients),
          (references.providers, references.consumers, references.sufficients));
        assert_eq!(after.data.frozen, references.data.frozen);
        assert_eq!(Balances::total_issuance(), native_issuance
          - if is_native && !transfer { expected_debit } else { 0 });
        assert_eq!(Assets::total_issuance(0), local_issuance
          - if !is_native && !transfer { expected_debit } else { 0 });
        if !is_native {
          assert_eq!(Assets::balance(0, &actor), 2);
        }
        assert_eq!(TmctolAssetOps::total_balance(&BOB, asset), recipient_before
          + if transfer { expected_debit } else { 0 });
        assert!(has_actor_event(|event| match event {
          Event::TransferExecuted { actor_id: id, amount, to, .. } if transfer =>
            *id == actor_id && *amount == expected_debit && *to == BOB,
          Event::BurnExecuted { actor_id: id, amount, .. } if !transfer =>
            *id == actor_id && *amount == expected_debit,
          _ => false,
        }));
        assert_eq!(System::events().into_iter().filter(|record| matches!(record.event,
          RuntimeEvent::Actors(Event::ActionFeeCharged {
            actor_id: id, cycle_nonce: 1, step_index: 0, fee, ..
          }) if id == actor_id && fee == action
        )).count(), 1);
        let completed = Actors::active_actor_state(actor_id).unwrap();
        assert_eq!(completed.identity.cycle_nonce, 1);
        assert!(Actors::actor_run_state(actor_id).is_none());
        assert!(!completed.hot.pending_signal);
        run_next_current_idle(Weight::MAX);
        assert_eq!(Actors::active_actor_state(actor_id), Some(completed));
        assert_eq!(native_balance(&sink), sink_before + pipeline + action);
        assert_eq!(TmctolAssetOps::balance(&actor, AssetKind::Native), floor);
        #[cfg(feature = "try-runtime")]
        {
          assert_ok!(<Actors as Hooks<crate::BlockNumber>>::try_state(System::block_number()));
          assert_ok!(Assets::do_try_state());
          assert_ok!(<Balances as Hooks<crate::BlockNumber>>::try_state(System::block_number()));
        }
        println!("direct Task: native={is_native} transfer={transfer} debit={expected_debit} action={action} floor={floor}");
      });
    }
  }
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn user_direct_transfer_ingress_preserves_source_fee_capacity() {
  for is_native in [true, false] {
    seeded_test_ext().execute_with(|| {
      System::set_block_number(1);
      let source = Actors::sovereign_account_id(&ALICE, 0);
      let recipient = Actors::sovereign_account_id(&source, 0);
      let asset = if is_native {
        AssetKind::Native
      } else {
        assert_ok!(create_test_asset(0, &ALICE));
        let details = crate::pallet_assets::Asset::<Runtime>::get(0).unwrap();
        assert_ok!(Assets::force_asset_status(
          RuntimeOrigin::root(),
          0,
          details.owner.into(),
          details.issuer.into(),
          details.admin.into(),
          details.freezer.into(),
          2,
          false,
          false,
        ));
        AssetKind::Local(0)
      };
      let actor_id = create_user(
        ALICE,
        manual_schedule(),
        None,
        vec![make_step(Task::Transfer {
          to: recipient.clone(),
          asset,
          amount: AmountResolution::Percent(Perbill::one()),
        })].try_into().unwrap(),
      );
      assert_eq!(actor_account(actor_id), source);
      fund_native(actor_id, 100 * crate::EXISTENTIAL_DEPOSIT);
      // Dispatch-level preparation deliberately permits the payer/recipient-owner alias;
      // it makes no claim that a sovereign private key or signed history exists.
      let recipient_id = create_user(
        source.clone(),
        on_address_event_schedule(SourceFilter::Any, AssetFilter::Any),
        None,
        BoundedVec::default(),
      );
      assert_eq!(actor_account(recipient_id), recipient);
      fund_native(recipient_id, 100 * crate::EXISTENTIAL_DEPOSIT);
      assert!(!Actors::pending_signal(recipient_id));
      let hold = Actors::actor_state_hold(recipient_id).unwrap();
      assert_eq!(hold.owner, source);
      let quote = Actors::actor_cost_quote(actor_id).unwrap();
      let trigger = quote.prospective_trigger_fee.unwrap().fee;
      let pipeline = quote.prospective_pipeline_fee.unwrap().total_fee;
      let action = quote.maximum_next_action_fee.maximum_effect_fee;
      let floor = <Runtime as pallet_deos_actors::Config>::MinUserBalance::get();
      let debit = if is_native { 20 * crate::EXISTENTIAL_DEPOSIT } else { 15 };
      let required = floor + trigger + pipeline + action + if is_native { debit } else { 0 };
      let current = TmctolAssetOps::balance(&source, AssetKind::Native);
      if current > required {
        assert_ok!(TmctolAssetOps::transfer_native_ledger_only(&source, &BOB, current - required));
      } else if current < required {
        fund_native_via_call(ALICE, actor_id, required - current);
      }
      if !is_native {
        assert_ok!(mint_tokens(0, &ALICE, &source, 17));
      }
      assert_eq!(TmctolAssetOps::balance(&source, AssetKind::Native), required);
      assert_ok!(Actors::manual_trigger(RuntimeOrigin::signed(ALICE), actor_id));
      let references = System::account(&source);
      let sink = <Runtime as pallet_deos_actors::Config>::FeeSink::get();
      let sink_before = native_balance(&sink);
      let recipient_native = native_balance(&recipient);
      let recipient_asset = TmctolAssetOps::total_balance(&recipient, asset);
      let recipient_fee = address_event_trigger_fee();
      let issuance = Balances::total_issuance();
      run_next_current_idle(Weight::MAX);
      assert_eq!(TmctolAssetOps::balance(&source, AssetKind::Native), floor);
      assert_eq!(native_balance(&sink), sink_before + pipeline + action + recipient_fee);
      assert_eq!(native_balance(&recipient), recipient_native
        + if is_native { debit } else { 0 } - recipient_fee);
      assert_eq!(TmctolAssetOps::total_balance(&recipient, asset), recipient_asset + debit
        - if is_native { recipient_fee } else { 0 });
      assert_eq!(Actors::actor_state_hold(recipient_id), Some(hold));
      assert_eq!(Balances::reserved_balance(&source), references.data.reserved);
      let after = System::account(&source);
      assert_eq!((after.providers, after.consumers, after.sufficients),
        (references.providers, references.consumers, references.sufficients));
      assert_eq!(Balances::total_issuance(), issuance);
      assert!(Actors::pending_signal(recipient_id));
      assert_eq!(Actors::active_actor_state(recipient_id).unwrap().identity.cycle_nonce, 0);
      assert!(Actors::actor_run_state(recipient_id).is_none());
      assert_eq!(Actors::active_actor_state(actor_id).unwrap().identity.cycle_nonce, 1);
      assert!(Actors::actor_run_state(actor_id).is_none());
      assert_eq!(System::events().into_iter().filter(|record| matches!(record.event,
        RuntimeEvent::Actors(Event::ActionFeeCharged { actor_id: id, fee, .. })
          if id == actor_id && fee == action
      )).count(), 1);
      if !is_native {
        assert_eq!(Assets::balance(0, &source), 2);
        assert_eq!(System::consumers(&recipient), 1);
      }
      #[cfg(feature = "try-runtime")]
      {
        assert_ok!(<Actors as Hooks<crate::BlockNumber>>::try_state(System::block_number()));
        assert_ok!(Assets::do_try_state());
        assert_ok!(<Balances as Hooks<crate::BlockNumber>>::try_state(System::block_number()));
      }
      println!("direct Transfer ingress: native={is_native} debit={debit} action={action} recipient_trigger={recipient_fee} source_floor={floor}");
    });
  }
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn user_donation_transient_receipt_preserves_paid_action_capacity() {
  use polkadot_sdk::pallet_asset_conversion::PoolLocator;
  use polkadot_sdk::sp_runtime::TokenError;

  for (nonsufficient, pool_receipts, minted_receipts, receipt_min, extra_ed, max_ratio_error) in [
    (false, 400, 40, 1, false, Perbill::zero()),
    (true, 400, 40, 1, false, Perbill::zero()),
    (true, 200, 26, 1, false, Perbill::from_percent(4)),
    (true, 400, 40, 0, false, Perbill::zero()),
    (true, 400, 40, 0, true, Perbill::zero()),
  ] {
    seeded_test_ext().execute_with(|| {
      System::set_block_number(1);
      assert_ok!(create_test_asset(0, &ALICE));
      assert_ok!(mint_tokens(0, &ALICE, &BOB, 1_000));
      assert_ok!(Staking::register_staking_asset(RuntimeOrigin::root(), 0));
      assert_ok!(Staking::stake(RuntimeOrigin::signed(BOB), 0, 500));
      let receipt = Staking::staked_asset_id(0).unwrap();
      let base = AssetKind::Local(0);
      let staked = AssetKind::Local(receipt);
      assert_ok!(create_pool(RuntimeOrigin::signed(BOB), base, staked));
      assert_ok!(add_liquidity(
        RuntimeOrigin::signed(BOB),
        base,
        staked,
        400,
        pool_receipts,
        1,
        1,
        &BOB,
      ));
      if nonsufficient {
        let details = crate::pallet_assets::Asset::<Runtime>::get(receipt).unwrap();
        assert_ok!(Assets::force_asset_status(
          RuntimeOrigin::root(),
          receipt,
          details.owner.into(),
          details.issuer.into(),
          details.admin.into(),
          details.freezer.into(),
          receipt_min,
          false,
          false,
        ));
      }
      let steps = vec![make_step(Task::DonateLiquidity {
        asset_a: base,
        asset_b: staked,
        max_amount_a: AmountResolution::Fixed(80),
        max_ratio_error,
      })]
      .try_into()
      .unwrap();
      let actor_id = create_user(ALICE, manual_schedule(), None, steps);
      let actor = actor_account(actor_id);
      assert_ok!(mint_tokens(0, &ALICE, &actor, 81));
      assert!(!crate::pallet_assets::Account::<Runtime>::contains_key(
        receipt, &actor
      ));
      assert_eq!(System::consumers(&actor), 0);
      #[cfg(feature = "try-runtime")]
      assert_ok!(Assets::do_try_state());
      let quote = Actors::actor_cost_quote(actor_id).unwrap();
      let trigger = quote.prospective_trigger_fee.unwrap().fee;
      let pipeline = quote.prospective_pipeline_fee.unwrap().total_fee;
      let action = quote.maximum_next_action_fee.maximum_effect_fee;
      assert_eq!(
        action,
        <crate::WeightToFee as WeightToFee>::weight_to_fee(
          &crate::weights::pallet_deos_actors::SubstrateWeight::<Runtime>::task_donate_liquidity()
        )
      );
      let floor = <Runtime as pallet_deos_actors::Config>::MinUserBalance::get();
      let extra_native = if extra_ed {
        <Runtime as polkadot_sdk::pallet_balances::Config>::ExistentialDeposit::get()
      } else {
        0
      };
      let target = floor + trigger + pipeline + action + extra_native;
      assert!(native_balance(&actor) <= target);
      fund_native_via_call(ALICE, actor_id, target - native_balance(&actor));
      assert_ok!(Actors::manual_trigger(
        RuntimeOrigin::signed(ALICE),
        actor_id
      ));
      let state = Actors::active_actor_state(actor_id).unwrap();
      let references = System::account(&actor);
      let sink = <Runtime as pallet_deos_actors::Config>::FeeSink::get();
      let sink_before = native_balance(&sink);
      let native_issuance = Balances::total_issuance();
      let base_issuance = Assets::total_issuance(0);
      let receipt_issuance = Assets::total_issuance(receipt);
      let staking_pool = Staking::pool_account_for(0);
      let staking_custody = Assets::balance(0, &staking_pool);
      let pool_id =
        <Runtime as polkadot_sdk::pallet_asset_conversion::Config>::PoolLocator::pool_id(
          &base, &staked,
        )
        .unwrap();
      let pool_account =
        <Runtime as polkadot_sdk::pallet_asset_conversion::Config>::PoolLocator::address(&pool_id)
          .unwrap();
      let pool = polkadot_sdk::pallet_asset_conversion::Pools::<Runtime>::get(pool_id).unwrap();
      let lp_issuance = Assets::total_issuance(pool.lp_token);
      advance_idle_block();
      let root = polkadot_sdk::sp_io::storage::root(crate::VERSION.state_version());
      let simulated = Actors::simulate_current_contract(
        actor_id,
        ActorType::User,
        Mutability::Mutable,
        state.contract,
        SimulationMode::FreshCurrentPlan,
        pallet_deos_actors::SimulationBudget {
          actor_control: Weight::from_parts(u64::MAX / 2, u64::MAX / 2),
          shared_economic: Weight::from_parts(u64::MAX / 2, u64::MAX / 2),
        },
      )
      .unwrap();
      assert_eq!(
        polkadot_sdk::sp_io::storage::root(crate::VERSION.state_version()),
        root
      );
      assert_eq!(simulated.steps.len(), 1, "{:?}", simulated.status);
      let refused = receipt_min == 0 && !extra_ed;
      assert_eq!(
        simulated.steps[0].outcome,
        if refused {
          StepOutcome::Failed(pallet_deos_actors::TaskFailure::permanent(
            DispatchError::Token(TokenError::FundsUnavailable),
          ))
        } else {
          StepOutcome::Executed
        }
      );
      run_current_idle(Weight::MAX);
      let completed = Actors::active_actor_state(actor_id).unwrap();
      assert_eq!(completed.identity.cycle_nonce, 1);
      assert_eq!(
        completed.hot.cycle_state,
        pallet_deos_actors::CycleState::Idle
      );
      assert!(!completed.hot.pending_signal);
      assert_eq!(TmctolAssetOps::balance(&actor, AssetKind::Native), floor);
      assert_eq!(native_balance(&actor), floor + extra_native);
      assert_eq!(native_balance(&sink), sink_before + pipeline + action);
      assert_eq!(System::providers(&actor), references.providers);
      let retained_consumer = !refused && receipt_min == 0;
      assert_eq!(
        System::consumers(&actor),
        references.consumers + u32::from(retained_consumer)
      );
      assert_eq!(System::sufficients(&actor), references.sufficients);
      assert_eq!(Balances::reserved_balance(&actor), 0);
      assert_eq!(Balances::total_issuance(), native_issuance);
      assert_eq!(Assets::total_issuance(0), base_issuance);
      assert_eq!(
        Assets::total_issuance(receipt),
        receipt_issuance + if refused { 0 } else { minted_receipts }
      );
      assert_eq!(Assets::total_issuance(pool.lp_token), lp_issuance);
      assert_eq!(Assets::balance(0, &actor), if refused { 81 } else { 1 });
      assert_eq!(
        crate::pallet_assets::Account::<Runtime>::contains_key(receipt, &actor),
        retained_consumer
      );
      assert_eq!(Assets::balance(receipt, &actor), 0);
      let native_donation = if refused { 0 } else { 80 - minted_receipts };
      let donated_receipts = if refused { 0 } else { minted_receipts };
      assert_eq!(
        Assets::balance(0, &staking_pool),
        staking_custody + donated_receipts
      );
      assert_eq!(Assets::balance(0, &pool_account), 400 + native_donation);
      assert_eq!(
        Assets::balance(receipt, &pool_account),
        pool_receipts + donated_receipts
      );
      assert_eq!(
        has_actor_event(|event| matches!(event,
          Event::LiquidityDonated {
            actor_id: id, cycle_nonce: 1, step_index: 0,
            max_amount_a: 80, max_amount_b: 0, amount_a, amount_b, ..
          } if *id == actor_id && *amount_a == native_donation && *amount_b == minted_receipts
        )),
        !refused
      );
      if refused {
        assert!(has_actor_event(|event| matches!(event,
          Event::StepFailed { actor_id: id, step_index: 0, error, retry_class, .. }
            if *id == actor_id && *retry_class == RetryClass::Permanent
              && *error == DispatchError::Token(TokenError::FundsUnavailable)
        )));
      }
      let action_receipts = System::events()
        .into_iter()
        .filter(|record| {
          matches!(
            record.event,
            RuntimeEvent::Actors(Event::ActionFeeCharged {
              actor_id: id, cycle_nonce: 1, step_index: 0, fee, ..
            }) if id == actor_id && fee == action
          )
        })
        .count();
      assert_eq!(action_receipts, 1);
      run_next_current_idle(Weight::MAX);
      assert_eq!(Actors::active_actor_state(actor_id), Some(completed));
      assert_eq!(native_balance(&sink), sink_before + pipeline + action);
      assert_eq!(Assets::balance(0, &pool_account), 400 + native_donation);
      assert_eq!(
        Assets::balance(receipt, &pool_account),
        pool_receipts + donated_receipts
      );
      #[cfg(feature = "try-runtime")]
      assert_ok!(Assets::do_try_state());
    });
  }
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn user_donation_preserves_preexisting_receipts_below_asset_minimum() {
  use polkadot_sdk::pallet_asset_conversion::PoolLocator;

  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    assert_ok!(create_test_asset(0, &ALICE));
    assert_ok!(mint_tokens(0, &ALICE, &BOB, 1_000));
    assert_ok!(Staking::register_staking_asset(RuntimeOrigin::root(), 0));
    let receipt = Staking::staked_asset_id(0).unwrap();
    let details = crate::pallet_assets::Asset::<Runtime>::get(receipt).unwrap();
    // Configure the minimum before holders exist; a paid account may retain a smaller balance.
    assert_eq!(details.accounts, 0);
    assert_ok!(Assets::force_asset_status(
      RuntimeOrigin::root(),
      receipt,
      details.owner.into(),
      details.issuer.into(),
      details.admin.into(),
      details.freezer.into(),
      2,
      details.is_sufficient,
      false,
    ));
    assert_ok!(Staking::stake(RuntimeOrigin::signed(BOB), 0, 500));
    let base = AssetKind::Local(0);
    let staked = AssetKind::Local(receipt);
    assert_ok!(create_pool(RuntimeOrigin::signed(BOB), base, staked));
    assert_ok!(add_liquidity(
      RuntimeOrigin::signed(BOB),
      base,
      staked,
      400,
      400,
      1,
      1,
      &BOB,
    ));
    let steps = vec![make_step(Task::DonateLiquidity {
      asset_a: base,
      asset_b: staked,
      max_amount_a: AmountResolution::Fixed(80),
      max_ratio_error: Perbill::zero(),
    })]
    .try_into()
    .unwrap();
    let actor_id = create_user(ALICE, manual_schedule(), None, steps);
    let actor = actor_account(actor_id);
    assert_ok!(mint_tokens(0, &ALICE, &actor, 81));
    assert_ok!(Assets::touch_other(
      RuntimeOrigin::signed(ALICE),
      receipt,
      actor.clone().into(),
    ));
    assert_ok!(Assets::transfer(
      RuntimeOrigin::signed(BOB),
      receipt,
      actor.clone().into(),
      1,
    ));
    assert_eq!(Assets::balance(receipt, &actor), 1);
    #[cfg(feature = "try-runtime")]
    assert_ok!(Assets::do_try_state());
    let quote = Actors::actor_cost_quote(actor_id).unwrap();
    let trigger = quote.prospective_trigger_fee.unwrap().fee;
    let pipeline = quote.prospective_pipeline_fee.unwrap().total_fee;
    let action = quote.maximum_next_action_fee.maximum_effect_fee;
    let floor = <Runtime as pallet_deos_actors::Config>::MinUserBalance::get();
    let target = floor + trigger + pipeline + action;
    fund_native_via_call(ALICE, actor_id, target - native_balance(&actor));
    assert_ok!(Actors::manual_trigger(
      RuntimeOrigin::signed(ALICE),
      actor_id
    ));
    let state = Actors::active_actor_state(actor_id).unwrap();
    let sink = <Runtime as pallet_deos_actors::Config>::FeeSink::get();
    let sink_before = native_balance(&sink);
    let pool_id = <Runtime as polkadot_sdk::pallet_asset_conversion::Config>::PoolLocator::pool_id(
      &base, &staked,
    )
    .unwrap();
    let pool_account =
      <Runtime as polkadot_sdk::pallet_asset_conversion::Config>::PoolLocator::address(&pool_id)
        .unwrap();
    let staking_before = pallet_staking::Pools::<Runtime>::get(0).unwrap();
    let issuance_before = Assets::total_issuance(receipt);
    advance_idle_block();
    let root = polkadot_sdk::sp_io::storage::root(crate::VERSION.state_version());
    let simulated = Actors::simulate_current_contract(
      actor_id,
      ActorType::User,
      Mutability::Mutable,
      state.contract,
      SimulationMode::FreshCurrentPlan,
      pallet_deos_actors::SimulationBudget {
        actor_control: Weight::from_parts(u64::MAX / 2, u64::MAX / 2),
        shared_economic: Weight::from_parts(u64::MAX / 2, u64::MAX / 2),
      },
    )
    .unwrap();
    assert_eq!(
      polkadot_sdk::sp_io::storage::root(crate::VERSION.state_version()),
      root
    );
    run_current_idle(Weight::MAX);
    assert_eq!(
      Assets::balance(receipt, &actor),
      1,
      "pre-existing receipt cap is zero"
    );
    assert_eq!(Assets::balance(0, &actor), 81);
    assert_eq!(Assets::balance(0, &pool_account), 400);
    assert_eq!(Assets::balance(receipt, &pool_account), 400);
    assert_eq!(
      pallet_staking::Pools::<Runtime>::get(0).unwrap(),
      staking_before
    );
    assert_eq!(Assets::total_issuance(receipt), issuance_before);
    assert_eq!(TmctolAssetOps::balance(&actor, AssetKind::Native), floor);
    assert_eq!(native_balance(&sink), sink_before + pipeline + action);
    assert_eq!(
      simulated.steps[0].outcome,
      StepOutcome::Failed(pallet_deos_actors::TaskFailure::permanent(
        DispatchError::Other("DonationExceedsAssetBCap")
      ))
    );
    assert!(has_actor_event(|event| matches!(event,
      Event::ActionFeeCharged { actor_id: id, fee, .. } if *id == actor_id && *fee == action
    )));
    let completed = Actors::active_actor_state(actor_id).unwrap();
    run_next_current_idle(Weight::MAX);
    assert_eq!(Actors::active_actor_state(actor_id), Some(completed));
    assert_eq!(native_balance(&sink), sink_before + pipeline + action);
    #[cfg(feature = "try-runtime")]
    assert_ok!(Assets::do_try_state());
  });
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn create_user_charges_creation_fee_to_fee_sink() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let fee = <Runtime as pallet_deos_actors::Config>::ActorCreationFee::get();
    let fee_sink = <Runtime as pallet_deos_actors::Config>::FeeSink::get();
    let sink_before = native_balance(&fee_sink);
    let alice_before = native_balance(&ALICE);
    let actor_id = create_user(
      ALICE,
      manual_schedule(),
      None,
      transfer_contract_steps(BOB, AssetKind::Native, 1),
    );
    assert_eq!(native_balance(&fee_sink), sink_before.saturating_add(fee));
    assert_eq!(
      native_balance(&ALICE),
      alice_before
        .saturating_sub(fee)
        .saturating_sub(actor_state_hold_total(actor_id))
    );
  });
}

#[test]
fn actor_fee_collector_routes_the_full_amount_to_fee_sink() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let payer = BOB;
    let fee_sink = <Runtime as pallet_deos_actors::Config>::FeeSink::get();
    let fee_sink_id = primitives::ecosystem::actor_ids::FEE_SINK_ACTORS_ID;
    let amount = crate::EXISTENTIAL_DEPOSIT;
    let payer_before = native_balance(&payer);
    let fee_sink_before = native_balance(&fee_sink);
    assert_ok!(TmctolFeeCollector::collect_fee(
      &payer,
      &fee_sink,
      AssetKind::Native,
      amount,
    ));
    assert_eq!(native_balance(&payer), payer_before.saturating_sub(amount));
    assert_eq!(
      native_balance(&fee_sink),
      fee_sink_before.saturating_add(amount)
    );
    // Collection changes ledger custody only; one cadence remains the sole trigger.
    assert!(!Actors::pending_signal(fee_sink_id));
    let hot = Actors::actor_hot(fee_sink_id).expect("Fee Sink hot state");
    assert!(hot.queue_ticket.is_none());
    assert!(hot.wakeup_pointer.is_none());
    assert!(hot.trigger_wakeup_pointer.is_some());
    assert_eq!(
      Actors::active_actor_state(fee_sink_id)
        .expect("Fee Sink remains active")
        .identity
        .cycle_nonce,
      0
    );
    // The default-deny RuntimePolicy does not turn fee ingress into a signal.
  });
}

#[test]
fn actor_fee_collector_ignores_malformed_actor_and_scheduler_state() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let payer = BOB;
    let fee_sink_id = primitives::ecosystem::actor_ids::FEE_SINK_ACTORS_ID;
    let fee_sink = <Runtime as pallet_deos_actors::Config>::FeeSink::get();
    let amount = crate::EXISTENTIAL_DEPOSIT;
    let payer_before = native_balance(&payer);
    let sink_before = native_balance(&fee_sink);
    let actor_before = Actors::active_actor_state(fee_sink_id).expect("Fee Sink canonical state");
    pallet_deos_actors::ActorReadyTail::<Runtime>::put(1);
    pallet_deos_actors::ActorReadyOccupancy::<Runtime>::put(0);
    let wakeup_len = <Runtime as pallet_deos_actors::Config>::MaxActiveActors::get();
    pallet_deos_actors::WakeupCursorLen::<Runtime>::insert(
      pallet_deos_actors::WakeupClock::Block,
      wakeup_len,
    );
    System::reset_events();

    assert_ok!(TmctolFeeCollector::collect_fee(
      &payer,
      &fee_sink,
      AssetKind::Native,
      amount,
    ));

    assert_eq!(native_balance(&payer), payer_before - amount);
    assert_eq!(native_balance(&fee_sink), sink_before + amount);
    assert_eq!(
      Actors::active_actor_state(fee_sink_id).map(|state| state.encode()),
      Some(actor_before.encode())
    );
    assert_eq!(pallet_deos_actors::ActorReadyTail::<Runtime>::get(), 1);
    assert_eq!(pallet_deos_actors::ActorReadyOccupancy::<Runtime>::get(), 0);
    assert_eq!(
      pallet_deos_actors::WakeupCursorLen::<Runtime>::get(pallet_deos_actors::WakeupClock::Block),
      wakeup_len
    );
    assert!(
      System::events()
        .iter()
        .all(|record| !matches!(record.event, RuntimeEvent::Actors(..)))
    );
  });
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn actor_fee_collector_preserves_admitted_native_floor_at_ledger_boundaries() {
  use polkadot_sdk::frame_support::traits::fungible::Mutate as NativeMutate;
  use polkadot_sdk::frame_support::traits::{LockableCurrency, WithdrawReasons};

  for restricted in [false, true] {
    for (fee, sink_at_floor) in [
      (1, false),
      (crate::EXISTENTIAL_DEPOSIT, false),
      (1, true),
      (crate::EXISTENTIAL_DEPOSIT, true),
    ] {
      let mut ext = if sink_at_floor {
        super::common::new_test_ext()
      } else {
        seeded_test_ext()
      };
      ext.execute_with(|| {
        System::set_block_number(1);
        let actor_id = create_user(ALICE, manual_schedule(), None, BoundedVec::default());
        let payer = Actors::active_actor_state(actor_id)
          .expect("public User identity")
          .identity
          .sovereign_account;
        let sink = <Runtime as pallet_deos_actors::Config>::FeeSink::get();
        assert_ne!(payer, sink);
        let minimum = <Runtime as pallet_deos_actors::Config>::MinUserBalance::get();
        let frozen = if restricted {
          10 * crate::EXISTENTIAL_DEPOSIT
        } else {
          0
        };
        let reserve = if restricted {
          3 * crate::EXISTENTIAL_DEPOSIT
        } else {
          0
        };
        let target = minimum + fee + frozen;
        let initial = Balances::free_balance(&payer);
        if initial < target {
          assert_ok!(<Balances as NativeMutate<AccountId>>::mint_into(
            &payer,
            target - initial
          ));
        } else if initial > target {
          assert_ok!(<Balances as NativeMutate<AccountId>>::burn_from(
            &payer,
            initial - target,
            Preservation::Expendable,
            Precision::Exact,
            Fortitude::Polite,
          ));
        }
        if restricted {
          assert_ok!(<Balances as ReservableCurrency<AccountId>>::reserve(
            &payer, reserve
          ));
          <Balances as LockableCurrency<AccountId>>::set_lock(
            *b"fee-test",
            &payer,
            frozen,
            WithdrawReasons::all(),
          );
        }
        assert_eq!(
          TmctolAssetOps::balance(&payer, AssetKind::Native),
          minimum + fee
        );
        if sink_at_floor {
          // Public creation credits Fee Sink; prepare the lower ledger boundary separately.
          let excess = Balances::free_balance(&sink) - crate::EXISTENTIAL_DEPOSIT;
          assert_ok!(<Balances as NativeMutate<AccountId>>::burn_from(
            &sink,
            excess,
            Preservation::Preserve,
            Precision::Exact,
            Fortitude::Polite,
          ));
        }

        // Reach the issuance ceiling through checked minting, preserving global conservation.
        let remaining = Balance::MAX - Balances::total_issuance();
        let issuance_recipient = if sink_at_floor { CHARLIE } else { sink.clone() };
        assert_ok!(<Balances as NativeMutate<AccountId>>::mint_into(
          &issuance_recipient,
          remaining
        ));
        assert_eq!(Balances::total_issuance(), Balance::MAX);
        if sink_at_floor {
          assert_eq!(Balances::free_balance(&sink), crate::EXISTENTIAL_DEPOSIT);
        }
        let sink_before = Balances::free_balance(&sink);
        let source_before = System::account(&payer);
        let recipient_before = System::account(&sink);
        let reserved_before = Balances::reserved_balance(&payer);
        assert_ok!(TmctolFeeCollector::collect_fee(
          &payer,
          &sink,
          AssetKind::Native,
          fee
        ));
        assert_eq!(TmctolAssetOps::balance(&payer, AssetKind::Native), minimum);
        assert_eq!(
          Balances::free_balance(&sink),
          sink_before.checked_add(fee).unwrap()
        );
        assert_eq!(Balances::reserved_balance(&payer), reserved_before);
        assert_eq!(Balances::total_issuance(), Balance::MAX);
        assert_eq!(System::providers(&payer), source_before.providers);
        assert_eq!(System::consumers(&payer), source_before.consumers);
        assert_eq!(System::providers(&sink), recipient_before.providers);
        assert_eq!(System::consumers(&sink), recipient_before.consumers);
        assert!(!Actors::pending_signal(
          primitives::ecosystem::actor_ids::FEE_SINK_ACTORS_ID
        ));
      });
    }
  }
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn actor_trigger_collection_requires_fee_sink_anchor_after_root_balance_removal() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let actor_id = create_user(ALICE, manual_schedule(), None, BoundedVec::default());
    let payer = actor_account(actor_id);
    let sink = <Runtime as pallet_deos_actors::Config>::FeeSink::get();
    let fee = Actors::actor_cost_quote(actor_id)
      .expect("public User cost quote exists")
      .prospective_trigger_fee
      .expect("Manual has a Trigger fee")
      .fee;
    assert!(fee > 0 && fee < crate::EXISTENTIAL_DEPOSIT);
    fund_native(actor_id, fee);
    let payer_before = TmctolAssetOps::balance(&payer, AssetKind::Native);
    let floor = <Runtime as pallet_deos_actors::Config>::MinUserBalance::get();
    assert!(payer_before >= floor + fee);

    assert_noop!(
      Balances::force_set_balance(RuntimeOrigin::signed(ALICE), Address::Id(sink.clone()), 0),
      DispatchError::BadOrigin
    );
    // Public Root ledger authority can remove the recipient premise of the collection proof.
    assert_ok!(Balances::force_set_balance(
      RuntimeOrigin::root(),
      Address::Id(sink.clone()),
      0,
    ));
    assert_eq!(Balances::free_balance(&sink), 0);
    assert_eq!(
      System::providers(&sink),
      1,
      "Actor provider survives without free ED"
    );
    let state = Actors::active_actor_state(actor_id).expect("solvent User remains active");
    System::reset_events();
    for _ in 0..2 {
      assert_noop!(
        Actors::manual_trigger(RuntimeOrigin::signed(ALICE), actor_id),
        Error::<Runtime>::TriggerFeeCollectionFailed
      );
      assert_eq!(Actors::active_actor_state(actor_id), Some(state.clone()));
      assert_eq!(
        TmctolAssetOps::balance(&payer, AssetKind::Native),
        payer_before
      );
      assert_eq!(Balances::free_balance(&sink), 0);
      assert!(!Actors::pending_signal(actor_id));
    }

    assert_ok!(TmctolFeeCollector::collect_fee(
      &BOB,
      &sink,
      AssetKind::Native,
      crate::EXISTENTIAL_DEPOSIT,
    ));
    assert_eq!(Balances::free_balance(&sink), crate::EXISTENTIAL_DEPOSIT);
    assert_ok!(Actors::manual_trigger(
      RuntimeOrigin::signed(ALICE),
      actor_id
    ));
    assert!(Actors::pending_signal(actor_id));
    assert_eq!(
      TmctolAssetOps::balance(&payer, AssetKind::Native),
      payer_before - fee
    );
    assert_eq!(
      Balances::free_balance(&sink),
      crate::EXISTENTIAL_DEPOSIT + fee
    );
    assert!(Actors::actor_run_state(actor_id).is_none());
    println!(
      "Fee Sink Root boundary: Trigger fee={fee}, ED={}",
      crate::EXISTENTIAL_DEPOSIT
    );
  });
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn actor_service_pipeline_refusal_repeats_after_root_removes_fee_sink_anchor() {
  seeded_test_ext().execute_with(|| {
    type W = crate::weights::pallet_deos_actors::SubstrateWeight<Runtime>;
    System::set_block_number(1);
    ensure_actor_prepass_context();
    let _ = Actors::on_initialize(1);
    assert_ok!(Actors::actor_prepass(RuntimeOrigin::none()));
    let _ = Actors::on_idle(1, Weight::MAX);
    let steps = RuntimeContractSteps::default();
    prefund_active_user_creation(&ALICE, &steps);
    let actor_id = Actors::next_actor_id();
    let contract = user_active_contract(manual_schedule(), None, steps).unwrap();
    assert_ok!(Actors::create_user_actor(
      RuntimeOrigin::signed(ALICE),
      Mutability::Mutable,
      Some(contract.clone()),
    ));
    let quote = Actors::actor_cost_quote(actor_id).unwrap();
    let trigger_fee = quote.prospective_trigger_fee.unwrap().fee;
    let pipeline_fee = quote.prospective_pipeline_fee.unwrap().total_fee;
    assert!(pipeline_fee > 0 && pipeline_fee < crate::EXISTENTIAL_DEPOSIT);
    fund_native(actor_id, trigger_fee);
    assert_ok!(Actors::manual_trigger(
      RuntimeOrigin::signed(ALICE),
      actor_id,
    ));
    let payer = actor_account(actor_id);
    let sink = <Runtime as pallet_deos_actors::Config>::FeeSink::get();
    let floor = <Runtime as pallet_deos_actors::Config>::MinUserBalance::get();
    assert!(TmctolAssetOps::balance(&payer, AssetKind::Native) >= floor + pipeline_fee);
    assert_ok!(Balances::force_set_balance(
      RuntimeOrigin::root(),
      Address::Id(sink.clone()),
      0,
    ));
    System::reset_events();
    let retained = || {
      (
        Actors::active_actor_state(actor_id),
        pallet_deos_actors::ActorProcesses::<Runtime>::get(actor_id),
        Actors::service_nodes(actor_id),
        Actors::service_header(),
        Actors::actor_run_state(actor_id),
        System::account(&payer),
        System::account(&sink),
        Balances::total_issuance(),
        System::events(),
      )
    };
    let before = retained();
    assert_eq!(before.3.count, 1);
    let inspection = W::service_round_begin_populated()
      + W::service_round_probe_eligible()
      + W::scheduler_actor_state_probe();
    let housekeeping = W::scheduler_on_idle_base() + W::block_resource_finalize();
    for now in [2, 3] {
      System::set_block_number(now);
      let root = polkadot_sdk::sp_io::storage::root(polkadot_sdk::sp_runtime::StateVersion::V1);
      assert_eq!(
        Actors::simulate_current_contract(
          actor_id,
          ActorType::User,
          Mutability::Mutable,
          contract.clone(),
          SimulationMode::FreshCurrentPlan,
          pallet_deos_actors::SimulationBudget {
            actor_control: Weight::from_parts(u64::MAX / 2, u64::MAX / 2),
            shared_economic: Weight::zero(),
          },
        ),
        Err(pallet_deos_actors::SimulationError::FeeCollectionFailed),
      );
      assert_eq!(
        polkadot_sdk::sp_io::storage::root(polkadot_sdk::sp_runtime::StateVersion::V1),
        root,
      );
      let _ = Actors::on_initialize(now);
      let prepass = Actors::actor_prepass(RuntimeOrigin::none()).unwrap();
      let base = Actors::block_resource_state().unwrap();
      assert_eq!(
        prepass.actual_weight,
        Some(base.usage().actor_control_used())
      );
      assert!(base.usage().actor_control_used().all_gte(inspection));
      assert!(base.optional_actor_work_halted());
      assert_eq!(base.outstanding_reservations(), 0);
      assert_eq!(base.usage().actor_effect_used(), Weight::zero());
      assert_eq!(retained(), before);
      let _ = Actors::on_idle(now, Weight::MAX);
      let drain = Actors::block_resource_state().unwrap();
      let drain_control = drain
        .usage()
        .actor_control_used()
        .checked_sub(&base.usage().actor_control_used())
        .unwrap();
      assert_eq!(drain_control, housekeeping);
      assert!(drain.optional_actor_work_halted());
      assert_eq!(
        drain.phase(),
        pallet_deos_actors::BlockResourcePhase::Finalizable
      );
      assert_eq!(drain.outstanding_reservations(), 0);
      assert_eq!(drain.usage().actor_effect_used(), Weight::zero());
      assert_eq!(retained(), before);
      println!(
        "Fee Sink Service refusal: block={now}, Pipeline fee={pipeline_fee}, base Control={:?}, Drain Control={drain_control:?}",
        base.usage().actor_control_used(),
      );
    }
    assert_ok!(TmctolFeeCollector::collect_fee(
      &BOB,
      &sink,
      AssetKind::Native,
      crate::EXISTENTIAL_DEPOSIT,
    ));
    System::set_block_number(4);
    let _ = Actors::on_initialize(4);
    assert_ok!(Actors::actor_prepass(RuntimeOrigin::none()));
    assert_eq!(
      Balances::free_balance(&sink),
      crate::EXISTENTIAL_DEPOSIT + pipeline_fee
    );
    assert_eq!(
      System::account(&payer).data.free,
      before.5.data.free - pipeline_fee
    );
    assert_eq!(Actors::actor_identity(actor_id).unwrap().cycle_nonce, 1);
    assert!(!Actors::pending_signal(actor_id));
    assert!(Actors::actor_run_state(actor_id).is_none());
    assert!(Actors::service_nodes(actor_id).is_none());
  });
}

#[test]
fn actor_fee_collector_rolls_back_completely_on_ledger_failure() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let payer = BOB;
    let fee_sink = <Runtime as pallet_deos_actors::Config>::FeeSink::get();
    System::reset_events();
    let root_before =
      polkadot_sdk::sp_io::storage::root(polkadot_sdk::sp_runtime::StateVersion::V1);

    assert!(
      TmctolFeeCollector::collect_fee(
        &payer,
        &fee_sink,
        AssetKind::Native,
        native_balance(&payer).saturating_add(1),
      )
      .is_err()
    );

    assert_eq!(
      polkadot_sdk::sp_io::storage::root(polkadot_sdk::sp_runtime::StateVersion::V1),
      root_before
    );
  });
}

#[test]
fn fee_sink_allocation_respects_security_phase_and_epoch_readiness() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let fee_sink_id = primitives::ecosystem::actor_ids::FEE_SINK_ACTORS_ID;
    let fee_sink = crate::Actors::sovereign_account_id_system(fee_sink_id);
    // Genesis seeds the Fee Sink with an initial balance; add a fresh inflow so the split is
    // observable on top of the seeded anchor.
    let inflow = 2_000_000_000_000_000u128;
    let _ = <Balances as Currency<crate::AccountId>>::deposit_creating(&fee_sink, inflow);
    let total = native_balance(&fee_sink);
    let staking_pool = crate::Staking::pool_account_for(0);
    let staking_liquidity_actor = crate::Actors::sovereign_account_id_system(
      primitives::ecosystem::actor_ids::NATIVE_STAKING_LIQUIDITY_ACTOR_ID,
    );
    let pool_before = native_balance(&staking_pool);
    let liquidity_before = native_balance(&staking_liquidity_actor);
    let security_recipient = Staking::native_security_reward_account();
    let security_before = native_balance(&security_recipient);

    set_consensus_timestamp(1_000);
    System::set_block_number(2);
    Actors::on_initialize(2);
    run_idle(Weight::MAX);
    assert_eq!(native_balance(&staking_pool), pool_before);
    assert_eq!(native_balance(&staking_liquidity_actor), liquidity_before);

    let cadence_tick = Actors::actor_hot(fee_sink_id)
      .and_then(|hot| hot.trigger_wakeup_pointer)
      .expect("Fee Sink cadence is armed from the first consensus timestamp")
      .tick;
    set_consensus_timestamp(
      cadence_tick.saturating_mul(primitives::ecosystem::params::ACTOR_CADENCE_TICK_MILLIS),
    );
    System::set_block_number(3);
    Actors::on_initialize(3);
    run_idle(Weight::MAX);
    run_next_idle(Weight::MAX);

    // The benchmark runtime selects LP-backed security without opening a reward epoch here.
    if Staking::native_security_mode() == pallet_staking::NativeSecurityMode::LpBackedSelection {
      assert!(has_actor_event(|event| matches!(event,
        Event::StepFailed { actor_id, error, .. }
          if *actor_id == fee_sink_id && *error == pallet_staking::Error::<Runtime>::NativeSecurityEpochNotOpen.into()
      )));
      assert_eq!(native_balance(&staking_pool), pool_before);
      assert_eq!(native_balance(&staking_liquidity_actor), liquidity_before);
      assert_eq!(native_balance(&fee_sink), total);
      assert_eq!(native_balance(&security_recipient), security_before);
      assert!(has_actor_event(|event| matches!(event,
        Event::CycleSummary { actor_id, result: CycleResult::Failed, .. } if *actor_id == fee_sink_id
      )));
      return;
    }
    // Trusted-set cycles process 10% of the spendable buffer and split that amount 50/50.
    run_next_idle(Weight::MAX);
    let pool_delta = native_balance(&staking_pool).saturating_sub(pool_before);
    let liquidity_delta = native_balance(&staking_liquidity_actor).saturating_sub(liquidity_before);
    let distributed = pool_delta.saturating_add(liquidity_delta);
    assert_eq!(
      pool_delta, liquidity_delta,
      "Fee Sink must split its native balance exactly 50/50 between staking ingress and liquidity"
    );
    let expected = primitives::ecosystem::params::FEE_SINK_BUFFER_PCT
      .mul_floor(total.saturating_sub(crate::EXISTENTIAL_DEPOSIT));
    assert_eq!(distributed, expected);
    assert_eq!(
      native_balance(&fee_sink),
      total.saturating_sub(expected),
      "the unprocessed Fee Sink buffer and free-balance anchor remain"
    );
  });
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn permissionless_sweep_many_does_not_predict_pipeline_affordability() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let user_a_prefunded =
      user_prefunding_requirement(&transfer_contract_steps(BOB, AssetKind::Native, 1));
    let user_b_prefunded =
      user_prefunding_requirement(&transfer_contract_steps(ALICE, AssetKind::Native, 1));
    let user_a = create_user(
      ALICE,
      manual_schedule(),
      None,
      transfer_contract_steps(BOB, AssetKind::Native, 1),
    );
    let user_b = create_user(
      BOB,
      manual_schedule(),
      None,
      transfer_contract_steps(ALICE, AssetKind::Native, 1),
    );
    deplete_user_sovereign(user_a, user_a_prefunded);
    deplete_user_sovereign(user_b, user_b_prefunded);
    let system_alive = create_system(
      ALICE,
      manual_schedule(),
      None,
      transfer_contract_steps(BOB, AssetKind::Native, 1),
    );
    let sweep_ids: BoundedVec<ActorId, <Runtime as pallet_deos_actors::Config>::MaxSweepBatch> =
      BoundedVec::try_from(vec![user_a, user_b, system_alive]).expect("batch fits");
    assert_ok!(Actors::permissionless_sweep_many(
      RuntimeOrigin::signed(CHARLIE),
      sweep_ids,
    ));
    assert!(Actors::active_actor_state(user_a).is_some());
    assert!(Actors::active_actor_state(user_b).is_some());
    assert!(Actors::active_actor_state(system_alive).is_some());
    assert!(has_actor_event(|event| {
      matches!(
        event,
        Event::SweepBatchProcessed {
          requested: 3,
          closed: 0,
          alive: 3,
          missing: 0,
        }
      )
    }));
  });
}

#[test]
fn zombie_spam_attack_cost_dominates_batch_cleanup_cost() {
  seeded_test_ext().execute_with(|| {
    let active_cap = <Runtime as pallet_deos_actors::Config>::MaxActiveActors::get();
    let creation_fee = <Runtime as pallet_deos_actors::Config>::ActorCreationFee::get();
    let create_weight =
      <<Runtime as pallet_deos_actors::Config>::WeightInfo as WeightInfo>::create_user_actor();
    let create_tx_fee = <Runtime as pallet_deos_actors::Config>::WeightToFee::weight_to_fee(&create_weight);
    let attacker_cost_per_actor = creation_fee.saturating_add(create_tx_fee);
    let attacker_total_cost = attacker_cost_per_actor.saturating_mul(active_cap as u128);
    let sweep_batch_size = <Runtime as pallet_deos_actors::Config>::MaxSweepBatch::get().max(1);
    let sweep_calls = active_cap.div_ceil(sweep_batch_size);
    let batch_sweep_weight =
      <<Runtime as pallet_deos_actors::Config>::WeightInfo as WeightInfo>::permissionless_sweep_many(
        sweep_batch_size,
      );
    let batch_sweep_tx_fee =
      <Runtime as pallet_deos_actors::Config>::WeightToFee::weight_to_fee(&batch_sweep_weight);
    let cleanup_total_cost = batch_sweep_tx_fee.saturating_mul(sweep_calls as u128);
    assert!(cleanup_total_cost > 0, "Cleanup fee floor must be non-zero");
    assert!(
      attacker_total_cost >= cleanup_total_cost.saturating_mul(100),
      "Creation-cost floor must dominate bounded cleanup cost by >=100x"
    );
    let cost_ratio_bp = attacker_total_cost.saturating_mul(10_000) / cleanup_total_cost;
    println!(
      "Actors zombie economics: active_cap={}, creation_fee={}, create_tx_fee={}, attacker_total_cost={}, sweep_batch_size={}, sweep_calls={}, batch_sweep_tx_fee={}, cleanup_total_cost={}, cost_ratio={:.2}x",
      active_cap,
      creation_fee,
      create_tx_fee,
      attacker_total_cost,
      sweep_batch_size,
      sweep_calls,
      batch_sweep_tx_fee,
      cleanup_total_cost,
      (cost_ratio_bp as f64) / 10_000.0,
    );
  });
}

#[test]
fn min_user_balance_is_not_below_native_existential_deposit() {
  seeded_test_ext().execute_with(|| {
    let configured_min_user_balance = crate::configs::actor_config::ActorMinUserBalance::get();
    let min_user_balance = <Runtime as pallet_deos_actors::Config>::MinUserBalance::get();
    let native_ed = <Balances as Currency<crate::AccountId>>::minimum_balance();
    assert_eq!(
      min_user_balance,
      configured_min_user_balance.max(native_ed),
      "Runtime MinUserBalance guard must clamp below-ED configurations"
    );
    assert!(
      min_user_balance >= native_ed,
      "MinUserBalance must be >= native ExistentialDeposit"
    );
  });
}

#[test]
fn paged_queue_limits_are_independent_runtime_controls() {
  seeded_test_ext().execute_with(|| {
    assert_eq!(
      <Runtime as pallet_deos_actors::Config>::QueuePageSize::get(),
      64,
      "64 is the balanced production choice from the 32/64/128 production-Wasm comparison"
    );
    assert_eq!(
      <Runtime as pallet_deos_actors::Config>::MaxQueueEntriesScannedPerBlock::get(),
      10_000
    );
    assert_eq!(
      <Runtime as pallet_deos_actors::Config>::MaxExecutionsPerBlock::get(),
      1_000,
      "the execution count is a safety ceiling; WeightMeter remains primary"
    );
    assert_ne!(
      <Runtime as pallet_deos_actors::Config>::MaxQueueEntriesScannedPerBlock::get(),
      <Runtime as pallet_deos_actors::Config>::MaxExecutionsPerBlock::get(),
      "physical inspection and successful execution must remain independent controls"
    );
    assert_eq!(Actors::queue_head(), 0);
    assert_eq!(Actors::queue_tail(), 0);
  });
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn active_trigger_lifecycle_reconciles_only_the_dedicated_state_hold() {
  seeded_test_ext().execute_with(|| {
    let hold_before = actors_owner_hold(&ALICE);
    let actor_id = create_user(
      ALICE,
      manual_schedule(),
      None,
      transfer_contract_steps(BOB, AssetKind::Native, 1),
    );
    assert_eq!(
      actors_owner_hold(&ALICE),
      hold_before.saturating_add(actor_state_hold_total(actor_id))
    );

    assert_ok!(update_actor_contract_partial(
      RuntimeOrigin::signed(ALICE),
      actor_id,
      (Trigger::cadenced(1), 0, None),
    ));
    assert_eq!(
      actors_owner_hold(&ALICE),
      hold_before.saturating_add(actor_state_hold_total(actor_id))
    );

    age_fixture_control_clock(actor_id);
    assert_ok!(Actors::deactivate_actor(
      RuntimeOrigin::signed(ALICE),
      actor_id
    ));
    let dormant = Actors::actor_state_hold(actor_id).expect("Dormant identity hold remains");
    assert!(dormant.breakdown.identity > 0);
    assert_eq!(dormant.breakdown.contract_head, 0);
    assert_eq!(
      actors_owner_hold(&ALICE),
      hold_before.saturating_add(dormant.breakdown.identity)
    );
  });
}

#[test]
fn sched_workers_static_envelope_retains_admission_and_close_cleanup() {
  use crate::weights::pallet_deos_actors::SubstrateWeight;
  type W = SubstrateWeight<Runtime>;
  let base = W::scheduler_on_idle_base();
  let complete_outer = crate::Actors::scheduler_complete_outer_weight_upper();
  // Admission/probe overhead plus pure close cleanup; a full Step and its effect are not included.
  let actor_unit = crate::Actors::scheduler_admission_overhead()
    .saturating_add(crate::Actors::close_dispatch_weight_upper())
    .max(complete_outer);
  let reserve = <Runtime as pallet_deos_actors::Config>::ActorOnIdleReserve::get();
  let actor_service = crate::Actors::guaranteed_actor_service_weight()
    .expect("configured housekeeping must fit the runtime reserve");
  assert_eq!(
    actor_service,
    reserve.saturating_sub(base).saturating_sub(complete_outer),
    "the Actor floor must be the exact reserve remainder after fixed housekeeping"
  );
  let close_cleanup = crate::Actors::close_cleanup_weight_upper();
  assert!(
    close_cleanup.all_lte(actor_service),
    "terminal cleanup must fit the Actor floor: cleanup={close_cleanup:?}, floor={actor_service:?}"
  );
  assert!(
    actor_unit.all_lte(actor_service),
    "the Actor floor must retain admission overhead plus pure close cleanup: actor={actor_unit:?}, floor={actor_service:?}"
  );
  let combined = base
    .saturating_add(complete_outer)
    .saturating_add(actor_unit);
  assert!(
    combined.all_lte(reserve),
    "fixed base + complete outer owner + admission/close unit must fit ActorOnIdleReserve: base={base:?}, outer={complete_outer:?}, actor={actor_unit:?}, combined={combined:?}, reserve={reserve:?}"
  );
}

#[test]
fn queue_length_covers_active_actor_capacity() {
  seeded_test_ext().execute_with(|| {
    let queue_cap = <Runtime as pallet_deos_actors::Config>::MaxQueueLength::get();
    let active_cap = <Runtime as pallet_deos_actors::Config>::MaxActiveActors::get();
    assert!(
      queue_cap >= active_cap,
      "MaxQueueLength must be >= MaxActiveActors to avoid scheduler actor loss under full activation"
    );
  });
}

#[cfg(all(
  feature = "benchmark-authority-scaffolding",
  feature = "runtime-benchmarks"
))]
#[test]
fn refusing_lifecycle_host_skips_sidecar_on_user_creation_and_close() {
  use super::h1_storage_trace::{key_operations, point_access_keys, recorded};

  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let (id, creation, close) = recorded(|| {
      // Exercise the same absent-key operations under the observer before testing exclusion.
      // This separate control is outside both measured calls and owns no Actor state.
      let control = b"absent-point-control";
      let (_, observed) = key_operations("control", control, || {
        assert!(!polkadot_sdk::sp_io::storage::exists(control));
        polkadot_sdk::sp_io::storage::clear(control);
      });
      assert!(
        observed
          .iter()
          .any(|(op, _, missing)| op == "Exists" && *missing)
      );
      assert!(
        observed
          .iter()
          .any(|(op, _, missing)| op == "Put" && *missing)
      );
      let (id, creation) = point_access_keys("create", || {
        create_user(
          ALICE,
          manual_schedule(),
          None,
          transfer_contract_steps(BOB, AssetKind::Native, 1),
        )
      });
      let (result, close) = point_access_keys("close", || {
        Actors::close_actor(RuntimeOrigin::signed(ALICE), id)
      });
      assert_ok!(result);
      (id, creation, close)
    });
    let hold = pallet_deos_actors::ActorStateHolds::<Runtime>::hashed_key_for(id);
    let sidecar = pallet_deos_actors::ActorDeclarativeLifecycles::<Runtime>::hashed_key_for(id);
    // Positive controls exclude an empty trace. Missing-key probes and clears count too.
    for (phase, keys) in [("create", creation), ("close", close)] {
      assert!(
        keys.written.contains(&hold),
        "missing hold write at {phase}"
      );
      assert!(!keys.all.contains(&sidecar), "sidecar touched at {phase}");
    }
    assert!(Actors::actor_identity(id).is_none());
  });
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn refusing_lifecycle_host_rejects_misattributed_hold_on_close() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let id = create_user(
      ALICE,
      manual_schedule(),
      None,
      transfer_contract_steps(BOB, AssetKind::Native, 1),
    );
    // Keep the aggregate exact: currency release alone cannot detect this invalid breakdown.
    pallet_deos_actors::ActorStateHolds::<Runtime>::mutate(id, |slot| {
      let held = &mut slot.as_mut().unwrap().breakdown;
      assert!(held.identity > 0);
      assert_eq!(held.declarative_lifecycle, 0);
      held.identity -= 1;
      held.declarative_lifecycle = 1;
    });
    assert_noop!(
      Actors::close_actor(RuntimeOrigin::signed(ALICE), id),
      Error::<Runtime>::StateHoldInvariant
    );
  });
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn close_actor_emits_owner_initiated_reason() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let actor_id = create_user(
      ALICE,
      manual_schedule(),
      None,
      transfer_contract_steps(BOB, AssetKind::Native, 1),
    );
    let fee_sink = <Runtime as pallet_deos_actors::Config>::FeeSink::get();
    let fee_sink_before = native_balance(&fee_sink);
    assert_ok!(Actors::close_actor(RuntimeOrigin::signed(ALICE), actor_id));
    assert!(Actors::active_actor_state(actor_id).is_none());
    assert_eq!(native_balance(&fee_sink), fee_sink_before);
    assert!(has_actor_event(|event| {
      matches!(
        event,
        Event::ActorClosed {
          actor_id: id,
          reason: CloseReason::OwnerInitiated,
        } if *id == actor_id
      )
    }));
  });
}

// --- Actors Platform: Amount Resolution ---

#[test]
fn current_available_percent_keeps_system_actor_active_on_exhaustion() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let steps = BoundedVec::try_from(vec![make_step(Task::Transfer {
      to: BOB,
      asset: AssetKind::Native,
      amount: AmountResolution::Percent(Perbill::from_percent(50)),
    })])
    .expect("steps fits");
    let actor_id = create_system(ALICE, manual_schedule(), None, steps);
    assert_ok!(update_actor_contract_partial!(
      RuntimeOrigin::signed(ALICE),
      actor_id,
      FundingSourcePolicy::AnyVerifiedIngress
    ));
    fund_native_via_call(ALICE, actor_id, 10_000_000_000_000);
    assert_ok!(Actors::manual_trigger(
      RuntimeOrigin::signed(ALICE),
      actor_id
    ));
    run_idle_until_cycle_nonce(actor_id, 1);
    System::set_block_number(2);
    assert_ok!(Actors::manual_trigger(
      RuntimeOrigin::signed(ALICE),
      actor_id
    ));
    run_idle_until_cycle_nonce(actor_id, 2);
    System::set_block_number(3);
    assert_ok!(Actors::manual_trigger(
      RuntimeOrigin::signed(ALICE),
      actor_id
    ));
    run_idle_until_cycle_nonce(actor_id, 3);
    let instance = Actors::active_actor_state(actor_id).expect("Actors exists");
    assert_eq!(
      instance.hot.lifecycle,
      pallet_deos_actors::ActiveLifecycle::Active
    );
    let available_before = native_balance(&actor_account(actor_id));
    fund_native_via_call(CHARLIE, actor_id, 8_000_000_000_000);
    assert_eq!(
      native_balance(&actor_account(actor_id)),
      available_before.saturating_add(8_000_000_000_000)
    );
  });
}

#[test]
fn cycle_summary_reports_zero_current_balance_resolution_skip() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let steps = BoundedVec::try_from(vec![make_step(Task::Transfer {
      to: BOB,
      asset: AssetKind::Native,
      amount: AmountResolution::Percent(Perbill::from_percent(50)),
    })])
    .expect("steps fits");
    let actor_id = create_system(ALICE, manual_schedule(), None, steps);
    assert_ok!(Actors::manual_trigger(
      RuntimeOrigin::signed(ALICE),
      actor_id
    ));
    run_idle_until_cycle_nonce(actor_id, 1);
    assert!(has_actor_event(|event| {
      matches!(
        event,
        Event::CycleSummary {
          actor_id: id,
          cycle_nonce: 1,
          result: CycleResult::Completed,
          outcomes: OutcomeTotals {
            executed_steps: 0,
            committed_effectful_tasks: 0,
            precondition_skips: 0,
            skipped_resolution: 1,
            skipped_funding_unavailable: 0,
            failed_steps: 0,
          },
        } if *id == actor_id
      )
    }));
  });
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn current_available_percent_executes_and_keeps_user_actor_active() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let steps = BoundedVec::try_from(vec![make_step(Task::Transfer {
      to: BOB,
      asset: AssetKind::Native,
      amount: AmountResolution::Percent(Perbill::from_percent(100)),
    })])
    .expect("steps fits");
    let prefunded = user_prefunding_requirement(&steps);
    let actor_id = create_user(ALICE, manual_schedule(), None, steps);
    deplete_user_sovereign(actor_id, prefunded);
    fund_native_via_call(ALICE, actor_id, 1_000_000_000_000);
    assert_ok!(Actors::manual_trigger(
      RuntimeOrigin::signed(ALICE),
      actor_id
    ));
    run_idle(Weight::MAX);
    assert!(Actors::active_actor_state(actor_id).is_some());
    assert_eq!(
      native_balance(&actor_account(actor_id)),
      <Runtime as pallet_deos_actors::Config>::MinUserBalance::get(),
      "complete native input resolution and Action collection retain the User floor",
    );
    assert!(has_actor_event(|event| {
      matches!(
        event,
        Event::TransferExecuted {
          actor_id: id,
          step_index: 0,
          amount,
          ..
        } if *id == actor_id && *amount > 0
      )
    }));
  });
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn actor_liquidity_pool_deposits_preserve_paid_user_action_capacity() {
  for deposit_backed in [false, true] {
    seeded_test_ext().execute_with(|| {
      System::set_block_number(1);
      let assets = [901_101, 901_102];
      let amount = 1_000_000;
      for asset in assets {
        assert_ok!(Assets::force_create(
          RuntimeOrigin::root(),
          asset,
          ALICE.into(),
          false,
          1,
        ));
      }
      let task = Task::AddLiquidity {
        asset_a: AssetKind::Local(assets[0]),
        asset_b: AssetKind::Local(assets[1]),
        amount_a: AmountResolution::Fixed(amount),
        amount_b: AmountResolution::Fixed(amount),
        min_lp_out: 1,
      };
      let steps = BoundedVec::try_from(vec![make_step(task)]).unwrap();
      let actor_id = create_user(ALICE, manual_schedule(), None, steps);
      let actor = actor_account(actor_id);
      for asset in assets {
        assert_ok!(mint_tokens(asset, &ALICE, &actor, amount + 1));
      }
      let quote = Actors::actor_cost_quote(actor_id).unwrap();
      let trigger = quote.prospective_trigger_fee.unwrap().fee;
      let pipeline = quote.prospective_pipeline_fee.unwrap().total_fee;
      let action = quote.maximum_next_action_fee.maximum_effect_fee;
      let floor = <Runtime as pallet_deos_actors::Config>::MinUserBalance::get();
      let deposit =
        3 * <Runtime as polkadot_sdk::pallet_assets::Config>::AssetAccountDeposit::get();
      let preservation =
        native_balance(&actor) - TmctolAssetOps::balance(&actor, AssetKind::Native);
      let target = floor
        + preservation
        + trigger
        + pipeline
        + action
        + if deposit_backed { deposit } else { 0 };
      assert!(native_balance(&actor) <= target);
      let extra = target - native_balance(&actor);
      if extra > 0 {
        fund_native_via_call(ALICE, actor_id, extra);
      }
      assert_ok!(Actors::manual_trigger(
        RuntimeOrigin::signed(ALICE),
        actor_id
      ));
      let before = Actors::active_actor_state(actor_id).unwrap();
      let custody = native_balance(&actor);
      let sink = <Runtime as pallet_deos_actors::Config>::FeeSink::get();
      let sink_balance = native_balance(&sink);
      assert_eq!(custody, target - trigger);
      assert_eq!(
        TmctolAssetOps::balance(&actor, AssetKind::Native),
        floor + pipeline + action + if deposit_backed { deposit } else { 0 },
      );
      assert_eq!(Balances::reserved_balance(&actor), 0);
      let pair = (AssetKind::Local(assets[0]), AssetKind::Local(assets[1]));
      advance_idle_block();
      let root = polkadot_sdk::sp_io::storage::root(crate::VERSION.state_version());
      let simulated = Actors::simulate_current_contract(
        actor_id,
        ActorType::User,
        Mutability::Mutable,
        before.contract.clone(),
        SimulationMode::FreshCurrentPlan,
        pallet_deos_actors::SimulationBudget {
          actor_control: Weight::from_parts(u64::MAX / 2, u64::MAX / 2),
          shared_economic: Weight::from_parts(u64::MAX / 2, u64::MAX / 2),
        },
      );
      if deposit_backed {
        assert_eq!(simulated.unwrap().steps[0].outcome, StepOutcome::Executed);
      } else {
        assert_eq!(
          simulated.unwrap().steps[0].outcome,
          StepOutcome::Failed(pallet_deos_actors::TaskFailure::permanent(
            DispatchError::Token(polkadot_sdk::sp_runtime::TokenError::FundsUnavailable)
          ))
        );
      }
      assert_eq!(
        polkadot_sdk::sp_io::storage::root(crate::VERSION.state_version()),
        root
      );
      run_current_idle(Weight::MAX);
      if deposit_backed {
        let state = Actors::active_actor_state(actor_id).unwrap();
        assert_eq!(state.identity.cycle_nonce, 1);
        assert_eq!(TmctolAssetOps::balance(&actor, AssetKind::Native), floor);
        assert_eq!(Balances::reserved_balance(&actor), deposit);
        assert_eq!(native_balance(&sink), sink_balance + pipeline + action);
        assert!(crate::AssetConversion::get_reserves(pair.0, pair.1).is_ok());
        assert!(has_actor_event(|event| matches!(event,
          Event::ActionFeeCharged { actor_id: id, fee, .. }
            if *id == actor_id && *fee == action
        )));
      } else {
        let state = Actors::active_actor_state(actor_id).unwrap();
        assert_eq!(state.identity.cycle_nonce, 1);
        assert!(!state.hot.pending_signal);
        assert_eq!(native_balance(&actor), custody - pipeline - action);
        assert_eq!(TmctolAssetOps::balance(&actor, AssetKind::Native), floor);
        assert_eq!(Balances::reserved_balance(&actor), 0);
        assert_eq!(native_balance(&sink), sink_balance + pipeline + action);
        for asset in assets {
          assert_eq!(Assets::balance(asset, &actor), amount + 1);
        }
        assert!(crate::AssetConversion::get_reserves(pair.0, pair.1).is_err());
        assert!(has_actor_event(|event| matches!(event,
          Event::ActionFeeCharged { actor_id: id, fee, .. } if *id == actor_id && *fee == action
        )));
        assert!(
          Actors::block_resource_state()
            .unwrap()
            .usage()
            .actor_control_used()
            .ref_time()
            > 0
        );
        run_next_current_idle(Weight::MAX);
        assert_eq!(Actors::active_actor_state(actor_id), Some(state));
        assert_eq!(native_balance(&sink), sink_balance + pipeline + action);
      }
    });
  }
}

#[test]
fn system_liquidity_pool_deposits_do_not_impose_a_user_fee_floor() {
  for anchor_backed in [false, true] {
    seeded_test_ext().execute_with(|| {
      System::set_block_number(1);
      let assets = [901_111, 901_112];
      let amount = 1_000_000;
      for asset in assets {
        assert_ok!(Assets::force_create(
          RuntimeOrigin::root(),
          asset,
          ALICE.into(),
          false,
          1
        ));
      }
      let steps = BoundedVec::try_from(vec![make_step(Task::AddLiquidity {
        asset_a: AssetKind::Local(assets[0]),
        asset_b: AssetKind::Local(assets[1]),
        amount_a: AmountResolution::Fixed(amount),
        amount_b: AmountResolution::Fixed(amount),
        min_lp_out: 1,
      })])
      .unwrap();
      let actor_id = create_system(ALICE, manual_schedule(), None, steps);
      let actor = actor_account(actor_id);
      let deposit = <Runtime as polkadot_sdk::pallet_assets::Config>::AssetAccountDeposit::get();
      let anchor = if anchor_backed { crate::EXISTENTIAL_DEPOSIT } else { 0 };
      fund_native(actor_id, 3 * deposit + anchor);
      for asset in assets {
        assert_ok!(mint_tokens(asset, &ALICE, &actor, amount + 1));
      }
      let sink = <Runtime as pallet_deos_actors::Config>::FeeSink::get();
      let sink_before = native_balance(&sink);
      assert_ok!(Actors::manual_trigger(RuntimeOrigin::root(), actor_id));
      let state = Actors::active_actor_state(actor_id).unwrap();
      advance_idle_block();
      let root = polkadot_sdk::sp_io::storage::root(crate::VERSION.state_version());
      let simulated = Actors::simulate_current_contract(
        actor_id,
        ActorType::System,
        Mutability::Mutable,
        state.contract,
        SimulationMode::FreshCurrentPlan,
        pallet_deos_actors::SimulationBudget {
          actor_control: Weight::from_parts(u64::MAX / 2, u64::MAX / 2),
          shared_economic: Weight::from_parts(u64::MAX / 2, u64::MAX / 2),
        },
      ).unwrap();
      assert_eq!(
        simulated.steps[0].outcome,
        if anchor_backed {
          StepOutcome::Executed
        } else {
          StepOutcome::Failed(pallet_deos_actors::TaskFailure::permanent(
            DispatchError::Token(polkadot_sdk::sp_runtime::TokenError::FundsUnavailable),
          ))
        },
      );
      assert_eq!(polkadot_sdk::sp_io::storage::root(crate::VERSION.state_version()), root);
      run_current_idle(Weight::MAX);
      assert_eq!(
        Actors::active_actor_state(actor_id)
          .unwrap()
          .identity
          .cycle_nonce,
        1
      );
      assert_eq!(Balances::reserved_balance(&actor), if anchor_backed { 3 * deposit } else { 0 });
      assert_eq!(native_balance(&actor), if anchor_backed { anchor } else { 3 * deposit });
      assert!(native_balance(&actor) < <Runtime as pallet_deos_actors::Config>::MinUserBalance::get());
      assert_eq!(native_balance(&sink), sink_before);
      if anchor_backed {
        assert!(has_actor_event(|event| matches!(event,
        Event::LiquidityAdded { actor_id: id, .. } if *id == actor_id
        )));
      } else {
        assert!(crate::AssetConversion::get_reserves(AssetKind::Local(assets[0]), AssetKind::Local(assets[1])).is_err());
        for asset in assets {
          assert_eq!(Assets::balance(asset, &actor), amount + 1);
        }
        assert!(has_actor_event(|event| matches!(event,
          Event::StepFailed { actor_id: id, error, .. }
            if *id == actor_id && *error == DispatchError::Token(polkadot_sdk::sp_runtime::TokenError::FundsUnavailable)
        )));
      }
      assert!(has_actor_event(|event| matches!(event,
        Event::ActionFeeCharged { actor_id: id, fee: 0, .. } if *id == actor_id
      )));
      let completed = Actors::active_actor_state(actor_id).unwrap();
      assert!(!completed.hot.pending_signal);
      run_next_current_idle(Weight::MAX);
      assert_eq!(Actors::active_actor_state(actor_id), Some(completed));
      assert_eq!(native_balance(&sink), sink_before);
    });
  }
}

#[test]
fn system_liquidity_existing_pool_without_native_anchor_needs_no_actor_fee() {
  use polkadot_sdk::pallet_asset_conversion::PoolLocator;

  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let assets = [901_113, 901_114];
    let amount = 1_000_000;
    for asset in assets {
      assert_ok!(create_test_asset(asset, &ALICE));
      assert_ok!(mint_tokens(asset, &ALICE, &BOB, 2 * amount + 1));
    }
    let pair = (AssetKind::Local(assets[0]), AssetKind::Local(assets[1]));
    assert_ok!(create_pool(RuntimeOrigin::signed(BOB), pair.0, pair.1));
    assert_ok!(add_liquidity(
      RuntimeOrigin::signed(BOB),
      pair.0,
      pair.1,
      amount,
      amount,
      0,
      0,
      &BOB,
    ));
    let pool_id = <Runtime as polkadot_sdk::pallet_asset_conversion::Config>::PoolLocator::pool_id(
      &pair.0, &pair.1,
    )
    .unwrap();
    let lp = polkadot_sdk::pallet_asset_conversion::Pools::<Runtime>::get(pool_id)
      .unwrap()
      .lp_token;
    let steps = vec![make_step(Task::AddLiquidity {
      asset_a: pair.0,
      asset_b: pair.1,
      amount_a: AmountResolution::Fixed(amount),
      amount_b: AmountResolution::Fixed(amount),
      min_lp_out: 1,
    })]
    .try_into()
    .unwrap();
    let actor_id = create_system(ALICE, manual_schedule(), None, steps);
    let actor = actor_account(actor_id);
    for asset in assets {
      assert_ok!(mint_tokens(asset, &ALICE, &actor, amount + 1));
    }
    assert_ok!(Assets::touch_other(
      RuntimeOrigin::signed(BOB),
      lp,
      actor.clone().into()
    ));
    assert_eq!(native_balance(&actor), 0);
    assert_eq!(Balances::reserved_balance(&actor), 0);
    let sink = <Runtime as pallet_deos_actors::Config>::FeeSink::get();
    let sink_before = native_balance(&sink);
    assert_ok!(Actors::manual_trigger(RuntimeOrigin::root(), actor_id));
    run_next_current_idle(Weight::MAX);
    let completed = Actors::active_actor_state(actor_id).unwrap();
    assert_eq!(completed.identity.cycle_nonce, 1);
    assert_eq!(native_balance(&actor), 0);
    assert_eq!(Balances::reserved_balance(&actor), 0);
    assert_eq!(native_balance(&sink), sink_before);
    assert!(Assets::balance(lp, &actor) > 0);
    for asset in assets {
      assert_eq!(Assets::balance(asset, &actor), 1);
    }
    assert!(has_actor_event(|event| matches!(event,
      Event::LiquidityAdded { actor_id: id, .. } if *id == actor_id
    )));
    assert!(has_actor_event(|event| matches!(event,
      Event::ActionFeeCharged { actor_id: id, fee: 0, .. } if *id == actor_id
    )));
    run_next_current_idle(Weight::MAX);
    assert_eq!(Actors::active_actor_state(actor_id), Some(completed));
    assert_eq!(native_balance(&sink), sink_before);
  });
}

fn first_nonsufficient_swap_task(exact_out: bool) -> (TaskOf<Runtime>, u32, Balance) {
  let asset = 901_201;
  let output = AssetKind::Local(asset);
  let liquidity = 3_000_000_000_000;
  assert_ok!(Assets::force_create(
    RuntimeOrigin::root(),
    asset,
    ALICE.into(),
    false,
    1,
  ));
  assert_ok!(mint_tokens(asset, &ALICE, &ALICE, liquidity + 1));
  assert_ok!(create_pool(
    RuntimeOrigin::signed(ALICE),
    AssetKind::Native,
    output,
  ));
  assert_ok!(add_liquidity(
    RuntimeOrigin::signed(ALICE),
    AssetKind::Native,
    output,
    liquidity,
    liquidity,
    0,
    0,
    &ALICE,
  ));
  let amount_out = 1_000_000;
  let amount_in = crate::DeosRouter::quote_exact_out(ALICE, AssetKind::Native, output, amount_out)
    .unwrap()
    .amount_in;
  let task = if exact_out {
    Task::SwapOut {
      asset_out: output,
      amount_out: AmountResolution::Fixed(amount_out),
      asset_in: AssetKind::Native,
      input_limit: InputLimit::Absolute(amount_in),
      slippage_tolerance: Perbill::zero(),
    }
  } else {
    Task::SwapIn {
      asset_in: AssetKind::Native,
      amount_in: AmountResolution::Fixed(amount_in),
      asset_out: output,
      slippage_tolerance: Perbill::zero(),
    }
  };
  (task, asset, amount_in)
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn actor_swaps_first_nonsufficient_output_preserve_paid_user_action_capacity() {
  for exact_out in [false, true] {
    for provider_backed in [false, true] {
      seeded_test_ext().execute_with(|| {
        System::set_block_number(1);
        let (task, asset, amount_in) = first_nonsufficient_swap_task(exact_out);
        let output = AssetKind::Local(asset);
        let steps = BoundedVec::try_from(vec![make_step(task)]).unwrap();
        let actor_id = create_user(ALICE, manual_schedule(), None, steps);
        let actor = actor_account(actor_id);
        assert_eq!(System::account(&actor).consumers, 0);
        assert_eq!(System::account(&actor).providers, 1);
        assert_eq!(Assets::balance(asset, &actor), 0);
        assert_eq!(
          TmctolAssetOps::balance(&actor, AssetKind::Native),
          native_balance(&actor)
        );
        let quote = Actors::actor_cost_quote(actor_id).unwrap();
        let trigger = quote.prospective_trigger_fee.unwrap().fee;
        let pipeline = quote.prospective_pipeline_fee.unwrap().total_fee;
        let action = quote.maximum_next_action_fee.maximum_effect_fee;
        type EffectWeights = crate::weights::pallet_deos_actors::SubstrateWeight<Runtime>;
        let effect = if exact_out {
          EffectWeights::task_dex_exact_out()
        } else {
          EffectWeights::task_dex_exact_in()
        };
        assert_eq!(
          action,
          <crate::WeightToFee as WeightToFee>::weight_to_fee(&effect)
        );
        let floor = <Runtime as pallet_deos_actors::Config>::MinUserBalance::get();
        let target = floor
          + trigger
          + pipeline
          + action
          + amount_in
          + if provider_backed {
            crate::EXISTENTIAL_DEPOSIT
          } else {
            0
          };
        assert!(native_balance(&actor) <= target);
        fund_native_via_call(ALICE, actor_id, target - native_balance(&actor));
        assert_ok!(Actors::manual_trigger(
          RuntimeOrigin::signed(ALICE),
          actor_id
        ));
        let before = Actors::active_actor_state(actor_id).unwrap();
        let custody = native_balance(&actor);
        let pool_before = crate::AssetConversion::get_reserves(AssetKind::Native, output).unwrap();
        let burn =
          Actors::sovereign_account_id_system(primitives::ecosystem::actor_ids::BURN_ACTOR_ID);
        let burn_before = native_balance(&burn);
        let native_issuance = Balances::total_issuance();
        let asset_issuance = Assets::total_supply(asset);
        let sink = <Runtime as pallet_deos_actors::Config>::FeeSink::get();
        let sink_before = native_balance(&sink);
        advance_idle_block();
        let root = polkadot_sdk::sp_io::storage::root(crate::VERSION.state_version());
        let simulated = Actors::simulate_current_contract(
          actor_id,
          ActorType::User,
          Mutability::Mutable,
          before.contract.clone(),
          SimulationMode::FreshCurrentPlan,
          pallet_deos_actors::SimulationBudget {
            actor_control: Weight::from_parts(u64::MAX / 2, u64::MAX / 2),
            shared_economic: Weight::from_parts(u64::MAX / 2, u64::MAX / 2),
          },
        );
        if provider_backed {
          assert_eq!(simulated.unwrap().steps[0].outcome, StepOutcome::Executed);
        } else {
          assert_eq!(
            simulated.unwrap().steps[0].outcome,
            StepOutcome::Failed(pallet_deos_actors::TaskFailure::permanent(
              DispatchError::Token(polkadot_sdk::sp_runtime::TokenError::FundsUnavailable),
            ))
          );
        }
        assert_eq!(
          polkadot_sdk::sp_io::storage::root(crate::VERSION.state_version()),
          root
        );
        run_current_idle(Weight::MAX);
        assert_eq!(Balances::total_issuance(), native_issuance);
        assert_eq!(Assets::total_supply(asset), asset_issuance);
        if provider_backed {
          assert_eq!(
            Actors::active_actor_state(actor_id)
              .unwrap()
              .identity
              .cycle_nonce,
            1
          );
          assert_eq!(System::account(&actor).consumers, 1);
          assert!(Assets::balance(asset, &actor) > 0);
          assert_eq!(TmctolAssetOps::balance(&actor, AssetKind::Native), floor);
          assert_eq!(native_balance(&actor), floor + crate::EXISTENTIAL_DEPOSIT);
          assert_eq!(native_balance(&sink), sink_before + pipeline + action);
        } else {
          let state = Actors::active_actor_state(actor_id).unwrap();
          assert_eq!(state.identity.cycle_nonce, 1);
          assert!(!state.hot.pending_signal);
          assert_eq!(System::account(&actor).consumers, 0);
          assert_eq!(native_balance(&actor), custody - pipeline - action);
          assert_eq!(
            TmctolAssetOps::balance(&actor, AssetKind::Native),
            floor + amount_in
          );
          assert_eq!(Assets::balance(asset, &actor), 0);
          assert_eq!(
            crate::AssetConversion::get_reserves(AssetKind::Native, output).unwrap(),
            pool_before
          );
          assert_eq!(native_balance(&sink), sink_before + pipeline + action);
          assert_eq!(native_balance(&burn), burn_before);
          assert!(has_actor_event(|event| matches!(event,
            Event::ActionFeeCharged { actor_id: id, fee, .. } if *id == actor_id && *fee == action
          )));
          run_next_current_idle(Weight::MAX);
          assert_eq!(Actors::active_actor_state(actor_id), Some(state));
          assert_eq!(native_balance(&sink), sink_before + pipeline + action);
        }
      });
    }
  }
}

#[test]
fn system_swaps_first_nonsufficient_output_do_not_impose_a_user_fee_floor() {
  for exact_out in [false, true] {
    seeded_test_ext().execute_with(|| {
      System::set_block_number(1);
      let (task, asset, amount_in) = first_nonsufficient_swap_task(exact_out);
      let steps = BoundedVec::try_from(vec![make_step(task)]).unwrap();
      let actor_id = create_system(ALICE, manual_schedule(), None, steps);
      let actor = actor_account(actor_id);
      fund_native(actor_id, amount_in + crate::EXISTENTIAL_DEPOSIT);
      assert_eq!(System::account(&actor).consumers, 0);
      // System custody retains its runtime-owned provider independently of Native funding.
      assert_eq!(System::account(&actor).providers, 2);
      assert_eq!(
        Actors::actor_cost_quote(actor_id)
          .unwrap()
          .maximum_next_action_fee
          .maximum_effect_fee,
        0
      );
      let sink = <Runtime as pallet_deos_actors::Config>::FeeSink::get();
      let sink_before = native_balance(&sink);
      assert_ok!(Actors::manual_trigger(RuntimeOrigin::root(), actor_id));
      run_next_current_idle(Weight::MAX);
      assert_eq!(
        Actors::active_actor_state(actor_id)
          .unwrap()
          .identity
          .cycle_nonce,
        1
      );
      assert_eq!(System::account(&actor).consumers, 1);
      assert!(Assets::balance(asset, &actor) > 0);
      assert!(
        native_balance(&actor) < <Runtime as pallet_deos_actors::Config>::MinUserBalance::get()
      );
      assert_eq!(native_balance(&sink), sink_before);
      assert!(has_actor_event(|event| matches!(event,
        Event::ActionFeeCharged { actor_id: id, fee: 0, .. } if *id == actor_id
      )));
    });
  }
}

#[test]
fn swap_exact_in_zero_tolerance_matches_caller_aware_router_quote() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    assert_ok!(super::common::setup_deos_router_infrastructure());
    let amount_in = crate::EXISTENTIAL_DEPOSIT.saturating_mul(10);
    let quote = crate::DeosRouter::quote_exact_input(
      ALICE,
      AssetKind::Native,
      AssetKind::Local(ASSET_A),
      amount_in,
    )
    .expect("caller-aware route is quotable");
    let amount_out = crate::configs::actor_config::TmctolDexOps::swap_exact_in(
      ExecutionContext::new(&ALICE, ActorType::User),
      AssetKind::Native,
      AssetKind::Local(ASSET_A),
      amount_in,
      Perbill::zero(),
    )
    .expect("zero-tolerance exact-input swap succeeds at its executable quote");
    assert_eq!(amount_out.recipient_amount_out, quote.amount_out);
  });
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn actor_remove_liquidity_first_nonsufficient_outputs_preserve_paid_user_action_capacity() {
  use polkadot_sdk::pallet_asset_conversion::PoolLocator;

  for provider_backed in [false, true] {
    seeded_test_ext().execute_with(|| {
      System::set_block_number(1);
      let assets = [901_221, 901_222];
      let liquidity = 3_000_000_000_000;
      for asset in assets {
        assert_ok!(Assets::force_create(
          RuntimeOrigin::root(),
          asset,
          ALICE.into(),
          false,
          1
        ));
        assert_ok!(mint_tokens(asset, &ALICE, &ALICE, liquidity + 1));
      }
      let pair = (AssetKind::Local(assets[0]), AssetKind::Local(assets[1]));
      assert_ok!(create_pool(RuntimeOrigin::signed(ALICE), pair.0, pair.1));
      assert_ok!(add_liquidity(
        RuntimeOrigin::signed(ALICE),
        pair.0,
        pair.1,
        liquidity,
        liquidity,
        0,
        0,
        &ALICE
      ));
      let pool_id =
        <Runtime as polkadot_sdk::pallet_asset_conversion::Config>::PoolLocator::pool_id(
          &pair.0, &pair.1,
        )
        .unwrap();
      let lp = polkadot_sdk::pallet_asset_conversion::Pools::<Runtime>::get(pool_id)
        .unwrap()
        .lp_token;
      let amount = 1_000_000;
      let steps = BoundedVec::try_from(vec![make_step(Task::RemoveLiquidity {
        lp_asset: AssetKind::Local(lp),
        asset_a: pair.0,
        asset_b: pair.1,
        lp_amount: AmountResolution::Fixed(amount),
        min_amount_a: 1,
        min_amount_b: 1,
      })])
      .unwrap();
      let actor_id = create_user(ALICE, manual_schedule(), None, steps);
      let actor = actor_account(actor_id);
      // A public third-party account deposit permits LP custody without a consumer reference.
      assert_ok!(Assets::touch_other(
        RuntimeOrigin::signed(ALICE),
        lp,
        actor.clone().into()
      ));
      assert_ok!(Assets::transfer(
        RuntimeOrigin::signed(ALICE),
        lp,
        actor.clone().into(),
        amount + 1
      ));
      assert_eq!(System::account(&actor).consumers, 0);
      assert_eq!(System::account(&actor).providers, 1);
      let quote = Actors::actor_cost_quote(actor_id).unwrap();
      let trigger = quote.prospective_trigger_fee.unwrap().fee;
      let pipeline = quote.prospective_pipeline_fee.unwrap().total_fee;
      let action = quote.maximum_next_action_fee.maximum_effect_fee;
      assert_eq!(
        action,
        <crate::WeightToFee as WeightToFee>::weight_to_fee(
          &crate::weights::pallet_deos_actors::SubstrateWeight::<Runtime>::task_remove_liquidity()
        )
      );
      let floor = <Runtime as pallet_deos_actors::Config>::MinUserBalance::get();
      let target = floor
        + trigger
        + pipeline
        + action
        + if provider_backed {
          crate::EXISTENTIAL_DEPOSIT
        } else {
          0
        };
      assert!(native_balance(&actor) <= target);
      fund_native_via_call(ALICE, actor_id, target - native_balance(&actor));
      assert_ok!(Actors::manual_trigger(
        RuntimeOrigin::signed(ALICE),
        actor_id
      ));
      let before = Actors::active_actor_state(actor_id).unwrap();
      let pool_before = crate::AssetConversion::get_reserves(pair.0, pair.1).unwrap();
      let lp_issuance = Assets::total_supply(lp);
      let owner_reserved = Balances::reserved_balance(&ALICE);
      let sink = <Runtime as pallet_deos_actors::Config>::FeeSink::get();
      let sink_before = native_balance(&sink);
      advance_idle_block();
      let root = polkadot_sdk::sp_io::storage::root(crate::VERSION.state_version());
      let simulated = Actors::simulate_current_contract(
        actor_id,
        ActorType::User,
        Mutability::Mutable,
        before.contract.clone(),
        SimulationMode::FreshCurrentPlan,
        pallet_deos_actors::SimulationBudget {
          actor_control: Weight::from_parts(u64::MAX / 2, u64::MAX / 2),
          shared_economic: Weight::from_parts(u64::MAX / 2, u64::MAX / 2),
        },
      )
      .unwrap();
      if provider_backed {
        assert_eq!(simulated.steps[0].outcome, StepOutcome::Executed);
      } else {
        assert_eq!(
          simulated.steps[0].outcome,
          StepOutcome::Failed(pallet_deos_actors::TaskFailure::permanent(
            DispatchError::Token(polkadot_sdk::sp_runtime::TokenError::FundsUnavailable)
          ))
        );
      }
      assert_eq!(
        polkadot_sdk::sp_io::storage::root(crate::VERSION.state_version()),
        root
      );
      run_current_idle(Weight::MAX);
      let state = Actors::active_actor_state(actor_id).unwrap();
      assert_eq!(state.identity.cycle_nonce, 1);
      assert!(!state.hot.pending_signal);
      assert_eq!(TmctolAssetOps::balance(&actor, AssetKind::Native), floor);
      assert_eq!(native_balance(&sink), sink_before + pipeline + action);
      if provider_backed {
        assert_eq!(System::account(&actor).consumers, 2);
        assert_eq!(Assets::balance(lp, &actor), 1);
        assert_eq!(Assets::total_supply(lp), lp_issuance - amount);
        for asset in assets {
          assert!(Assets::balance(asset, &actor) > 0);
        }
        assert_eq!(Balances::reserved_balance(&ALICE), owner_reserved);
      } else {
        assert_eq!(System::account(&actor).consumers, 0);
        assert_eq!(Assets::balance(lp, &actor), amount + 1);
        assert_eq!(Assets::total_supply(lp), lp_issuance);
        for asset in assets {
          assert_eq!(Assets::balance(asset, &actor), 0);
        }
        assert_eq!(
          crate::AssetConversion::get_reserves(pair.0, pair.1).unwrap(),
          pool_before
        );
        assert_eq!(Balances::reserved_balance(&ALICE), owner_reserved);
        run_next_current_idle(Weight::MAX);
        assert_eq!(Actors::active_actor_state(actor_id), Some(state));
        assert_eq!(native_balance(&sink), sink_before + pipeline + action);
      }
    });
  }
}

fn first_nonsufficient_unstake_actor(
  actor_type: ActorType,
) -> (ActorId, AccountId, u32, u32, Balance) {
  let asset = 901_211;
  let amount = 1_000_000;
  assert_ok!(Assets::force_create(
    RuntimeOrigin::root(),
    asset,
    ALICE.into(),
    false,
    1
  ));
  assert_ok!(Staking::register_staking_asset(
    RuntimeOrigin::root(),
    asset
  ));
  let pool = Staking::pool_account_for(asset);
  assert_ok!(Balances::transfer_allow_death(
    RuntimeOrigin::signed(ALICE),
    pool.into(),
    crate::EXISTENTIAL_DEPOSIT
  ));
  let steps = BoundedVec::try_from(vec![make_step(Task::Unstake {
    asset: AssetKind::Local(asset),
    shares: AmountResolution::Fixed(amount),
  })])
  .unwrap();
  let actor_id = match actor_type {
    ActorType::User => create_user(ALICE, manual_schedule(), None, steps),
    ActorType::System => create_system(ALICE, manual_schedule(), None, steps),
  };
  let actor = actor_account(actor_id);
  assert_ok!(mint_tokens(asset, &ALICE, &actor, amount + 1));
  assert_ok!(Staking::stake(
    RuntimeOrigin::signed(actor.clone()),
    asset,
    amount
  ));
  assert_ok!(Assets::burn(
    RuntimeOrigin::signed(ALICE),
    asset,
    actor.clone().into(),
    1
  ));
  let receipt = Staking::staked_asset_id_for_queries(asset).unwrap();
  assert_eq!(Assets::balance(receipt, &actor), amount);
  assert_eq!(Assets::balance(asset, &actor), 0);
  assert_eq!(System::account(&actor).consumers, 0);
  assert_eq!(System::account(&actor).providers, 1);
  (actor_id, actor, asset, receipt, amount)
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn actor_unstake_first_nonsufficient_output_preserves_paid_user_action_capacity() {
  for provider_backed in [false, true] {
    seeded_test_ext().execute_with(|| {
      System::set_block_number(1);
      let (actor_id, actor, asset, receipt, amount) =
        first_nonsufficient_unstake_actor(ActorType::User);
      let quote = Actors::actor_cost_quote(actor_id).unwrap();
      let trigger = quote.prospective_trigger_fee.unwrap().fee;
      let pipeline = quote.prospective_pipeline_fee.unwrap().total_fee;
      let action = quote.maximum_next_action_fee.maximum_effect_fee;
      assert_eq!(
        action,
        <crate::WeightToFee as WeightToFee>::weight_to_fee(
          &crate::weights::pallet_deos_actors::SubstrateWeight::<Runtime>::task_unstake()
        )
      );
      let floor = <Runtime as pallet_deos_actors::Config>::MinUserBalance::get();
      let target = floor
        + trigger
        + pipeline
        + action
        + if provider_backed {
          crate::EXISTENTIAL_DEPOSIT
        } else {
          0
        };
      assert!(native_balance(&actor) <= target);
      fund_native_via_call(ALICE, actor_id, target - native_balance(&actor));
      assert_ok!(Actors::manual_trigger(
        RuntimeOrigin::signed(ALICE),
        actor_id
      ));
      let before = Actors::active_actor_state(actor_id).unwrap();
      let custody = native_balance(&actor);
      let sink = <Runtime as pallet_deos_actors::Config>::FeeSink::get();
      let sink_before = native_balance(&sink);
      advance_idle_block();
      let root = polkadot_sdk::sp_io::storage::root(crate::VERSION.state_version());
      let simulated = Actors::simulate_current_contract(
        actor_id,
        ActorType::User,
        Mutability::Mutable,
        before.contract.clone(),
        SimulationMode::FreshCurrentPlan,
        pallet_deos_actors::SimulationBudget {
          actor_control: Weight::from_parts(u64::MAX / 2, u64::MAX / 2),
          shared_economic: Weight::from_parts(u64::MAX / 2, u64::MAX / 2),
        },
      );
      if provider_backed {
        assert_eq!(simulated.unwrap().steps[0].outcome, StepOutcome::Executed);
      } else {
        assert_eq!(
          simulated.unwrap().steps[0].outcome,
          StepOutcome::Failed(pallet_deos_actors::TaskFailure::permanent(
            DispatchError::Token(polkadot_sdk::sp_runtime::TokenError::FundsUnavailable)
          ))
        );
      }
      assert_eq!(
        polkadot_sdk::sp_io::storage::root(crate::VERSION.state_version()),
        root
      );
      run_current_idle(Weight::MAX);
      if provider_backed {
        assert_eq!(
          Actors::active_actor_state(actor_id)
            .unwrap()
            .identity
            .cycle_nonce,
          1
        );
        assert_eq!(Assets::balance(receipt, &actor), 0);
        assert_eq!(Assets::balance(asset, &actor), amount);
        assert_eq!(System::account(&actor).consumers, 1);
        assert_eq!(TmctolAssetOps::balance(&actor, AssetKind::Native), floor);
        assert_eq!(native_balance(&sink), sink_before + pipeline + action);
      } else {
        let state = Actors::active_actor_state(actor_id).unwrap();
        assert_eq!(state.identity.cycle_nonce, 1);
        assert!(!state.hot.pending_signal);
        assert_eq!(Assets::balance(receipt, &actor), amount);
        assert_eq!(Assets::balance(asset, &actor), 0);
        assert_eq!(System::account(&actor).consumers, 0);
        assert_eq!(native_balance(&actor), custody - pipeline - action);
        assert_eq!(TmctolAssetOps::balance(&actor, AssetKind::Native), floor);
        assert_eq!(native_balance(&sink), sink_before + pipeline + action);
        run_next_current_idle(Weight::MAX);
        assert_eq!(Actors::active_actor_state(actor_id), Some(state));
        assert_eq!(native_balance(&sink), sink_before + pipeline + action);
      }
    });
  }
}

#[test]
fn system_unstake_first_nonsufficient_output_does_not_impose_a_user_fee_floor() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let (actor_id, actor, asset, receipt, amount) =
      first_nonsufficient_unstake_actor(ActorType::System);
    let sink = <Runtime as pallet_deos_actors::Config>::FeeSink::get();
    let sink_before = native_balance(&sink);
    fund_native(actor_id, crate::EXISTENTIAL_DEPOSIT);
    assert_ok!(Actors::manual_trigger(RuntimeOrigin::root(), actor_id));
    run_next_current_idle(Weight::MAX);
    assert_eq!(
      Actors::active_actor_state(actor_id)
        .unwrap()
        .identity
        .cycle_nonce,
      1
    );
    assert_eq!(Assets::balance(receipt, &actor), 0);
    assert_eq!(Assets::balance(asset, &actor), amount);
    assert_eq!(System::account(&actor).consumers, 1);
    assert!(
      native_balance(&actor) < <Runtime as pallet_deos_actors::Config>::MinUserBalance::get()
    );
    assert_eq!(native_balance(&sink), sink_before);
  });
}

#[test]
fn exact_out_nonzero_tolerance_requires_capacity_for_adjusted_bound() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    assert_ok!(super::common::setup_deos_router_infrastructure());
    let target_out = crate::EXISTENTIAL_DEPOSIT;
    let required_in = crate::DeosRouter::quote_exact_out(
      ALICE,
      AssetKind::Native,
      AssetKind::Local(ASSET_A),
      target_out,
    )
    .expect("native exact-output route is quotable")
    .amount_in;
    let balance_before = native_balance(&ALICE);
    assert_eq!(
      crate::configs::actor_config::TmctolDexOps::swap_exact_out(
        ExecutionContext::new(&ALICE, ActorType::User),
        AssetKind::Native,
        AssetKind::Local(ASSET_A),
        target_out,
        required_in,
        Perbill::from_percent(1),
      ),
      Err(pallet_deos_actors::TaskFailure::temporary(
        DispatchError::Other("ExactOutInputCapacityExceeded",)
      ))
    );
    assert_eq!(native_balance(&ALICE), balance_before);
  });
}

#[test]
fn exact_out_execution_is_bounded_by_the_tolerance_cap_not_the_preservable_balance() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    assert_ok!(super::common::setup_deos_router_infrastructure());
    let target_out = crate::EXISTENTIAL_DEPOSIT;
    let required_in = crate::DeosRouter::quote_exact_out(
      ALICE,
      AssetKind::Native,
      AssetKind::Local(ASSET_A),
      target_out,
    )
    .expect("native exact-output route is quotable")
    .amount_in;
    // The tolerance-bound cap is required_in + ceil(1% * required_in). The supplied
    // preservable cap is larger than that, so the execution must be bounded by the
    // tolerance cap, not the preservable balance.
    let tolerance_cap = required_in + (required_in * 10_000_000 / 1_000_000_000) + 1;
    let preservable = tolerance_cap.saturating_mul(2);
    assert_ok!(crate::configs::actor_config::TmctolDexOps::swap_exact_out(
      ExecutionContext::new(&ALICE, ActorType::User),
      AssetKind::Native,
      AssetKind::Local(ASSET_A),
      target_out,
      preservable,
      Perbill::from_percent(1),
    ));
  });
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn user_exact_out_zero_tolerance_preserves_floor_and_later_step_fees() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    assert_ok!(super::common::setup_deos_router_infrastructure());
    let target_out = crate::EXISTENTIAL_DEPOSIT;
    let steps = BoundedVec::try_from(vec![
      make_step(Task::SwapOut {
        asset_out: AssetKind::Local(ASSET_A),
        amount_out: AmountResolution::Fixed(target_out),
        asset_in: AssetKind::Native,
        input_limit: InputLimit::Absolute(100_000_000_000_000),
        slippage_tolerance: Perbill::zero(),
      }),
      make_step(Task::Stake {
        asset: AssetKind::Local(999),
        amount: AmountResolution::Percent(Perbill::from_percent(50)),
      }),
    ])
    .expect("steps fits");
    let actor_id = create_user(ALICE, manual_schedule(), None, steps);
    let sovereign = actor_account(actor_id);
    let required_in = crate::DeosRouter::quote_exact_out(
      sovereign.clone(),
      AssetKind::Native,
      AssetKind::Local(ASSET_A),
      target_out,
    )
    .expect("native exact-output route is quotable")
    .amount_in;
    let instance = Actors::active_actor_state(actor_id).expect("Actors exists");
    let fee_reserve = Actors::attempt_fee_envelope(
      instance.identity.actor_class.actor_type(),
      &instance.contract.steps,
      0,
    )
    .expect("admitted plan has a checked fee envelope")
    .total;
    let min_user_balance = <Runtime as pallet_deos_actors::Config>::MinUserBalance::get();
    fund_native(
      actor_id,
      required_in
        .saturating_add(fee_reserve)
        .saturating_add(min_user_balance),
    );
    assert_ok!(Actors::manual_trigger(
      RuntimeOrigin::signed(ALICE),
      actor_id
    ));
    run_idle(Weight::MAX);
    assert!(has_actor_event(|event| {
      matches!(
        event,
        Event::SwapExecuted { actor_id: id, amount_in, amount_out, .. }
          if *id == actor_id && *amount_in == required_in && *amount_out == target_out
      )
    }));
    assert!(has_actor_event(|event| {
      matches!(
        event,
        Event::CycleSummary {
          actor_id: id,
          outcomes: OutcomeTotals { executed_steps: 1, skipped_resolution: 1, failed_steps: 0, .. },
          ..
        } if *id == actor_id
      )
    }));
    assert!(native_balance(&sovereign) >= min_user_balance);
  });
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn swap_out_rounding_boundary_uses_minimal_input_for_target_output() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    assert_ok!(super::common::setup_deos_router_infrastructure());
    let target_out = crate::EXISTENTIAL_DEPOSIT;
    let steps = BoundedVec::try_from(vec![make_step(Task::SwapOut {
      asset_out: AssetKind::Local(ASSET_A),
      amount_out: AmountResolution::Fixed(target_out),
      asset_in: AssetKind::Native,
      input_limit: InputLimit::Absolute(100_000_000_000_000),
      slippage_tolerance: Perbill::zero(),
    })])
    .expect("steps fits");
    let actor_id = create_user(ALICE, manual_schedule(), None, steps);
    let sovereign = actor_account(actor_id);
    fund_native(actor_id, 100_000_000_000_000);
    let out_before = Assets::balance(ASSET_A, sovereign.clone());
    let effective_quote = |gross_in: u128| -> Option<u128> {
      if gross_in == 0 {
        return None;
      }
      let fee = if crate::DeosRouter::is_fee_exempt(&sovereign) {
        0
      } else {
        crate::DeosRouter::calculate_router_fee(gross_in)
      };
      let net_in = gross_in.saturating_sub(fee);
      if net_in == 0 {
        return None;
      }
      AssetConversionAdapter::quote_single_pool_exact_input(
        AssetKind::Native,
        AssetKind::Local(ASSET_A),
        net_in,
        true,
      )
    };
    let mut high = 1u128;
    let mut found = false;
    for _ in 0..128 {
      match effective_quote(high) {
        Some(quoted) if quoted >= target_out => {
          found = true;
          break;
        }
        _ => {
          high = high.checked_mul(2).expect("search overflow");
        }
      }
    }
    assert!(found, "target output must be quotable in seeded pool");
    let mut low = 1u128;
    while low < high {
      let mid = low.saturating_add(high.saturating_sub(low) / 2);
      match effective_quote(mid) {
        Some(quoted) if quoted >= target_out => {
          high = mid;
        }
        _ => {
          low = mid.saturating_add(1);
        }
      }
    }
    let expected_required_in = high;
    if expected_required_in > 1 {
      let prev_quote = effective_quote(expected_required_in.saturating_sub(1)).unwrap_or_default();
      assert!(
        prev_quote < target_out,
        "selected input must be minimal at rounding boundary"
      );
    }
    assert_ok!(Actors::manual_trigger(
      RuntimeOrigin::signed(ALICE),
      actor_id
    ));
    run_idle(Weight::MAX);
    let events = actor_events();
    let (amount_in, amount_out) = events
      .iter()
      .find_map(|event| match event {
        Event::SwapExecuted {
          actor_id: id,
          asset_in,
          asset_out,
          amount_in,
          amount_out,
          ..
        } if *id == actor_id
          && *asset_in == AssetKind::Native
          && *asset_out == AssetKind::Local(ASSET_A) =>
        {
          Some((*amount_in, *amount_out))
        }
        _ => None,
      })
      .unwrap_or_else(|| panic!("SwapExecuted must be emitted, events={events:?}"));
    assert_eq!(amount_out, target_out);
    assert_eq!(amount_in, expected_required_in);
    let out_after = Assets::balance(ASSET_A, sovereign.clone());
    assert!(out_after >= out_before.saturating_add(target_out));
  });
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn swap_exact_out_liquidity_boundary_fails_without_partial_execution() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    assert_ok!(super::common::setup_deos_router_infrastructure());
    let impossible_out = super::common::LIQUIDITY_AMOUNT;
    let steps = BoundedVec::try_from(vec![make_step(Task::SwapOut {
      asset_out: AssetKind::Local(ASSET_A),
      amount_out: AmountResolution::Fixed(impossible_out),
      asset_in: AssetKind::Native,
      input_limit: InputLimit::Absolute(100_000_000_000_000),
      slippage_tolerance: Perbill::zero(),
    })])
    .expect("steps fits");
    let actor_id = create_user(ALICE, manual_schedule(), None, steps);
    fund_native(actor_id, 100_000_000_000_000);
    assert_ok!(Actors::manual_trigger(
      RuntimeOrigin::signed(ALICE),
      actor_id
    ));
    run_idle(Weight::MAX);
    assert!(has_actor_event(|event| {
      matches!(
        event,
        Event::StepFailed {
          actor_id: id,
          step_index: 0,
          ..
        } if *id == actor_id
      )
    }));
    assert!(!has_actor_event(|event| {
      matches!(event, Event::SwapExecuted { actor_id: id, .. } if *id == actor_id)
    }));
    assert!(has_actor_event(|event| {
      matches!(
        event,
        Event::CycleSummary {
          actor_id: id,
          outcomes: OutcomeTotals { executed_steps: 0, failed_steps: 1, .. },
          ..
        } if *id == actor_id
      )
    }));
  });
}

#[test]
fn swap_out_fails_when_required_input_exceeds_actor_balance() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    assert_ok!(super::common::setup_deos_router_infrastructure());
    let target_out = crate::EXISTENTIAL_DEPOSIT;
    let steps = BoundedVec::try_from(vec![make_step(Task::SwapOut {
      asset_out: AssetKind::Local(ASSET_A),
      amount_out: AmountResolution::Fixed(target_out),
      asset_in: AssetKind::Native,
      input_limit: InputLimit::Absolute(100_000_000_000_000),
      slippage_tolerance: Perbill::zero(),
    })])
    .expect("steps fits");
    let actor_id = create_system(ALICE, manual_schedule(), None, steps);
    let sovereign = actor_account(actor_id);
    let quote_output = |amount_in: u128| -> Option<u128> {
      if amount_in == 0 {
        return None;
      }
      let fee = if crate::DeosRouter::is_fee_exempt(&sovereign) {
        0
      } else {
        crate::DeosRouter::calculate_router_fee(amount_in)
      };
      let net_in = amount_in.saturating_sub(fee);
      if net_in == 0 {
        return None;
      }
      AssetConversionAdapter::quote_single_pool_exact_input(
        AssetKind::Native,
        AssetKind::Local(ASSET_A),
        net_in,
        true,
      )
    };
    let mut high = 1u128;
    let mut found = false;
    for _ in 0..128 {
      match quote_output(high) {
        Some(quoted) if quoted >= target_out => {
          found = true;
          break;
        }
        _ => {
          high = high.checked_mul(2).expect("search overflow");
        }
      }
    }
    assert!(found, "target output must be quotable in seeded pool");
    let mut low = 1u128;
    while low < high {
      let mid = low.saturating_add(high.saturating_sub(low) / 2);
      match quote_output(mid) {
        Some(quoted) if quoted >= target_out => {
          high = mid;
        }
        _ => {
          low = mid.saturating_add(1);
        }
      }
    }
    let required_in = high;
    fund_native(actor_id, required_in.saturating_sub(1));
    assert_ok!(Actors::manual_trigger(
      RuntimeOrigin::signed(ALICE),
      actor_id
    ));
    run_idle(Weight::MAX);
    assert!(has_actor_event(|event| {
      matches!(
        event,
        Event::StepFailed {
          actor_id: id,
          step_index: 0,
          ..
        } if *id == actor_id
      )
    }));
    assert!(!has_actor_event(|event| {
      matches!(event, Event::SwapExecuted { actor_id: id, .. } if *id == actor_id)
    }));
    assert!(has_actor_event(|event| {
      matches!(
        event,
        Event::CycleSummary {
          actor_id: id,
          outcomes: OutcomeTotals { executed_steps: 0, failed_steps: 1, .. },
          ..
        } if *id == actor_id
      )
    }));
  });
}

#[test]
fn dex_exact_out_adapter_retries_unfunded_input_with_explicit_error() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    assert_ok!(super::common::setup_deos_router_infrastructure());
    let unfunded = crate::AccountId::new([99u8; 32]);
    let result = <crate::configs::actor_config::TmctolDexOps as DexOps<
      crate::AccountId,
      AssetKind,
      u128,
    >>::swap_exact_out(
      ExecutionContext::new(&unfunded, ActorType::User),
      AssetKind::Native,
      AssetKind::Local(ASSET_A),
      crate::EXISTENTIAL_DEPOSIT,
      crate::EXISTENTIAL_DEPOSIT.saturating_mul(100),
      Perbill::zero(),
    );
    assert_eq!(
      result,
      Err(pallet_deos_actors::TaskFailure::temporary(
        pallet_deos_router::Error::<Runtime>::InsufficientInputBalance
      ))
    );
  });
}

#[test]
fn remove_liquidity_failure_classifier_is_explicit_and_typed() {
  use crate::pallet_asset_conversion::Error as AssetConversionError;
  use pallet_deos_actors::RetryClass;

  for error in [
    AssetConversionError::<Runtime>::AssetOneWithdrawalDidNotMeetMinimum,
    AssetConversionError::<Runtime>::AssetTwoWithdrawalDidNotMeetMinimum,
  ] {
    assert_eq!(
      classify_remove_liquidity_failure(error.into()).retry,
      RetryClass::Temporary
    );
  }
  for error in [
    AssetConversionError::<Runtime>::InvalidAssetPair,
    AssetConversionError::<Runtime>::PoolNotFound,
    AssetConversionError::<Runtime>::ZeroLiquidity,
  ] {
    assert_eq!(
      classify_remove_liquidity_failure(error.into()).retry,
      RetryClass::Permanent
    );
  }
}

#[test]
fn remove_liquidity_post_delta_guard_rejects_each_adversarial_mismatch() {
  assert_ok!(validate_remove_liquidity_output(10, 20, 10, 20));
  for result in [
    validate_remove_liquidity_output(9, 20, 10, 20),
    validate_remove_liquidity_output(10, 19, 10, 20),
  ] {
    assert_eq!(
      result,
      Err(pallet_deos_actors::TaskFailure::temporary(
        DispatchError::Other("MinimumLiquidityOutputNotMet")
      ))
    );
  }
}

#[test]
fn remove_liquidity_passes_each_minimum_to_asset_conversion_before_mutation() {
  seeded_test_ext().execute_with(|| {
    assert_ok!(super::common::setup_deos_router_infrastructure());
    let pair = (AssetKind::Native, AssetKind::Local(ASSET_A));
    let lp_asset = super::common::get_pool_lp_asset(AssetKind::Native, AssetKind::Local(ASSET_A));
    let AssetKind::Local(lp_id) = lp_asset else {
      panic!("pool LP asset must be local");
    };
    let lp_before = Assets::balance(lp_id, &ALICE);
    let native_before = Balances::free_balance(&ALICE);
    let asset_before = Assets::balance(ASSET_A, &ALICE);
    let events_before = System::event_count();
    assert!(lp_before > 1);

    for (min_amount_a, min_amount_b) in [(u128::MAX, 1), (1, u128::MAX)] {
      let failure = TmctolLiquidityOps::remove_liquidity(
        &ALICE,
        lp_asset,
        pair.0,
        pair.1,
        lp_before / 2,
        min_amount_a,
        min_amount_b,
      )
      .expect_err("downstream authored minimum must reject before mutation");
      assert_eq!(failure.retry, RetryClass::Temporary);
      assert_eq!(Assets::balance(lp_id, &ALICE), lp_before);
      assert_eq!(Balances::free_balance(&ALICE), native_before);
      assert_eq!(Assets::balance(ASSET_A, &ALICE), asset_before);
      assert_eq!(System::event_count(), events_before);
    }
  });
}

#[test]
fn remove_liquidity_minimum_failure_preserves_each_error_policy_path() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    assert_ok!(super::common::setup_deos_router_infrastructure());
    let pair = (AssetKind::Native, AssetKind::Local(ASSET_A));
    let lp_asset = super::common::get_pool_lp_asset(AssetKind::Native, AssetKind::Local(ASSET_A));
    let AssetKind::Local(lp_id) = lp_asset else {
      panic!("pool LP asset must be local");
    };
    let lp_amount = Assets::minimum_balance(lp_id).max(10);

    for policy in [
      StepErrorPolicy::AbortCycle,
      StepErrorPolicy::ContinueNextStep,
      StepErrorPolicy::RetryLater { max_attempts: 3 },
    ] {
      let plan = alloc::vec![
        pallet_deos_actors::Step {
          precondition: None,
          task: Task::RemoveLiquidity {
            lp_asset,
            asset_a: pair.0,
            asset_b: pair.1,
            lp_amount: AmountResolution::Fixed(lp_amount),
            min_amount_a: Balance::MAX,
            min_amount_b: Balance::MAX,
          },
          on_error: policy,
        },
        pallet_deos_actors::Step {
          precondition: None,
          task: Task::StopCycle,
          on_error: StepErrorPolicy::AbortCycle,
        },
      ]
      .try_into()
      .expect("two-step plan fits");
      let actor_id = create_system(ALICE, manual_schedule(), None, plan);
      let actor = actor_account(actor_id);
      fund_native(actor_id, crate::EXISTENTIAL_DEPOSIT.saturating_mul(2));
      assert_ok!(<Assets as FungiblesMutate<AccountId>>::mint_into(
        lp_id,
        &actor,
        lp_amount.saturating_mul(2)
      ));
      let lp_before = Assets::balance(lp_id, &actor);
      let native_before = Balances::free_balance(&actor);
      System::reset_events();

      assert_ok!(Actors::manual_trigger(
        RuntimeOrigin::signed(ALICE),
        actor_id
      ));
      run_next_idle(Weight::MAX);

      assert_eq!(Assets::balance(lp_id, &actor), lp_before);
      assert!(!has_actor_event(|event| matches!(
        event,
        Event::LiquidityRemoved { actor_id: id, .. } if *id == actor_id
      )));
      assert!(
        has_actor_event(|event| matches!(
          event,
          Event::StepFailed { actor_id: id, .. } if *id == actor_id
        )),
        "minimum failure must emit StepFailed: {:?}",
        System::events()
      );
      match policy {
        StepErrorPolicy::AbortCycle => {
          assert_eq!(Balances::free_balance(&actor), native_before);
          assert!(!has_actor_event(|event| matches!(
            event,
            Event::CycleStopped { actor_id: id, .. } if *id == actor_id
          )));
          assert!(Actors::actor_run_state(actor_id).is_none());
        }
        StepErrorPolicy::ContinueNextStep => {
          assert_eq!(Balances::free_balance(&actor), native_before);
          assert!(has_actor_event(|event| matches!(
            event,
            Event::CycleStopped { actor_id: id, step_index: 1, .. } if *id == actor_id
          )));
          assert!(Actors::actor_run_state(actor_id).is_none());
        }
        StepErrorPolicy::RetryLater { .. } => {
          assert_eq!(Balances::free_balance(&actor), native_before);
          assert!(!has_actor_event(|event| matches!(
            event,
            Event::CycleStopped { actor_id: id, .. } if *id == actor_id
          )));
          let continuation =
            Actors::actor_run_state(actor_id).expect("temporary minimum failure suspends");
          assert_eq!(continuation.cursor, 0);
          assert_eq!(continuation.unsuccessful_attempts_at_cursor, 1);
        }
      }
    }
  });
}

#[test]
fn router_failure_classifier_is_exhaustive_and_typed() {
  use pallet_deos_actors::RetryClass;
  use pallet_deos_router::Error as RouterError;

  for error in [
    RouterError::<Runtime>::SlippageExceeded,
    RouterError::<Runtime>::PriceDeviationExceeded,
    RouterError::<Runtime>::NoRouteFound,
    RouterError::<Runtime>::InsufficientLiquidity,
    RouterError::<Runtime>::InvalidOracleData,
    RouterError::<Runtime>::InsufficientInputBalance,
  ] {
    assert_eq!(classify_router_failure(error).retry, RetryClass::Temporary);
  }

  let temporary_adapter =
    pallet_deos_router::ExecutionError::<Runtime>::from(pallet_deos_router::AdapterFailure::new(
      DispatchError::Other("PublicationCapacity"),
      pallet_deos_router::RouterFailureClass::PublicationRejected,
      pallet_deos_router::RetryDisposition::RetryLater,
    ));
  assert_eq!(
    classify_router_execution_failure(temporary_adapter).retry,
    RetryClass::Temporary,
  );
  let unknown_adapter = pallet_deos_router::ExecutionError::<Runtime>::from(
    pallet_deos_router::AdapterFailure::unknown(DispatchError::Other("UnknownAdapterFailure")),
  );
  assert_eq!(
    classify_router_execution_failure(unknown_adapter).retry,
    RetryClass::Permanent,
  );

  for error in [
    RouterError::<Runtime>::IdenticalAssets,
    RouterError::<Runtime>::ZeroAmount,
    RouterError::<Runtime>::AmountTooLow,
    RouterError::<Runtime>::DeadlinePassed,
    RouterError::<Runtime>::FeeRoutingFailed,
    RouterError::<Runtime>::RouterFeeTooHigh,
    RouterError::<Runtime>::LpTokenPairCollision,
    RouterError::<Runtime>::LpPairCapacityExceeded,
    RouterError::<Runtime>::InvalidPoolPair,
    RouterError::<Runtime>::PreparedRouteMismatch,
  ] {
    assert_eq!(classify_router_failure(error).retry, RetryClass::Permanent);
  }
}

#[test]
fn market_execution_classifier_uses_the_concrete_cause() {
  use pallet_deos_actors::RetryClass as ActorRetryClass;
  use pallet_deos_router::{RetryDisposition as RouterRetryClass, RouterFailureClass};

  let recoverable = market_execution_failure(
    polkadot_sdk::pallet_asset_conversion::Error::<Runtime>::PoolEmpty.into(),
  );
  assert_eq!(
    recoverable.failure_class(),
    RouterFailureClass::LiquidityUnavailable
  );
  assert_eq!(
    recoverable.retry_disposition(),
    RouterRetryClass::RetryLater
  );
  assert_eq!(
    classify_router_execution_failure(recoverable.into()).retry,
    ActorRetryClass::Temporary
  );

  for error in [
    polkadot_sdk::pallet_asset_conversion::Error::<Runtime>::InvalidPath,
    polkadot_sdk::pallet_asset_conversion::Error::<Runtime>::InvalidAssetPair,
    polkadot_sdk::pallet_asset_conversion::Error::<Runtime>::PoolNotFound,
  ] {
    let permanent = market_execution_failure(error.into());
    assert_eq!(
      permanent.failure_class(),
      RouterFailureClass::InvariantViolation
    );
    assert_eq!(permanent.retry_disposition(), RouterRetryClass::Permanent);
    assert_eq!(
      classify_router_execution_failure(permanent.into()).retry,
      ActorRetryClass::Permanent
    );
  }
}

#[test]
fn system_actor_preserves_task_local_swap_amounts_without_fifo_priority() {
  use primitives::ecosystem::{actor_ids, params::PRECISION};

  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    assert_ok!(super::common::setup_deos_router_infrastructure());
    let actor = Actors::sovereign_account_id_system(actor_ids::BLDR_SPLITTER_ACTORS_ID);
    let amount = 200 * PRECISION;
    let _ = <Balances as Currency<AccountId>>::deposit_creating(&actor, amount.saturating_mul(2));
    let quote = crate::DeosRouter::quote_exact_input(
      actor.clone(),
      AssetKind::Native,
      AssetKind::Local(ASSET_A),
      amount,
    )
    .expect("large System quote exists");
    let reference = quote
      .amount_out
      .saturating_mul(PRECISION)
      .saturating_div(quote.amount_after_fee);
    publish_deos_router_observation(AssetKind::Native, AssetKind::Local(ASSET_A), reference);
    let before = native_balance(&actor);
    assert_ok!(crate::configs::actor_config::TmctolDexOps::swap_exact_in(
      ExecutionContext::new(&actor, ActorType::System),
      AssetKind::Native,
      AssetKind::Local(ASSET_A),
      amount,
      Perbill::one(),
    ));
    assert_eq!(before.saturating_sub(native_balance(&actor)), amount);
  });
}

#[test]
fn typed_system_swap_uses_stricter_reference_deviation_than_user_swap() {
  use primitives::ecosystem::{actor_ids, params::PRECISION};

  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    assert_ok!(super::common::setup_deos_router_infrastructure());
    let actor = Actors::sovereign_account_id_system(actor_ids::BLDR_SPLITTER_ACTORS_ID);
    let amount = 10 * PRECISION;
    let _ = <Balances as Currency<AccountId>>::deposit_creating(&actor, amount.saturating_mul(2));
    publish_deos_router_observation(
      AssetKind::Native,
      AssetKind::Local(ASSET_A),
      PRECISION.saturating_mul(110).saturating_div(100),
    );
    let actor_before = native_balance(&actor);
    assert_eq!(
      crate::configs::actor_config::TmctolDexOps::swap_exact_in(
        ExecutionContext::new(&actor, ActorType::System),
        AssetKind::Native,
        AssetKind::Local(ASSET_A),
        amount,
        Perbill::one(),
      ),
      Err(pallet_deos_actors::TaskFailure::temporary(
        DispatchError::Other("SystemPriceDeviationExceeded")
      ))
    );
    assert_eq!(native_balance(&actor), actor_before);

    assert_ok!(crate::configs::actor_config::TmctolDexOps::swap_exact_in(
      ExecutionContext::new(&ALICE, ActorType::User),
      AssetKind::Native,
      AssetKind::Local(ASSET_A),
      amount,
      Perbill::one(),
    ));
  });
}

#[test]
fn missing_or_uninitialized_pool_feed_does_not_block_a_valid_user_swap() {
  use primitives::ecosystem::params::PRECISION;

  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    assert_ok!(super::common::setup_deos_router_infrastructure());
    let asset_in = AssetKind::Native;
    let asset_out = AssetKind::Local(ASSET_A);
    let feed = crate::configs::oracle_config::deos_router_pool_feed(asset_in, asset_out);
    assert_eq!(
      Oracle::observation_state(feed, 1).expect("maximum age is valid"),
      pallet_oracle::ObservationState::Uninitialized
    );
    assert_ok!(TmctolDexOps::swap_exact_in(
      ExecutionContext::new(&ALICE, ActorType::User),
      asset_in,
      asset_out,
      10 * PRECISION,
      Perbill::one(),
    ));

    pallet_oracle::Feeds::<Runtime>::remove(feed);
    assert_eq!(
      Oracle::observation_state(feed, 1).expect("maximum age is valid"),
      pallet_oracle::ObservationState::Unavailable
    );
    assert_ok!(TmctolDexOps::swap_exact_in(
      ExecutionContext::new(&ALICE, ActorType::User),
      asset_in,
      asset_out,
      10 * PRECISION,
      Perbill::one(),
    ));
  });
}

fn publish_deos_router_observation(asset_in: AssetKind, asset_out: AssetKind, value: Balance) {
  crate::configs::oracle_config::ensure_deos_router_pool_feeds(asset_in, asset_out)
    .expect("test pair feed admission succeeds");
  Oracle::publish(
    RuntimeOrigin::signed(deos_router_account()),
    crate::configs::oracle_config::deos_router_pool_feed(asset_in, asset_out),
    value,
  )
  .expect("DEOS Router producer publishes the observation");
}

#[test]
fn system_reference_guard_enforces_freshness_boundary_and_reserve_fallback() {
  seeded_test_ext().execute_with(|| {
    use crate::configs::actor_config::ActorMaxSystemReferenceAgeBlocks;
    use primitives::ecosystem::params::PRECISION;

    let asset_in = AssetKind::Native;
    let asset_out = AssetKind::Local(999_999);
    let max_age = ActorMaxSystemReferenceAgeBlocks::get();
    System::set_block_number(1);
    publish_deos_router_observation(asset_in, asset_out, PRECISION);
    System::set_block_number(max_age.saturating_add(1));
    assert_ok!(TmctolDexOps::ensure_system_reference_price(
      &ExecutionContext::new(&ALICE, ActorType::System),
      asset_in,
      asset_out,
      PRECISION,
      PRECISION,
    ));

    System::set_block_number(max_age.saturating_add(2));
    assert_eq!(
      TmctolDexOps::ensure_system_reference_price(
        &ExecutionContext::new(&ALICE, ActorType::System),
        asset_in,
        asset_out,
        PRECISION,
        PRECISION,
      ),
      Err(pallet_deos_actors::TaskFailure::temporary(
        DispatchError::Other("SystemReferencePriceUnavailable")
      ))
    );

    let uninitialized_out = AssetKind::Local(999_998);
    assert_ok!(
      crate::configs::oracle_config::ensure_deos_router_pool_feeds(asset_in, uninitialized_out,)
    );
    assert_eq!(
      TmctolDexOps::ensure_system_reference_price(
        &ExecutionContext::new(&ALICE, ActorType::System),
        asset_in,
        uninitialized_out,
        PRECISION,
        PRECISION,
      ),
      Err(pallet_deos_actors::TaskFailure::temporary(
        DispatchError::Other("SystemReferencePriceUnavailable")
      ))
    );

    assert_ok!(super::common::setup_deos_router_infrastructure());
    let pooled_out = AssetKind::Local(ASSET_A);
    publish_deos_router_observation(asset_in, pooled_out, PRECISION.saturating_mul(10));
    System::set_block_number(
      System::block_number()
        .saturating_add(max_age)
        .saturating_add(1),
    );
    let (reserve_in, reserve_out) =
      crate::AssetConversion::get_reserves(asset_in, pooled_out).expect("pool reserves exist");
    let reserve_reference = primitives::checked_scaled_ratio(reserve_out, reserve_in, PRECISION)
      .expect("reference pool ratio is representable");
    assert_ok!(TmctolDexOps::ensure_system_reference_price(
      &ExecutionContext::new(&ALICE, ActorType::System),
      asset_in,
      pooled_out,
      PRECISION,
      reserve_reference,
    ));
  });
}

#[test]
fn checked_reference_guard_is_exact_at_the_deviation_boundary_and_rejects_above() {
  seeded_test_ext().execute_with(|| {
    use primitives::ecosystem::params::PRECISION;
    let asset_in = AssetKind::Native;
    let asset_out = AssetKind::Local(999_997);
    System::set_block_number(1);
    // Reference price 1.0 (scaled PRECISION).
    publish_deos_router_observation(asset_in, asset_out, PRECISION);
    let max_dev = crate::configs::actor_config::ActorMaxSystemPriceDeviation::get().deconstruct();
    // Exactly at the deviation limit: |exec_out * ref_in - ref_out * exec_in| * ACCURACY
    // == max_dev * ref_out * exec_in passes; one part above fails. With ref price 1.0
    // and exec_in = PRECISION, the exact margin is max_dev * PRECISION / ACCURACY.
    let margin = (max_dev as u128).saturating_mul(PRECISION) / 1_000_000_000u128;
    let exec_in = PRECISION;
    let exec_out = PRECISION.saturating_add(margin);
    assert_ok!(TmctolDexOps::ensure_system_reference_price(
      &ExecutionContext::new(&ALICE, ActorType::System),
      asset_in,
      asset_out,
      exec_in,
      exec_out,
    ));
    let exec_out_above = PRECISION.saturating_add(margin).saturating_add(1);
    assert_eq!(
      TmctolDexOps::ensure_system_reference_price(
        &ExecutionContext::new(&ALICE, ActorType::System),
        asset_in,
        asset_out,
        exec_in,
        exec_out_above,
      ),
      Err(pallet_deos_actors::TaskFailure::temporary(
        DispatchError::Other("SystemPriceDeviationExceeded")
      ))
    );
    // Orientation reversal: a swapped quote (exec_out below reference by the same
    // margin) is rejected symmetrically by the absolute-value cross-multiplication.
    let exec_out_low = PRECISION.saturating_sub(margin).saturating_sub(1);
    assert_eq!(
      TmctolDexOps::ensure_system_reference_price(
        &ExecutionContext::new(&ALICE, ActorType::System),
        asset_in,
        asset_out,
        exec_in,
        exec_out_low,
      ),
      Err(pallet_deos_actors::TaskFailure::temporary(
        DispatchError::Other("SystemPriceDeviationExceeded")
      ))
    );
  });
}

#[test]
fn excessive_system_reference_deviation_suspends_without_fill_and_backs_off() {
  use primitives::ecosystem::{actor_ids, params::PRECISION};

  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    assert_ok!(super::common::setup_deos_router_infrastructure());
    let actor_id = actor_ids::TREASURY_B_ACTORS_ID;
    let actor = Actors::sovereign_account_id_system(actor_id);
    let amount = 10 * PRECISION;
    let _ = <Balances as Currency<AccountId>>::deposit_creating(&actor, amount.saturating_mul(2));
    let plan = BoundedVec::try_from(vec![StepOf::<Runtime> {
      precondition: None,
      task: Task::SwapIn {
        asset_in: AssetKind::Native,
        asset_out: AssetKind::Local(ASSET_A),
        amount_in: AmountResolution::Fixed(amount),
        slippage_tolerance: Perbill::one(),
      },
      on_error: StepErrorPolicy::RetryLater { max_attempts: 3 },
    }])
    .expect("single-step deviation retry plan fits");
    assert_ok!(Actors::activate_actor(
      RuntimeOrigin::root(),
      actor_id,
      ActorContract {
        trigger: Trigger::manual(),
        cooldown_blocks: 0,
        window: None,
        steps: plan,
        on_unfunded: pallet_deos_actors::OnUnfunded::Close,
        close_when: None,
        parked_balance_activation: None,
        funding: FundingSourcePolicy::RuntimePolicy,
        auto_close_at_cycle_nonce: None,
      },
    ));
    publish_deos_router_observation(
      AssetKind::Native,
      AssetKind::Local(ASSET_A),
      PRECISION.saturating_mul(110).saturating_div(100),
    );
    let before = native_balance(&actor);

    assert_ok!(Actors::manual_trigger(RuntimeOrigin::root(), actor_id));
    run_next_current_idle(Weight::MAX);
    let first_usage = Actors::block_resource_state()
      .expect("first retry usage exists")
      .usage();
    // Each attempted Task includes one current invocation receipt; Deadline-only return does not.
    assert_eq!(
      (
        first_usage.actor_control_used(),
        first_usage.actor_effect_used()
      ),
      (
        Weight::from_parts(11_147_296_000, 168_042),
        Weight::from_parts(3_417_634_000, 19_253)
      )
    );
    let continuation = Actors::actor_run_state(actor_id).expect("deviation suspends");
    assert_eq!(continuation.unsuccessful_attempts_at_cursor, 1);
    assert_eq!(continuation.cursor, 0);
    assert_eq!(native_balance(&actor), before);
    let first_retry = Actors::actor_hot(actor_id).expect("actor stays hot");
    assert!(first_retry.queue_ticket.is_none());
    assert!(first_retry.wakeup_pointer.is_none());
    assert_eq!(
      Actors::service_nodes(actor_id)
        .expect("short retry remains in canonical Service")
        .eligible_from,
      2
    );

    System::set_block_number(3);
    Actors::on_initialize(3);
    run_current_idle(Weight::MAX);
    let second_usage = Actors::block_resource_state()
      .expect("long-retry placement usage exists")
      .usage();
    assert_eq!(
      (
        second_usage.actor_control_used(),
        second_usage.actor_effect_used()
      ),
      (
        Weight::from_parts(8_607_468_000, 119_838),
        Weight::from_parts(3_417_634_000, 19_253)
      ),
      "the second failure owns long-Deadline placement rather than another Service turn"
    );
    let continuation = Actors::actor_run_state(actor_id).expect("deviation resuspends");
    assert_eq!(continuation.unsuccessful_attempts_at_cursor, 2);
    assert_eq!(continuation.cursor, 0);
    assert_eq!(native_balance(&actor), before);
    let second_retry = Actors::actor_hot(actor_id).expect("actor stays hot");
    assert!(second_retry.queue_ticket.is_none());
    assert!(second_retry.wakeup_pointer.is_none());
    assert_eq!(
      Actors::deadline_handles(actor_id)
        .expect("long retry resides in canonical Deadline")
        .key,
      WakeupKey::Block(5)
    );
    assert!(has_actor_event(|event| matches!(
      event,
      Event::CycleSuspended {
        actor_id: id,
        reason: pallet_deos_actors::SuspensionReason::Temporary,
        ..
      } if *id == actor_id
    )));

    System::set_block_number(5);
    Actors::on_initialize(5);
    run_current_idle(Weight::MAX);
    let return_usage = Actors::block_resource_state()
      .expect("wakeup return usage exists")
      .usage();
    assert_eq!(
      (
        return_usage.actor_control_used(),
        return_usage.actor_effect_used()
      ),
      (Weight::from_parts(7_059_959_000, 76_070), Weight::zero()),
      "Deadline return is Control-only and cannot execute the retry in the same block"
    );
    System::set_block_number(6);
    Actors::on_initialize(6);
    run_current_idle(Weight::MAX);
    let resumed_usage = Actors::block_resource_state()
      .expect("returned retry service usage exists")
      .usage();
    assert_eq!(
      (
        resumed_usage.actor_control_used(),
        resumed_usage.actor_effect_used()
      ),
      (
        Weight::from_parts(12_388_030_000, 142_066),
        Weight::from_parts(3_417_634_000, 19_253)
      ),
      "returned Service owns the third failed effect separately from Deadline return"
    );
    assert_eq!(native_balance(&actor), before);
    assert!(Actors::actor_run_state(actor_id).is_none());
    assert!(Actors::active_actor_state(actor_id).is_none());
    assert!(Actors::actor_hot(actor_id).is_none());
  });
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn temporary_market_failure_opens_the_single_retry_continuation() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    assert_ok!(super::common::setup_deos_router_infrastructure());
    let plan = BoundedVec::try_from(vec![StepOf::<Runtime> {
      precondition: None,
      task: Task::SwapOut {
        asset_out: AssetKind::Local(ASSET_A),
        amount_out: AmountResolution::Fixed(crate::EXISTENTIAL_DEPOSIT),
        asset_in: AssetKind::Native,
        input_limit: InputLimit::Absolute(1),
        slippage_tolerance: Perbill::zero(),
      },
      on_error: StepErrorPolicy::RetryLater { max_attempts: 3 },
    }])
    .expect("single-step retry plan fits");
    let actor_id = create_user(ALICE, manual_schedule(), None, plan);
    fund_native(actor_id, 1_000_000_000_000_000);
    assert_ok!(Actors::manual_trigger(
      RuntimeOrigin::signed(ALICE),
      actor_id
    ));
    run_idle(Weight::MAX);

    let continuation = Actors::actor_run_state(actor_id).expect("Temporary failure suspends");
    assert_eq!(continuation.cursor, 0);
    assert!(has_actor_event(|event| matches!(
      event,
      Event::CycleSuspended {
        actor_id: id,
        cursor: 0,
        reason: pallet_deos_actors::SuspensionReason::Temporary,
        ..
      } if *id == actor_id
    )));
  });
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn permanent_publication_invariant_terminates_without_cross_system_mutation_or_retry() {
  use primitives::ecosystem::params::PRECISION;

  for exact_output in [false, true] {
    seeded_test_ext().execute_with(|| {
      System::set_block_number(1);
      assert_ok!(super::common::setup_deos_router_infrastructure());
      for block in 2..=19 {
        System::set_block_number(block);
        Actors::on_initialize(block);
        run_idle(Weight::MAX);
      }
      let asset_in = AssetKind::Native;
      let asset_out = AssetKind::Local(ASSET_A);
      let feed = crate::configs::oracle_config::deos_router_pool_feed(asset_in, asset_out);
      pallet_oracle::Feeds::<Runtime>::mutate(feed, |maybe| {
        maybe.as_mut().expect("pool feed is registered").producer = ALICE;
      });
      let task = if exact_output {
        Task::SwapOut {
          asset_out,
          amount_out: AmountResolution::Fixed(PRECISION),
          asset_in,
          input_limit: InputLimit::Absolute(100 * PRECISION),
          slippage_tolerance: Perbill::zero(),
        }
      } else {
        Task::SwapIn {
          asset_in,
          asset_out,
          amount_in: AmountResolution::Fixed(10 * PRECISION),
          slippage_tolerance: Perbill::zero(),
        }
      };
      let plan = BoundedVec::try_from(vec![StepOf::<Runtime> {
        precondition: None,
        task,
        on_error: StepErrorPolicy::RetryLater { max_attempts: 3 },
      }])
      .expect("single-step permanent publication plan fits");
      let actor_id = create_user(ALICE, manual_schedule(), None, plan);
      fund_native(actor_id, 1_000 * PRECISION);
      let actor = actor_account(actor_id);
      let actor_input_before = native_balance(&actor);
      let actor_contract_before = Actors::actor_contract(actor_id).expect("Actor Contract exists");
      let output_before = Assets::balance(ASSET_A, &actor);
      let pool_before =
        crate::AssetConversion::get_reserves(asset_in, asset_out).expect("pool exists");
      let burn_actor_id = primitives::ecosystem::actor_ids::BURN_ACTOR_ID;
      let burn_actor = super::common::burn_actor_account();
      let burn_balance_before = native_balance(&burn_actor);
      let burn_cycle_before = Actors::active_actor_state(burn_actor_id)
        .expect("Burn Actor exists")
        .identity
        .cycle_nonce;
      let reward_liability_before = Staking::native_security_reward_liability();
      let reward_account = Staking::native_security_reward_account();
      let reward_custody_before = native_balance(&reward_account);
      let staking_participants_before = Staking::native_security_participants();
      let governance_coefficient_before = Staking::governance_participation_coefficient(0, &actor);

      assert_ok!(Actors::manual_trigger(
        RuntimeOrigin::signed(ALICE),
        actor_id
      ));
      run_next_idle(Weight::MAX);

      assert!(
        native_balance(&actor) < actor_input_before,
        "the bounded attempt remains paid"
      );
      assert_eq!(
        Actors::actor_contract(actor_id).expect("Actor Contract remains"),
        actor_contract_before,
      );
      assert!(Actors::actor_run_state(actor_id).is_none());
      let hot = Actors::actor_hot(actor_id).expect("Actor hot state remains");
      assert!(hot.queue_ticket.is_none());
      assert!(hot.wakeup_pointer.is_none());
      assert_eq!(Assets::balance(ASSET_A, &actor), output_before);
      assert_eq!(
        crate::AssetConversion::get_reserves(asset_in, asset_out).expect("pool remains"),
        pool_before
      );
      assert_eq!(native_balance(&burn_actor), burn_balance_before);
      assert_eq!(
        Actors::active_actor_state(burn_actor_id)
          .expect("Burn Actor remains active")
          .identity
          .cycle_nonce,
        burn_cycle_before,
      );
      assert!(Oracle::observations(feed).is_none());
      assert_eq!(
        Staking::native_security_reward_liability(),
        reward_liability_before
      );
      assert_eq!(native_balance(&reward_account), reward_custody_before);
      assert_eq!(
        Staking::native_security_participants(),
        staking_participants_before
      );
      assert_eq!(
        Staking::governance_participation_coefficient(0, &actor),
        governance_coefficient_before,
      );
      assert_eq!(
        actor_events()
          .iter()
          .filter(
            |event| matches!(event, Event::SwapExecuted { actor_id: id, .. } if *id == actor_id)
          )
          .count(),
        0
      );

      System::set_block_number(21);
      run_idle(Weight::MAX);
      assert!(Actors::actor_run_state(actor_id).is_none());
      assert_eq!(
        actor_events()
          .iter()
          .filter(
            |event| matches!(event, Event::SwapExecuted { actor_id: id, .. } if *id == actor_id)
          )
          .count(),
        0
      );

      if !exact_output {
        assert_noop!(
          crate::DeosRouter::swap(
            RuntimeOrigin::signed(ALICE),
            asset_in,
            asset_out,
            10 * PRECISION,
            0,
            BOB,
            u32::MAX,
          ),
          pallet_deos_router::Error::<Runtime>::InvalidOracleData
        );
      }
    });
  }
}

#[test]
fn staking_adapter_supports_liquid_native_stake_without_operator_context() {
  seeded_test_ext().execute_with(|| {
    let who = crate::AccountId::new([77u8; 32]);
    assert_ok!(create_test_asset(0, &ALICE));
    assert_ok!(crate::Staking::register_staking_asset(
      RuntimeOrigin::root(),
      0
    ));
    assert_ok!(Assets::set_team(
      RuntimeOrigin::signed(ALICE),
      0,
      ALICE.into(),
      ALICE.into(),
      ALICE.into(),
    ));
    assert_ok!(mint_tokens(
      0,
      &ALICE,
      &who,
      crate::EXISTENTIAL_DEPOSIT.saturating_mul(10)
    ));
    let result =
      <crate::configs::actor_config::TmctolStakingOps as pallet_deos_actors::adapters::StakingOps<
        crate::AccountId,
        AssetKind,
        u128,
      >>::stake(&who, AssetKind::Native, crate::EXISTENTIAL_DEPOSIT);
    assert_ok!(result);
    assert!(crate::Staking::live_native_staked_receipt_balance(&who).unwrap_or_default() > 0);
  });
}

#[test]
fn actor_liquidity_retry_skips_frozen_current_balance_without_moving_custody() {
  seeded_test_ext().execute_with(|| {
    const FREEZABLE_ASSET: u32 = 901_003;
    let liquidity = 1_000_000_000_000_000u128;
    let local = AssetKind::Local(FREEZABLE_ASSET);
    assert_ok!(create_test_asset(FREEZABLE_ASSET, &ALICE));
    assert_ok!(mint_tokens(FREEZABLE_ASSET, &ALICE, &ALICE, liquidity * 2));
    assert_ok!(create_pool(
      RuntimeOrigin::signed(ALICE),
      AssetKind::Native,
      local
    ));
    assert_ok!(add_liquidity(
      RuntimeOrigin::signed(ALICE),
      AssetKind::Native,
      local,
      liquidity,
      liquidity,
      1,
      1,
      &ALICE,
    ));
    let steps = BoundedVec::try_from(vec![
      make_step(Task::Transfer {
        to: BOB,
        asset: AssetKind::Local(ASSET_A),
        amount: AmountResolution::Percent(Perbill::from_percent(50)),
      }),
      StepOf::<Runtime> {
        precondition: None,
        task: Task::AddLiquidity {
          asset_a: AssetKind::Native,
          asset_b: local,
          amount_a: AmountResolution::Percent(Perbill::from_percent(50)),
          amount_b: AmountResolution::Percent(Perbill::from_percent(50)),
          min_lp_out: Balance::MAX,
        },
        on_error: StepErrorPolicy::RetryLater { max_attempts: 3 },
      },
    ])
    .expect("prefix and retry Step fit");
    let mut contract =
      system_active_contract(manual_schedule(), None, steps).expect("active Contract exists");
    contract.cooldown_blocks = 10;
    let actor_id = Actors::next_actor_id();
    assert_ok!(Actors::create_system_actor(
      RuntimeOrigin::root(),
      ALICE,
      Mutability::Mutable,
      Some(contract),
    ));
    let actor = actor_account(actor_id);
    let amount = liquidity / 10;
    let _ = <Balances as Currency<AccountId>>::deposit_creating(&actor, amount);
    assert_ok!(mint_tokens(FREEZABLE_ASSET, &ALICE, &actor, amount));
    assert_eq!(
      TmctolAssetOps::balance(&actor, AssetKind::Local(ASSET_A)),
      0
    );
    let custody = (
      native_balance(&actor),
      Assets::balance(FREEZABLE_ASSET, &actor),
    );
    let reserves = crate::AssetConversion::get_reserves(AssetKind::Native, local)
      .expect("seeded pool has reserves");
    System::set_block_number(2);
    assert_ok!(Actors::manual_trigger(
      RuntimeOrigin::signed(ALICE),
      actor_id
    ));
    run_idle(Weight::MAX);
    let run = Actors::actor_run_state(actor_id).expect("real Temporary failure suspends");
    assert_eq!(run.cursor, 1);
    assert_eq!(run.last_committed_step_block, Some(3));
    assert_eq!(
      run.last_attempt_block, 4,
      "tail attempt follows the committed prefix in the next canonical Service turn"
    );
    assert_eq!(run.unsuccessful_attempts_at_cursor, 1);
    let hot = Actors::actor_hot(actor_id).expect("temporary retry stays hot");
    assert!(hot.queue_ticket.is_none());
    assert!(hot.wakeup_pointer.is_none());
    assert_eq!(
      Actors::deadline_handles(actor_id)
        .expect("cooldown retry resides in canonical Deadline")
        .key,
      WakeupKey::Block(run.eligible_at)
    );
    // SCALE retains the Other variant, not its static diagnostic string. The liquidity adapter's
    // Temporary branch is the minimum-LP rejection; compare its persisted representation.
    assert!(
      matches!(run.last_step_outcome,
      Some(StepOutcome::Failed(ref failure)) if failure.retry == RetryClass::Temporary
        && failure.error.encode() == DispatchError::Other("MinimumLpOutputNotMet").encode()),
      "expected the persisted Temporary LP-output rejection, got {:?}",
      run.last_step_outcome
    );
    assert_eq!(
      (
        native_balance(&actor),
        Assets::balance(FREEZABLE_ASSET, &actor)
      ),
      custody
    );
    assert_eq!(
      crate::AssetConversion::get_reserves(AssetKind::Native, local).unwrap(),
      reserves
    );
    let available = TmctolAssetOps::balance(&actor, local);
    assert!(available > 0);
    #[cfg(feature = "runtime-benchmarks")]
    assert_ok!(
      <crate::configs::actor_config::RuntimeActorsBenchmarkHelper as pallet_deos_actors::BenchmarkHelper<
        AccountId,
        AssetKind,
        Balance,
        primitives::OracleFeedId,
      >>::set_asset_account_frozen(&ALICE, &actor, local, true)
    );
    #[cfg(not(feature = "runtime-benchmarks"))]
    assert_ok!(Assets::freeze(
      RuntimeOrigin::signed(ALICE),
      FREEZABLE_ASSET,
      actor.clone().into()
    ));
    assert_eq!(TmctolAssetOps::balance(&actor, local), 0);
    assert_eq!(
      (
        native_balance(&actor),
        Assets::balance(FREEZABLE_ASSET, &actor)
      ),
      custody
    );
    assert_eq!(
      Actors::actor_run_state(actor_id)
        .expect("freeze does not mutate Run")
        .encode(),
      run.encode()
    );

    System::set_block_number(run.eligible_at);
    System::reset_events();
    System::set_block_consumed_resources(Weight::zero(), 0);
    set_consensus_timestamp(
      u64::from(run.eligible_at)
        .saturating_mul(primitives::ecosystem::params::ACTOR_CADENCE_TICK_MILLIS),
    );
    Actors::on_initialize(run.eligible_at);
    ensure_current_resource_state();
    Actors::on_idle(run.eligible_at, Weight::MAX);
    assert_eq!(
      Actors::service_nodes(actor_id)
        .expect("due Deadline returns to canonical Service")
        .eligible_from,
      run.eligible_at.saturating_add(1)
    );
    assert_eq!(
      Actors::actor_run_state(actor_id)
        .expect("Deadline return is Control-only")
        .encode(),
      run.encode()
    );

    let service_block = run.eligible_at.saturating_add(1);
    System::set_block_number(service_block);
    System::reset_events();
    System::set_block_consumed_resources(Weight::zero(), 0);
    set_consensus_timestamp(
      u64::from(service_block)
        .saturating_mul(primitives::ecosystem::params::ACTOR_CADENCE_TICK_MILLIS),
    );
    Actors::on_initialize(service_block);
    ensure_current_resource_state();
    Actors::on_idle(service_block, Weight::MAX);
    let events = actor_events();
    assert_eq!(
      events
        .iter()
        .filter(|event| matches!(event,
          Event::StepSkipped { actor_id: id, cycle_nonce: 1, step_index: 1,
            reason: StepSkippedReason::ResolutionSkipped } if *id == actor_id
        ))
        .count(),
      1,
      "due retry must resolve-skip; hot={:?}, run={:?}, events={:?}",
      Actors::actor_hot(actor_id),
      Actors::actor_run_state(actor_id).map(|run| (
        run.cursor,
        run.eligible_at,
        run.last_step_outcome
      )),
      events
    );
    assert!(!events.iter().any(|event| matches!(event,
      Event::LiquidityAdded { actor_id: id, .. } | Event::StepFailed { actor_id: id, .. }
        if *id == actor_id
    )));
    let state = Actors::active_actor_state(actor_id).expect("retry completion retains authority");
    assert_eq!(state.identity.cycle_nonce, 1);
    assert_eq!(state.hot.cycle_state, pallet_deos_actors::CycleState::Idle);
    assert!(state.run_state.is_none());
    assert_eq!(
      (
        native_balance(&actor),
        Assets::balance(FREEZABLE_ASSET, &actor)
      ),
      custody
    );
    assert_eq!(
      crate::AssetConversion::get_reserves(AssetKind::Native, local).unwrap(),
      reserves
    );
    let telemetry = Actors::finalized_block_resource_telemetry().expect("retry usage recorded");
    assert_eq!(telemetry.usage().actor_effect_used(), Weight::zero());
    #[cfg(feature = "runtime-benchmarks")]
    assert_ok!(
      <crate::configs::actor_config::RuntimeActorsBenchmarkHelper as pallet_deos_actors::BenchmarkHelper<
        AccountId,
        AssetKind,
        Balance,
        primitives::OracleFeedId,
      >>::set_asset_account_frozen(&ALICE, &actor, local, false)
    );
    #[cfg(not(feature = "runtime-benchmarks"))]
    assert_ok!(Assets::thaw(
      RuntimeOrigin::signed(ALICE),
      FREEZABLE_ASSET,
      actor.clone().into()
    ));
    assert_eq!(TmctolAssetOps::balance(&actor, local), available);
    assert_eq!(
      (
        native_balance(&actor),
        Assets::balance(FREEZABLE_ASSET, &actor)
      ),
      custody
    );
    #[cfg(feature = "try-runtime")]
    assert_ok!(<Actors as Hooks<crate::BlockNumber>>::try_state(
      System::block_number()
    ));
  });
}

#[test]
fn actor_unstake_percentage_current_fails_before_effect_after_empty_receipt_destruction() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    assert_ok!(create_test_asset(0, &ALICE));
    assert_ok!(Staking::register_staking_asset(RuntimeOrigin::root(), 0));
    let receipt = Staking::staked_asset_id_for_queries(0).expect("live empty receipt class");
    assert_eq!(Assets::total_supply(receipt), 0);
    let steps = BoundedVec::try_from(vec![make_step(Task::Unstake {
      asset: AssetKind::Native,
      shares: AmountResolution::Percent(Perbill::from_percent(50)),
    })])
    .expect("one admitted Step fits");
    let mut contract =
      system_active_contract(manual_schedule(), None, steps).expect("active Contract exists");
    contract.funding = FundingSourcePolicy::OwnerOnly;
    let actor_id = Actors::next_actor_id();
    assert_ok!(Actors::create_system_actor(
      RuntimeOrigin::root(),
      ALICE,
      Mutability::Mutable,
      Some(contract),
    ));
    let actor = actor_account(actor_id);

    // Destroy the empty class through its authorized lifecycle, not Actor storage mutation.
    #[cfg(feature = "runtime-benchmarks")]
    assert_ok!(
      <crate::configs::actor_config::RuntimeActorsBenchmarkHelper as pallet_deos_actors::BenchmarkHelper<
        AccountId,
        AssetKind,
        Balance,
        primitives::OracleFeedId,
      >>::remove_empty_staking_receipt(&ALICE, AssetKind::Native)
    );
    #[cfg(not(feature = "runtime-benchmarks"))]
    {
      assert_ok!(Assets::start_destroy(RuntimeOrigin::root(), receipt));
      assert_ok!(Assets::finish_destroy(
        RuntimeOrigin::signed(ALICE),
        receipt
      ));
    }
    assert_eq!(Staking::staked_asset_id_for_queries(0), None);
    let pool = Staking::pool_account_for(0);
    let custody = (
      native_balance(&actor),
      Assets::balance(0, &actor),
      Assets::balance(0, &pool),
    );
    System::set_block_number(2);
    assert_ok!(Actors::manual_trigger(
      RuntimeOrigin::signed(ALICE),
      actor_id
    ));
    System::reset_events();
    run_idle(Weight::MAX);

    let events: Vec<_> = System::events()
      .into_iter()
      .map(|record| record.event)
      .collect();
    assert_eq!(
      events
        .iter()
        .filter(|event| matches!(event,
          RuntimeEvent::Actors(Event::StepFailed { actor_id: id, cycle_nonce: 1, step_index: 0,
            retry_class: RetryClass::Permanent, error })
            if *id == actor_id && *error == Error::<Runtime>::InvalidAmountResolution.into()
        ))
        .count(),
      1
    );
    assert!(!events.iter().any(|event| matches!(event,
      RuntimeEvent::Actors(Event::UnstakeExecuted { actor_id: id, .. }) if *id == actor_id
    )));
    assert!(events.iter().any(|event| matches!(event,
      RuntimeEvent::Actors(Event::CycleSummary { actor_id: id, cycle_nonce: 1,
        result: CycleResult::Failed, outcomes })
        if *id == actor_id && outcomes.failed_steps == 1 && outcomes.executed_steps == 0
    )));
    assert_eq!(
      (
        native_balance(&actor),
        Assets::balance(0, &actor),
        Assets::balance(0, &pool)
      ),
      custody
    );
    let state =
      Actors::active_actor_state(actor_id).expect("failed cycle retains canonical authority");
    assert_eq!(state.identity.cycle_nonce, 1);
    assert_eq!(state.hot.cycle_state, pallet_deos_actors::CycleState::Idle);
    assert!(!state.hot.pending_signal);
    assert!(state.run_state.is_none());
    let telemetry =
      Actors::finalized_block_resource_telemetry().expect("ordinary FIFO records resource usage");
    assert_eq!(
      telemetry.usage().actor_effect_used(),
      Weight::zero(),
      "preparation failed before Task invocation"
    );
    #[cfg(feature = "try-runtime")]
    assert_ok!(<Actors as Hooks<crate::BlockNumber>>::try_state(
      System::block_number()
    ));
  });
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn actor_unstake_percentage_current_resolves_live_staking_shares() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    assert_ok!(create_test_asset(0, &ALICE));
    assert_ok!(crate::Staking::register_staking_asset(
      RuntimeOrigin::root(),
      0
    ));
    assert_ok!(Assets::set_team(
      RuntimeOrigin::signed(ALICE),
      0,
      ALICE.into(),
      ALICE.into(),
      ALICE.into(),
    ));
    let steps = BoundedVec::try_from(vec![make_step(Task::Unstake {
      asset: AssetKind::Native,
      shares: AmountResolution::Percent(Perbill::from_percent(50)),
    })])
    .expect("steps fits");
    let actor_id = create_user(BOB, manual_schedule(), None, steps);
    let actor = actor_account(actor_id);
    let stake_amount = crate::EXISTENTIAL_DEPOSIT.saturating_mul(10);
    assert_ok!(mint_tokens(
      0,
      &ALICE,
      &actor,
      stake_amount.saturating_add(crate::EXISTENTIAL_DEPOSIT),
    ));
    assert_ok!(crate::configs::actor_config::TmctolStakingOps::stake(
      &actor,
      AssetKind::Native,
      stake_amount,
    ));
    fund_native(actor_id, crate::EXISTENTIAL_DEPOSIT.saturating_mul(10));
    let shares_before =
      crate::configs::actor_config::TmctolStakingOps::share_balance(&actor, AssetKind::Native);
    assert!(shares_before > 0);
    assert_eq!(
      crate::configs::actor_config::TmctolStakingOps::share_asset(AssetKind::Native),
      crate::Staking::staked_asset_id_for_queries(0).map(AssetKind::Local)
    );
    assert_ok!(Actors::manual_trigger(RuntimeOrigin::signed(BOB), actor_id));
    run_idle(Weight::MAX);
    assert_eq!(
      crate::configs::actor_config::TmctolStakingOps::share_balance(&actor, AssetKind::Native),
      shares_before.saturating_sub(Perbill::from_percent(50).mul_floor(shares_before))
    );
  });
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn actor_native_stake_task_mints_liquid_stntve_without_binding() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    crate::pallet_collator_selection::Invulnerables::<crate::Runtime>::put(
      BoundedVec::try_from(vec![ALICE]).expect("single invulnerable must fit"),
    );
    assert_ok!(create_test_asset(0, &ALICE));
    assert_ok!(crate::Staking::register_staking_asset(
      RuntimeOrigin::root(),
      0
    ));
    assert_ok!(Assets::set_team(
      RuntimeOrigin::signed(ALICE),
      0,
      ALICE.into(),
      ALICE.into(),
      ALICE.into(),
    ));
    let steps = BoundedVec::try_from(vec![make_step(Task::Stake {
      asset: AssetKind::Local(0),
      amount: AmountResolution::Fixed(crate::EXISTENTIAL_DEPOSIT),
    })])
    .expect("steps fits");
    let actor_id = create_user(BOB, manual_schedule(), None, steps);
    let actor_acc = actor_account(actor_id);
    assert_ok!(mint_tokens(
      0,
      &ALICE,
      &actor_acc,
      crate::EXISTENTIAL_DEPOSIT.saturating_mul(10),
    ));
    fund_native(actor_id, 100_000_000_000_000);
    assert_ok!(Actors::manual_trigger(RuntimeOrigin::signed(BOB), actor_id));
    run_idle(Weight::MAX);
    assert!(
      crate::Staking::live_native_staked_receipt_balance(&actor_acc).unwrap_or_default() > 0,
      "Actors sovereign must receive stNTVE after native stake"
    );
    assert!(has_actor_event(|event| {
      matches!(
        event,
        Event::StakeExecuted {
          actor_id: id,
          asset: AssetKind::Local(0),
          amount,
          ..
        } if *id == actor_id && *amount == crate::EXISTENTIAL_DEPOSIT
      )
    }));
  });
}

fn reclassified_receipt_stake_actor(
  actor_type: ActorType,
) -> (ActorId, AccountId, u32, u32, Balance) {
  const BASE: u32 = 901_231;
  const AMOUNT: Balance = 1_000_000;
  assert_ok!(create_test_asset(BASE, &ALICE));
  assert_ok!(Staking::register_staking_asset(RuntimeOrigin::root(), BASE));
  let receipt = Staking::staked_asset_id_for_queries(BASE).unwrap();
  let details = crate::pallet_assets::Asset::<Runtime>::get(receipt).unwrap();
  assert!(details.is_sufficient);
  assert_ok!(Assets::force_asset_status(
    RuntimeOrigin::root(),
    receipt,
    details.owner.into(),
    details.issuer.into(),
    details.admin.into(),
    details.freezer.into(),
    details.min_balance,
    false,
    false,
  ));
  let steps = vec![make_step(Task::Stake {
    asset: AssetKind::Local(BASE),
    amount: AmountResolution::Fixed(AMOUNT),
  })]
  .try_into()
  .unwrap();
  let actor_id = match actor_type {
    ActorType::User => create_user(ALICE, manual_schedule(), None, steps),
    ActorType::System => create_system(ALICE, manual_schedule(), None, steps),
  };
  let actor = actor_account(actor_id);
  assert_ok!(mint_tokens(BASE, &ALICE, &actor, AMOUNT + 1));
  assert_eq!(System::account(&actor).consumers, 0);
  assert_eq!(System::account(&actor).providers, 1);
  (actor_id, actor, BASE, receipt, AMOUNT)
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn actor_stake_reclassified_receipt_preserves_paid_user_action_capacity() {
  for provider_backed in [false, true] {
    seeded_test_ext().execute_with(|| {
      System::set_block_number(1);
      let (actor_id, actor, base, receipt, amount) =
        reclassified_receipt_stake_actor(ActorType::User);
      let quote = Actors::actor_cost_quote(actor_id).unwrap();
      let trigger = quote.prospective_trigger_fee.unwrap().fee;
      let pipeline = quote.prospective_pipeline_fee.unwrap().total_fee;
      let action = quote.maximum_next_action_fee.maximum_effect_fee;
      assert_eq!(
        action,
        <crate::WeightToFee as WeightToFee>::weight_to_fee(
          &crate::weights::pallet_deos_actors::SubstrateWeight::<Runtime>::task_stake()
        )
      );
      let floor = <Runtime as pallet_deos_actors::Config>::MinUserBalance::get();
      let target = floor
        + trigger
        + pipeline
        + action
        + if provider_backed {
          crate::EXISTENTIAL_DEPOSIT
        } else {
          0
        };
      assert!(native_balance(&actor) <= target);
      fund_native_via_call(ALICE, actor_id, target - native_balance(&actor));
      assert_ok!(Actors::manual_trigger(
        RuntimeOrigin::signed(ALICE),
        actor_id
      ));
      let state = Actors::active_actor_state(actor_id).unwrap();
      let sink = <Runtime as pallet_deos_actors::Config>::FeeSink::get();
      let custody = native_balance(&actor);
      let sink_before = native_balance(&sink);
      let pool_before = pallet_staking::Pools::<Runtime>::get(base);
      let pool_account = Staking::pool_account_for(base);
      let pool_custody = Assets::balance(base, &pool_account);
      let base_issuance = Assets::total_issuance(base);
      let receipt_issuance = Assets::total_issuance(receipt);
      let native_issuance = Balances::total_issuance();
      advance_idle_block();
      let root = polkadot_sdk::sp_io::storage::root(crate::VERSION.state_version());
      let simulated = Actors::simulate_current_contract(
        actor_id,
        ActorType::User,
        Mutability::Mutable,
        state.contract.clone(),
        SimulationMode::FreshCurrentPlan,
        pallet_deos_actors::SimulationBudget {
          actor_control: Weight::from_parts(u64::MAX / 2, u64::MAX / 2),
          shared_economic: Weight::from_parts(u64::MAX / 2, u64::MAX / 2),
        },
      )
      .unwrap();
      assert_eq!(
        polkadot_sdk::sp_io::storage::root(crate::VERSION.state_version()),
        root
      );
      assert_eq!(
        simulated.steps[0].outcome,
        if provider_backed {
          StepOutcome::Executed
        } else {
          StepOutcome::Failed(pallet_deos_actors::TaskFailure::permanent(
            DispatchError::Token(polkadot_sdk::sp_runtime::TokenError::FundsUnavailable),
          ))
        }
      );
      run_current_idle(Weight::MAX);
      let completed = Actors::active_actor_state(actor_id).unwrap();
      assert_eq!(completed.identity.cycle_nonce, 1);
      assert!(!completed.hot.pending_signal);
      assert_eq!(native_balance(&actor), custody - pipeline - action);
      assert_eq!(native_balance(&sink), sink_before + pipeline + action);
      assert_eq!(TmctolAssetOps::balance(&actor, AssetKind::Native), floor);
      assert_eq!(Assets::total_issuance(base), base_issuance);
      assert_eq!(Balances::total_issuance(), native_issuance);
      if provider_backed {
        assert_eq!(Assets::balance(base, &actor), 1);
        assert_eq!(Assets::balance(receipt, &actor), amount);
        assert_eq!(Assets::balance(base, &pool_account), pool_custody + amount);
        assert_eq!(Assets::total_issuance(receipt), receipt_issuance + amount);
        assert_eq!(System::account(&actor).consumers, 1);
        assert!(has_actor_event(|event| matches!(event,
          Event::StakeExecuted { actor_id: id, amount: actual, .. }
            if *id == actor_id && *actual == amount
        )));
      } else {
        assert_eq!(Assets::balance(base, &actor), amount + 1);
        assert_eq!(Assets::balance(receipt, &actor), 0);
        assert_eq!(Assets::balance(base, &pool_account), pool_custody);
        assert_eq!(Assets::total_issuance(receipt), receipt_issuance);
        assert_eq!(pallet_staking::Pools::<Runtime>::get(base), pool_before);
        assert_eq!(System::account(&actor).consumers, 0);
        run_next_current_idle(Weight::MAX);
        assert_eq!(Actors::active_actor_state(actor_id), Some(completed));
        assert_eq!(native_balance(&sink), sink_before + pipeline + action);
      }
    });
  }
}

#[test]
fn system_stake_reclassified_receipt_does_not_impose_a_user_fee_floor() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let (actor_id, actor, base, receipt, amount) =
      reclassified_receipt_stake_actor(ActorType::System);
    let sink = <Runtime as pallet_deos_actors::Config>::FeeSink::get();
    let sink_before = native_balance(&sink);
    fund_native(actor_id, crate::EXISTENTIAL_DEPOSIT);
    assert_ok!(Actors::manual_trigger(RuntimeOrigin::root(), actor_id));
    run_next_current_idle(Weight::MAX);
    assert_eq!(
      Actors::active_actor_state(actor_id)
        .unwrap()
        .identity
        .cycle_nonce,
      1
    );
    assert_eq!(Assets::balance(base, &actor), 1);
    assert_eq!(Assets::balance(receipt, &actor), amount);
    assert_eq!(System::account(&actor).consumers, 1);
    assert!(
      native_balance(&actor) < <Runtime as pallet_deos_actors::Config>::MinUserBalance::get()
    );
    assert_eq!(native_balance(&sink), sink_before);
  });
}

// --- Actors Platform: Single-recipient Transfer ---

#[test]
fn native_preflight_requires_a_free_ed_anchor_for_sub_ed_ingress() {
  seeded_test_ext().execute_with(|| {
    let provider_only = AccountId::new([70u8; 32]);
    let reserved_anchor = AccountId::new([71u8; 32]);
    let free_anchor = AccountId::new([72u8; 32]);
    let existential_deposit = crate::EXISTENTIAL_DEPOSIT;
    let amount = existential_deposit / 2;
    let unavailable = || {
      Err(pallet_deos_actors::TaskFailure::temporary(
        Error::<Runtime>::RecipientDepositUnavailable,
      ))
    };

    System::inc_providers(&provider_only);
    assert_eq!(
      TmctolAssetOps::preflight_transfer(&ALICE, &provider_only, AssetKind::Native, amount,),
      unavailable()
    );

    System::inc_providers(&reserved_anchor);
    assert_ok!(<Balances as Currency<AccountId>>::transfer(
      &ALICE,
      &reserved_anchor,
      existential_deposit,
      ExistenceRequirement::AllowDeath,
    ));
    assert_ok!(<Balances as ReservableCurrency<AccountId>>::reserve(
      &reserved_anchor,
      existential_deposit,
    ));
    assert_eq!(Balances::free_balance(&reserved_anchor), 0);
    assert_eq!(
      TmctolAssetOps::preflight_transfer(&ALICE, &reserved_anchor, AssetKind::Native, amount,),
      unavailable()
    );

    assert_ok!(<Balances as Currency<AccountId>>::transfer(
      &ALICE,
      &free_anchor,
      existential_deposit,
      ExistenceRequirement::AllowDeath,
    ));
    assert_ok!(TmctolAssetOps::preflight_transfer(
      &ALICE,
      &free_anchor,
      AssetKind::Native,
      amount,
    ));
    assert_ok!(TmctolAssetOps::transfer(
      &ALICE,
      &free_anchor,
      AssetKind::Native,
      amount,
    ));
    assert_eq!(
      Balances::free_balance(&free_anchor),
      existential_deposit.saturating_add(amount)
    );
  });
}

#[test]
fn foreign_asset_preflight_enforces_exact_minimum_boundary() {
  seeded_test_ext().execute_with(|| {
    const ASSET_ID: u32 = 77_707;
    let below = AccountId::new([71u8; 32]);
    let equal = AccountId::new([72u8; 32]);
    let above = AccountId::new([73u8; 32]);
    assert_ok!(Assets::force_create(
      RuntimeOrigin::root(),
      ASSET_ID,
      ALICE.clone().into(),
      true,
      100,
    ));
    assert_ok!(mint_tokens(ASSET_ID, &ALICE, &ALICE, 1_000));
    let asset = AssetKind::Foreign(ASSET_ID);
    assert_eq!(
      TmctolAssetOps::preflight_transfer(&ALICE, &below, asset, 99),
      Err(pallet_deos_actors::TaskFailure::temporary(
        Error::<Runtime>::RecipientDepositUnavailable,
      ))
    );
    assert_ok!(TmctolAssetOps::preflight_transfer(
      &ALICE, &equal, asset, 100
    ));
    assert_ok!(TmctolAssetOps::transfer(&ALICE, &equal, asset, 100));
    assert_ok!(TmctolAssetOps::preflight_transfer(
      &ALICE, &above, asset, 101
    ));
    assert_ok!(TmctolAssetOps::transfer(&ALICE, &above, asset, 101));
    assert_eq!(
      <Assets as FungiblesInspect<AccountId>>::balance(ASSET_ID, &equal),
      100
    );
    assert_eq!(
      <Assets as FungiblesInspect<AccountId>>::balance(ASSET_ID, &above),
      101
    );
  });
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn cadenced_module_failure_reaches_current_run_encoding_bound() {
  use codec::MaxEncodedLen;
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let recipient = AccountId::new([173u8; 32]);
    assert!(crate::EXISTENTIAL_DEPOSIT > 1);
    assert_eq!(native_balance(&recipient), 0);
    let mut steps = contract_geometry_false_steps(2);
    steps[1] = StepOf::<Runtime> {
      precondition: None,
      task: Task::Transfer {
        to: recipient.clone(),
        asset: AssetKind::Local(70_999),
        amount: AmountResolution::CaptureCycleBalance {
          percent: Perbill::one(),
          share: Perbill::one(),
        },
      },
      on_error: StepErrorPolicy::RetryLater { max_attempts: 2 },
    };
    assert_ok!(Assets::force_create(
      RuntimeOrigin::root(),
      70_999,
      ALICE.into(),
      true,
      2
    ));
    let actor_id = create_user(ALICE, cadenced_schedule(1), None, steps);
    fund_native(actor_id, 1_000_000_000_000_000);
    assert_ok!(TmctolAssetOps::mint(
      &actor_account(actor_id),
      AssetKind::Local(70_999),
      3
    ));
    for _ in 0..8 {
      run_next_current_idle(Weight::MAX);
      if Actors::actor_hot(actor_id)
        .is_some_and(|hot| hot.cycle_state == pallet_deos_actors::CycleState::Suspended)
      {
        break;
      }
    }
    let run = Actors::actor_run_state(actor_id)
      .expect("ordinary cadence and Capture Transfer retain a Run");
    assert_eq!(run.cursor, 1);
    assert_eq!(run.unsuccessful_attempts_at_cursor, 1);
    assert!(
      run.last_committed_step_block.is_some(),
      "the skipped prefix is committed"
    );
    assert_eq!(
      run.suspension,
      Some(pallet_deos_actors::SuspensionReason::Temporary)
    );
    assert_eq!(
      run.last_step_outcome,
      Some(StepOutcome::Failed(
        pallet_deos_actors::TaskFailure::temporary(Error::<Runtime>::RecipientDepositUnavailable),
      ))
    );
    assert_eq!(native_balance(&recipient), 0);
    assert!(!Actors::pending_signal(actor_id));
    assert!(Actors::trigger_deadline_handles(actor_id).is_some());
    assert_eq!(
      Actors::actor_processes(actor_id).unwrap().residence,
      Some(ProcessResidence::Service(
        pallet_deos_actors::ServiceResidenceKind::Live
      ))
    );

    // The reference runtime uses fixed-width counters and blocks. Every optional field is
    // populated, including the maximum DispatchError variant from an actual host refusal.
    assert_eq!(
      run.encoded_size(),
      pallet_deos_actors::ActorRunStateOf::<Runtime>::max_encoded_len()
    );
    // This counterfactual is in-memory size comparison only, never fabricated stored authority.
    let mut funding = run.clone();
    funding.last_step_outcome = Some(StepOutcome::FundingUnavailable(
      pallet_deos_actors::FundingUnavailableReason::TaskInput,
    ));
    funding.suspension = Some(pallet_deos_actors::SuspensionReason::FundingUnavailable);
    assert!(
      funding.encoded_size() < run.encoded_size(),
      "funding-only busy fixtures do not cover the largest current Run encoding"
    );
  });
}

// --- Actors Platform: Bounds & Validation ---

#[test]
fn whitelist_size_is_bounded_by_runtime_type_limit() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let max_whitelist =
      <<Runtime as pallet_deos_actors::Config>::MaxWhitelistSize as Get<u32>>::get() as usize;
    let within_limit = (0..max_whitelist)
      .map(|offset| crate::AccountId::new([40u8.saturating_add(offset as u8); 32]))
      .collect::<Vec<_>>();
    let above_limit = (0..max_whitelist.saturating_add(1))
      .map(|offset| crate::AccountId::new([40u8.saturating_add(offset as u8); 32]))
      .collect::<Vec<_>>();
    assert!(
      BoundedVec::<crate::AccountId, <Runtime as pallet_deos_actors::Config>::MaxWhitelistSize>::try_from(
        within_limit
      )
      .is_ok()
    );
    assert!(
      BoundedVec::<crate::AccountId, <Runtime as pallet_deos_actors::Config>::MaxWhitelistSize>::try_from(
        above_limit
      )
      .is_err()
    );
  });
}

#[test]
fn typed_ten_julian_year_horizons_match_runtime_clocks() {
  const JULIAN_YEAR_MILLIS: u64 = 36525 * 24 * 60 * 60 * 10;
  const TEN_JULIAN_YEARS_MILLIS: u64 = JULIAN_YEAR_MILLIS * 10;
  let block_horizon = TEN_JULIAN_YEARS_MILLIS.div_ceil(crate::SLOT_DURATION);
  let cadence_horizon =
    TEN_JULIAN_YEARS_MILLIS.div_ceil(crate::configs::actor_config::ActorCadenceTickMillis::get());
  assert_eq!(crate::SLOT_DURATION, 6_000);
  assert_eq!(block_horizon, 52_596_000);
  assert_eq!(cadence_horizon, 631_152_000);
  assert_eq!(
    u64::from(crate::configs::actor_config::ActorMaxExecutionDelayBlocks::get()),
    block_horizon
  );
  assert_eq!(
    crate::configs::actor_config::ActorMaxTemporalDelayTicks::get(),
    cadence_horizon
  );
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn timer_horizon_validation_accepts_exact_runtime_bound() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let largest_valid_temporal_delay =
      <Runtime as pallet_deos_actors::Config>::MaxTemporalDelayTicks::get();
    assert!(
      largest_valid_temporal_delay
        > u64::from(<Runtime as pallet_deos_actors::Config>::MaxExecutionDelayBlocks::get())
    );
    for trigger in [
      Trigger::at_time(largest_valid_temporal_delay),
      Trigger::cadenced(largest_valid_temporal_delay),
    ] {
      let valid_plan = transfer_contract_steps(BOB, AssetKind::Native, 1);
      prefund_active_user_creation(&ALICE, &valid_plan);
      assert_ok!(Actors::create_user_actor(
        RuntimeOrigin::signed(ALICE),
        Mutability::Mutable,
        user_active_contract(
          Schedule {
            trigger,
            cooldown_blocks: 0,
          },
          None,
          valid_plan,
        ),
      ));
    }
    for trigger in [
      Trigger::at_time(largest_valid_temporal_delay.saturating_add(1)),
      Trigger::cadenced(largest_valid_temporal_delay.saturating_add(1)),
    ] {
      assert_noop!(
        Actors::create_user_actor(
          RuntimeOrigin::signed(ALICE),
          Mutability::Mutable,
          user_active_contract(
            Schedule {
              trigger,
              cooldown_blocks: 0,
            },
            None,
            transfer_contract_steps(BOB, AssetKind::Native, 1),
          ),
        ),
        Error::<Runtime>::ExecutionDelayTooLong
      );
    }
  });
}

// --- Actors Platform: Trigger & Source Filter ---

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn on_address_event_owner_only_respects_source_filter() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let amount = 1_000u128;
    let actor_id = create_user(
      ALICE,
      on_address_event_schedule(SourceFilter::OwnerOnly, AssetFilter::Any),
      None,
      transfer_contract_steps(BOB, AssetKind::Native, amount),
    );
    fund_native(actor_id, 100_000_000_000_000);
    let bob_before = native_balance(&BOB);
    assert_ok!(Actors::notify_address_event(
      actor_id,
      AssetKind::Native,
      100,
      &BOB
    ));
    run_idle(Weight::MAX);
    assert_eq!(native_balance(&BOB), bob_before);
    assert_ok!(Actors::notify_address_event(
      actor_id,
      AssetKind::Native,
      100,
      &ALICE
    ));
    run_idle(Weight::MAX);
    System::set_block_number(System::block_number().saturating_add(1));
    run_idle(Weight::MAX);
    assert_eq!(native_balance(&BOB), bob_before.saturating_add(amount));
  });
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn on_address_event_asset_filter_is_enforced() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let amount = 1_000u128;
    let asset_whitelist = BoundedVec::try_from(vec![AssetKind::Local(ASSET_A)]).expect("fits");
    let actor_id = create_user(
      ALICE,
      on_address_event_schedule(SourceFilter::Any, AssetFilter::Whitelist(asset_whitelist)),
      None,
      transfer_contract_steps(BOB, AssetKind::Native, amount),
    );
    fund_native(actor_id, 100_000_000_000_000);
    let bob_before = native_balance(&BOB);
    assert_ok!(Actors::notify_address_event(
      actor_id,
      AssetKind::Native,
      100,
      &ALICE
    ));
    run_idle(Weight::MAX);
    assert_eq!(native_balance(&BOB), bob_before);
    assert_ok!(Actors::notify_address_event(
      actor_id,
      AssetKind::Local(ASSET_A),
      100,
      &ALICE
    ));
    run_idle(Weight::MAX);
    System::set_block_number(System::block_number().saturating_add(1));
    run_idle(Weight::MAX);
    assert_eq!(native_balance(&BOB), bob_before.saturating_add(amount));
  });
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn on_address_event_without_source_is_ignored_for_filtered_trigger() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let amount = 1_000u128;
    let actor_id = create_user(
      ALICE,
      on_address_event_schedule(SourceFilter::OwnerOnly, AssetFilter::Any),
      None,
      transfer_contract_steps(BOB, AssetKind::Native, amount),
    );
    fund_native(actor_id, 100_000_000_000_000);
    let bob_before = native_balance(&BOB);
    assert_ok!(Actors::notify_address_event_without_source(
      actor_id,
      AssetKind::Native,
      100
    ));
    run_idle(Weight::MAX);
    assert_eq!(native_balance(&BOB), bob_before);
  });
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn frozen_producer_task_mint_and_router_fee_preserve_custody_and_retry_class() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let actor_id = create_user(
      ALICE,
      on_address_event_schedule(SourceFilter::Any, AssetFilter::Any),
      None,
      BoundedVec::try_from(vec![make_step(inert_task())]).unwrap(),
    );
    fund_native(actor_id, 100_000_000_000_000);
    let dest = actor_account(actor_id);
    assert_ok!(Actors::set_global_circuit_breaker(
      RuntimeOrigin::root(),
      true
    ));
    let root = polkadot_sdk::sp_io::storage::root(polkadot_sdk::sp_runtime::StateVersion::V1);
    for asset in [AssetKind::Native, AssetKind::Local(ASSET_A)] {
      assert_eq!(
        TmctolAssetOps::mint(&dest, asset, 10_000),
        Err(pallet_deos_actors::TaskFailure::temporary(
          pallet_deos_actors::Error::<Runtime>::GlobalCircuitBreakerActive
        ))
      );
      assert_eq!(
        polkadot_sdk::sp_io::storage::root(polkadot_sdk::sp_runtime::StateVersion::V1),
        root
      );
    }
    let failure = crate::configs::deos_router_config::FeeManagerImpl::<Runtime>::route_fee(
      &ALICE,
      AssetKind::Native,
      10_000,
    )
    .unwrap_err();
    assert_eq!(
      failure.retry_disposition(),
      pallet_deos_router::RetryDisposition::RetryLater
    );
    assert_eq!(
      failure.into_dispatch_error(),
      pallet_deos_actors::Error::<Runtime>::GlobalCircuitBreakerActive.into()
    );
    assert_eq!(
      polkadot_sdk::sp_io::storage::root(polkadot_sdk::sp_runtime::StateVersion::V1),
      root
    );
    assert_ok!(Actors::set_global_circuit_breaker(
      RuntimeOrigin::root(),
      false
    ));
    assert_ok!(TmctolAssetOps::mint(&dest, AssetKind::Native, 10_000));
    assert_ok!(TmctolAssetOps::mint(
      &dest,
      AssetKind::Local(ASSET_A),
      10_000
    ));
    assert_ok!(
      crate::configs::deos_router_config::FeeManagerImpl::<Runtime>::route_fee(
        &ALICE,
        AssetKind::Native,
        10_000
      )
    );
    assert!(Actors::pending_signal(actor_id));
  });
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn frozen_producer_signed_ingress_rejects_under_block_atomicity_and_admits_after_thaw() {
  for case in 0..9 {
    seeded_test_ext().execute_with(|| {
      System::set_block_number(1);
      let pair = sr25519::Pair::from_seed(&[89u8; 32]);
      let signer = crate::AccountId::from(pair.public());
      let _ = <Balances as Currency<crate::AccountId>>::deposit_creating(
        &signer,
        1_000_000_000_000_000_000,
      );
      let asset = 4_244;
      assert_ok!(create_test_asset(asset, &signer));
      assert_ok!(mint_tokens(asset, &signer, &signer, 100_000));
      assert_ok!(mint_tokens(asset, &signer, &BOB, 100_000));
      assert_ok!(Assets::approve_transfer(
        RuntimeOrigin::signed(BOB),
        asset,
        Address::Id(signer.clone()),
        9_000
      ));
      let actor_id = create_user(
        ALICE,
        on_address_event_schedule(SourceFilter::Any, AssetFilter::Any),
        None,
        BoundedVec::try_from(vec![make_step(inert_task())]).unwrap(),
      );
      fund_native(actor_id, 100_000_000_000_000);
      let dest = Address::Id(actor_account(actor_id));
      let call = match case {
        0 => RuntimeCall::Balances(polkadot_sdk::pallet_balances::Call::transfer_allow_death {
          dest,
          value: crate::EXISTENTIAL_DEPOSIT,
        }),
        1 => RuntimeCall::Balances(polkadot_sdk::pallet_balances::Call::transfer_keep_alive {
          dest,
          value: crate::EXISTENTIAL_DEPOSIT,
        }),
        2 => RuntimeCall::Balances(polkadot_sdk::pallet_balances::Call::transfer_all {
          dest,
          keep_alive: true,
        }),
        3 => RuntimeCall::Assets(polkadot_sdk::pallet_assets::Call::transfer {
          id: asset,
          target: dest,
          amount: 9_000,
        }),
        4 => RuntimeCall::Assets(polkadot_sdk::pallet_assets::Call::transfer_keep_alive {
          id: asset,
          target: dest,
          amount: 9_000,
        }),
        5 => RuntimeCall::Assets(polkadot_sdk::pallet_assets::Call::transfer_all {
          id: asset,
          dest,
          keep_alive: true,
        }),
        6 => RuntimeCall::Assets(polkadot_sdk::pallet_assets::Call::mint {
          id: asset,
          beneficiary: dest,
          amount: 9_000,
        }),
        7 => RuntimeCall::Assets(polkadot_sdk::pallet_assets::Call::force_transfer {
          id: asset,
          source: Address::Id(BOB),
          dest,
          amount: 9_000,
        }),
        8 => RuntimeCall::Assets(polkadot_sdk::pallet_assets::Call::transfer_approved {
          id: asset,
          owner: Address::Id(BOB),
          destination: dest,
          amount: 9_000,
        }),
        _ => unreachable!(),
      };
      assert_ok!(Actors::set_global_circuit_breaker(
        RuntimeOrigin::root(),
        true
      ));
      let extrinsic = signed_extrinsic(&pair, 0, call);
      let root = polkadot_sdk::sp_io::storage::root(polkadot_sdk::sp_runtime::StateVersion::V1);
      // The inventory names block author/import atomicity, not an inner dispatch rollback.
      let result = polkadot_sdk::frame_support::storage::with_transaction_unchecked(|| {
        let result = Executive::apply_extrinsic(extrinsic.clone());
        if result.is_err() {
          polkadot_sdk::frame_support::storage::TransactionOutcome::Rollback(result)
        } else {
          polkadot_sdk::frame_support::storage::TransactionOutcome::Commit(result)
        }
      });
      assert!(
        matches!(
          result,
          Err(
            polkadot_sdk::sp_runtime::transaction_validity::TransactionValidityError::Invalid(
              polkadot_sdk::sp_runtime::transaction_validity::InvalidTransaction::Custom(40)
            )
          )
        ),
        "case {case}: {result:?}"
      );
      assert_eq!(
        polkadot_sdk::sp_io::storage::root(polkadot_sdk::sp_runtime::StateVersion::V1),
        root,
        "case {case}"
      );
      assert_ok!(Actors::set_global_circuit_breaker(
        RuntimeOrigin::root(),
        false
      ));
      let result = Executive::apply_extrinsic(extrinsic);
      assert!(
        matches!(result, Ok(Ok(()))),
        "thawed case {case}: {result:?}"
      );
      assert!(Actors::pending_signal(actor_id));
      assert!(
        Actors::block_resource_state()
          .unwrap()
          .optional_actor_work_halted(),
        "thaw admits user dispatch without reopening Actor service"
      );
    });
  }
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn frozen_producer_xcm_deposit_returns_exact_holding_and_admits_after_thaw() {
  for sourced in [false, true] {
    for surplus in [false, true] {
      seeded_test_ext().execute_with(|| {
        System::set_block_number(1);
        let actor_id = create_user(
          ALICE,
          on_address_event_schedule(SourceFilter::Any, AssetFilter::Any),
          None,
          BoundedVec::try_from(vec![make_step(inert_task())]).unwrap(),
        );
        fund_native(actor_id, 100_000_000_000_000);
        let recipient = account_location(actor_account(actor_id));
        let context = xcm::latest::XcmContext {
          origin: Some(account_location(ALICE)),
          message_id: [89u8; 32],
          topic: None,
        };
        let context = sourced.then_some(&context);
        assert_ok!(Actors::set_global_circuit_breaker(
          RuntimeOrigin::root(),
          true
        ));
        let root = polkadot_sdk::sp_io::storage::root(polkadot_sdk::sp_runtime::StateVersion::V1);
        let asset = native_xcm_asset(5_000);
        let holding = asset_to_holding(asset.clone());
        let returned = if surplus {
          <crate::configs::ActorAwareAssetTransactor as TransactAsset>::deposit_asset_with_surplus(
            holding, &recipient, context,
          )
          .expect_err("frozen XCM deposit refuses")
          .0
        } else {
          <crate::configs::ActorAwareAssetTransactor as TransactAsset>::deposit_asset(
            holding, &recipient, context,
          )
          .expect_err("frozen XCM deposit refuses")
          .0
        };
        assert_eq!(returned.assets_iter().collect::<Vec<_>>(), vec![asset]);
        assert_eq!(
          polkadot_sdk::sp_io::storage::root(polkadot_sdk::sp_runtime::StateVersion::V1),
          root
        );
        assert_ok!(Actors::set_global_circuit_breaker(
          RuntimeOrigin::root(),
          false
        ));
        let admitted = if surplus {
          <crate::configs::ActorAwareAssetTransactor as TransactAsset>::deposit_asset_with_surplus(
            returned, &recipient, context,
          )
          .is_ok()
        } else {
          <crate::configs::ActorAwareAssetTransactor as TransactAsset>::deposit_asset(
            returned, &recipient, context,
          )
          .is_ok()
        };
        assert!(admitted);
        assert!(Actors::pending_signal(actor_id));
      });
    }
  }
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn frozen_ingress_runtime_asset_ops_refuses_temporarily_while_fee_collection_stays_ledger_only() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let actor_id = create_user(
      ALICE,
      on_address_event_schedule(SourceFilter::OwnerOnly, AssetFilter::Any),
      None,
      BoundedVec::try_from(vec![make_step(inert_task())]).unwrap(),
    );
    let destination = actor_account(actor_id);
    assert_ok!(Actors::set_global_circuit_breaker(
      RuntimeOrigin::root(),
      true
    ));
    let root = polkadot_sdk::sp_io::storage::root(polkadot_sdk::sp_runtime::StateVersion::V1);
    assert_eq!(
      TmctolAssetOps::transfer(
        &BOB,
        &destination,
        AssetKind::Native,
        crate::EXISTENTIAL_DEPOSIT
      ),
      Err(pallet_deos_actors::TaskFailure::temporary(
        pallet_deos_actors::Error::<Runtime>::GlobalCircuitBreakerActive
      ))
    );
    assert_eq!(
      polkadot_sdk::sp_io::storage::root(polkadot_sdk::sp_runtime::StateVersion::V1),
      root
    );
    let fee_sink_id = primitives::ecosystem::actor_ids::FEE_SINK_ACTORS_ID;
    let sink = <Runtime as pallet_deos_actors::Config>::FeeSink::get();
    let sink_state = Actors::active_actor_state(fee_sink_id);
    let sink_process = Actors::actor_processes(fee_sink_id);
    let before = native_balance(&sink);
    assert_ok!(TmctolFeeCollector::collect_fee(
      &BOB,
      &sink,
      AssetKind::Native,
      crate::EXISTENTIAL_DEPOSIT
    ));
    assert_eq!(native_balance(&sink), before + crate::EXISTENTIAL_DEPOSIT);
    assert_eq!(Actors::active_actor_state(fee_sink_id), sink_state);
    assert_eq!(Actors::actor_processes(fee_sink_id), sink_process);
    assert!(!Actors::pending_signal(actor_id));
    assert!(Actors::global_circuit_breaker());
  });
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn asset_ops_transfer_notifies_on_address_event_via_runtime_ingress_adapter() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let receiver_amount = 1_000u128;
    let receiver_id = create_user(
      ALICE,
      on_address_event_schedule(SourceFilter::OwnerOnly, AssetFilter::Any),
      None,
      transfer_contract_steps(BOB, AssetKind::Native, receiver_amount),
    );
    let receiver_sovereign = actor_account(receiver_id);
    fund_native(receiver_id, 100_000_000_000_000);
    let sender_id = create_user(
      CHARLIE,
      manual_schedule(),
      None,
      transfer_contract_steps(receiver_sovereign, AssetKind::Native, 5_000),
    );
    let sender_sovereign = actor_account(sender_id);
    let sender_whitelist = BoundedVec::try_from(vec![sender_sovereign]).expect("fits");
    let schedule =
      on_address_event_schedule(SourceFilter::Whitelist(sender_whitelist), AssetFilter::Any);
    assert_ok!(update_actor_contract_partial(
      RuntimeOrigin::signed(ALICE),
      receiver_id,
      (schedule.trigger, schedule.cooldown_blocks, None),
    ));
    fund_native(sender_id, 100_000_000_000_000);
    let bob_before = native_balance(&BOB);
    assert_ok!(Actors::manual_trigger(
      RuntimeOrigin::signed(CHARLIE),
      sender_id
    ));
    run_next_current_idle(Weight::MAX);
    assert_eq!(
      Actors::active_actor_state(receiver_id)
        .expect("receiver exists")
        .identity
        .cycle_nonce,
      0
    );
    let receiver_service = Actors::service_nodes(receiver_id)
      .expect("an address event created during on_idle publishes canonical Service work");
    assert_eq!(receiver_service.eligible_from, 3);
    assert!(Actors::pending_signal(receiver_id));
    run_next_current_idle(Weight::MAX);
    assert_eq!(
      native_balance(&BOB),
      bob_before.saturating_add(receiver_amount)
    );
  });
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn repeated_same_block_transfers_coalesce_to_one_actor_execution() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let actor_id = create_user(
      ALICE,
      on_address_event_schedule(SourceFilter::OwnerOnly, AssetFilter::Any),
      None,
      BoundedVec::try_from(vec![make_step(inert_task())]).expect("execution plan fits"),
    );
    fund_native_via_call(ALICE, actor_id, 100_000_000_000_000);
    fund_native_via_call(ALICE, actor_id, 50_000_000_000_000);
    run_idle(Weight::MAX);
    assert_eq!(
      Actors::active_actor_state(actor_id)
        .expect("actor exists")
        .identity
        .cycle_nonce,
      1,
      "multiple same-block funding events must coalesce into one execution"
    );
  });
}

#[test]
fn system_self_mint_while_running_finishes_one_cycle_without_deferred_signal() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let mint_amount = crate::EXISTENTIAL_DEPOSIT + 1;
    let steps = BoundedVec::try_from(vec![
      make_step(Task::Burn {
        asset: AssetKind::Native,
        amount: AmountResolution::Fixed(1),
      }),
      make_step(Task::Mint {
        asset: AssetKind::Native,
        amount: AmountResolution::Fixed(mint_amount),
      }),
    ])
    .expect("two-Step System plan fits");
    let actor_id = Actors::next_actor_id();
    assert_ok!(Actors::create_system_actor(
      RuntimeOrigin::root(),
      ALICE,
      Mutability::Mutable,
      system_active_contract(
        on_address_event_schedule(SourceFilter::Any, AssetFilter::Any),
        None,
        steps,
      ),
    ));
    let actor = actor_account(actor_id);
    assert_ok!(TmctolAssetOps::mint(&actor, AssetKind::Native, mint_amount));
    assert!(Actors::pending_signal(actor_id));
    run_next_current_idle(Weight::MAX);
    let state = Actors::active_actor_state(actor_id).expect("System prefix survives");
    assert_eq!(
      state.hot.cycle_state,
      pallet_deos_actors::CycleState::Running
    );
    assert!(!state.hot.pending_signal);
    let run = state.run_state.expect("real Burn prefix retains Run");
    assert_eq!(run.cursor, 1);
    assert_eq!(run.cycle_nonce, 1);
    let before = native_balance(&actor);
    let sink = <Runtime as pallet_deos_actors::Config>::FeeSink::get();
    let sink_before = native_balance(&sink);
    run_next_current_idle(Weight::MAX);
    let state = Actors::active_actor_state(actor_id).expect("System Mint completes");
    assert_eq!(native_balance(&actor), before + mint_amount);
    assert_eq!(native_balance(&sink), sink_before);
    assert_eq!(state.hot.cycle_state, pallet_deos_actors::CycleState::Idle);
    assert_eq!(state.identity.cycle_nonce, 1);
    assert!(!state.hot.pending_signal);
    assert!(state.run_state.is_none());
    assert!(!pallet_deos_actors::ServiceNodes::<Runtime>::contains_key(
      actor_id
    ));
    assert_eq!(
      pallet_deos_actors::ActorProcesses::<Runtime>::get(actor_id)
        .expect("completed Idle Actor retains its process")
        .residence,
      None,
    );
    assert!(matches!(
      pallet_deos_actors::ActorProcesses::<Runtime>::get(actor_id).unwrap().status,
      pallet_deos_actors::ProcessStatus::Disabled(disablement)
      if disablement.cause == pallet_deos_actors::ProcessDisableCause::Protocol
        && disablement.revival_authority == pallet_deos_actors::ProcessRevivalAuthority::Protocol
        && disablement.basis == pallet_deos_actors::SuspendedProcessBasis::Idle
    ));
    assert_eq!(
      actor_events()
        .iter()
        .filter(|event| matches!(event,
          Event::MintExecuted { actor_id: id, cycle_nonce: 1, step_index: 1,
            asset: AssetKind::Native, amount } if *id == actor_id && *amount == mint_amount
        ))
        .count(),
      1
    );
    run_next_current_idle(Weight::MAX);
    let state = Actors::active_actor_state(actor_id).expect("Actor remains Idle after own Mint");
    assert_eq!(state.identity.cycle_nonce, 1);
    assert!(!state.hot.pending_signal);
    assert!(state.run_state.is_none());
    assert_eq!(native_balance(&actor), before + mint_amount);
  });
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn mint_to_actor_sovereign_notifies_source_less_certified_ingress() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let receiver = create_user(
      ALICE,
      on_address_event_schedule(SourceFilter::Any, AssetFilter::Any),
      None,
      BoundedVec::try_from(vec![make_step(inert_task())]).expect("plan fits"),
    );
    let receiver_sovereign = actor_account(receiver);
    let before = native_balance(&receiver_sovereign);
    // A certified Mint to an Actors sovereign destination (the Actors Mint task calls
    // the same adapter) must create the value and notify source-less ingress.
    assert_ok!(TmctolAssetOps::mint(
      &receiver_sovereign,
      AssetKind::Native,
      10_000,
    ));
    assert_eq!(
      native_balance(&receiver_sovereign),
      before
        .saturating_add(10_000)
        .saturating_sub(address_event_trigger_fee()),
      "mint creates value and the sovereign independently pays Trigger materialization"
    );
    assert!(
      Actors::pending_signal(receiver),
      "Mint to an Actors sovereign must notify source-less certified ingress"
    );
  });
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn same_block_funding_signals_coalesce_to_one_actor_execution() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let actor_id = create_user(
      ALICE,
      on_address_event_schedule(SourceFilter::OwnerOnly, AssetFilter::Any),
      None,
      BoundedVec::try_from(vec![make_step(inert_task())]).expect("execution plan fits"),
    );
    fund_native(actor_id, 100_000_000_000_000);
    fund_native_via_call(ALICE, actor_id, 50_000_000_000_000);
    run_idle(Weight::MAX);
    assert_eq!(
      Actors::active_actor_state(actor_id)
        .expect("actor exists")
        .identity
        .cycle_nonce,
      1,
      "manual and funding readiness must share one live queue membership"
    );
  });
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn runtime_rejects_self_transfer_before_contract_replacement() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let actor_id = create_user(
      ALICE,
      on_address_event_schedule(SourceFilter::Any, AssetFilter::Any),
      None,
      BoundedVec::try_from(vec![make_step(inert_task())]).expect("execution plan fits"),
    );
    let before = Actors::active_actor_state(actor_id).expect("actor exists");
    let before_encoded = before.encode();
    assert_noop!(
      update_actor_contract_partial!(
        RuntimeOrigin::signed(ALICE),
        actor_id,
        transfer_contract_steps(
          before.identity.sovereign_account.clone(),
          AssetKind::Native,
          1_000,
        ),
        None,
      ),
      Error::<Runtime>::SelfTransferNotAllowed
    );
    assert_eq!(
      Actors::active_actor_state(actor_id).map(|state| state.encode()),
      Some(before_encoded)
    );
  });
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn circular_actor_graph_cannot_reexecute_an_actor_in_the_same_block() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let event_schedule = on_address_event_schedule(SourceFilter::Any, AssetFilter::Any);
    let actor_a = create_user(
      ALICE,
      event_schedule.clone(),
      None,
      BoundedVec::try_from(vec![make_step(inert_task())]).expect("execution plan fits"),
    );
    let actor_a_account = actor_account(actor_a);
    let actor_b = create_user(
      CHARLIE,
      event_schedule,
      None,
      transfer_contract_steps(actor_a_account, AssetKind::Native, 1_000),
    );
    let actor_b_account = actor_account(actor_b);
    assert_ok!(update_actor_contract_partial!(
      RuntimeOrigin::signed(ALICE),
      actor_a,
      transfer_contract_steps(actor_b_account, AssetKind::Native, 1_000),
      None,
    ));
    System::set_block_number(2);
    for (owner, actor_id) in [(ALICE, actor_a), (CHARLIE, actor_b)] {
      assert_ok!(update_actor_contract_partial!(
        RuntimeOrigin::signed(owner.clone()),
        actor_id,
        FundingSourcePolicy::AnyVerifiedIngress,
      ));
      fund_native_via_call(owner, actor_id, 100_000_000_000_000);
    }
    assert_eq!(
      Actors::service_nodes(actor_a)
        .expect("actor A owns funded service")
        .eligible_from,
      3
    );
    assert_eq!(
      Actors::service_nodes(actor_b)
        .expect("actor B owns funded service")
        .eligible_from,
      3
    );

    System::set_block_number(3);
    Actors::on_initialize(3);
    run_current_idle(Weight::MAX);
    assert_eq!(
      Actors::active_actor_state(actor_a)
        .expect("actor A exists")
        .identity
        .cycle_nonce,
      1
    );
    assert_eq!(
      Actors::active_actor_state(actor_b)
        .expect("actor B exists")
        .identity
        .cycle_nonce,
      1
    );
    assert_eq!(
      Actors::service_nodes(actor_a)
        .expect("B triggering already-serviced A creates next-block work")
        .eligible_from,
      4
    );
    assert!(
      Actors::actor_hot(actor_a)
        .expect("actor A hot state")
        .queue_ticket
        .is_none()
    );

    System::set_block_number(4);
    Actors::on_initialize(4);
    run_current_idle(Weight::MAX);
    assert_eq!(
      Actors::active_actor_state(actor_a)
        .expect("actor A exists")
        .identity
        .cycle_nonce,
      2
    );
    assert_eq!(
      Actors::active_actor_state(actor_b)
        .expect("actor B exists")
        .identity
        .cycle_nonce,
      1,
      "A-triggered recursive work for B must remain at B+1"
    );
    assert_eq!(
      Actors::service_nodes(actor_b)
        .expect("A publishes B for the following block")
        .eligible_from,
      5
    );
  });
}

#[test]
fn actor_observation_provider_maps_oracle_state_without_concrete_pallet_dependency() {
  seeded_test_ext().execute_with(|| {
    let asset_in = AssetKind::Native;
    let asset_out = AssetKind::Local(ASSET_A);
    let feed = crate::configs::oracle_config::deos_router_pool_feed(asset_in, asset_out);
    assert_eq!(
      <crate::configs::actor_config::TmctolObservationProvider as pallet_deos_actors::ObservationProvider<
        primitives::OracleFeedId,
        crate::BlockNumber,
      >>::observe(&feed, 0, 10),
      pallet_deos_actors::ScalarObservationState::Unavailable
    );
    assert_ok!(crate::configs::oracle_config::ensure_deos_router_pool_feeds(asset_in, asset_out,));
    assert_eq!(
      <crate::configs::actor_config::TmctolObservationProvider as pallet_deos_actors::ObservationProvider<
        primitives::OracleFeedId,
        crate::BlockNumber,
      >>::observe(&feed, 0, 10),
      pallet_deos_actors::ScalarObservationState::Uninitialized
    );
    System::set_block_number(1);
    publish_deos_router_observation(asset_in, asset_out, 50);
    assert_eq!(
      <crate::configs::actor_config::TmctolObservationProvider as pallet_deos_actors::ObservationProvider<
        primitives::OracleFeedId,
        crate::BlockNumber,
      >>::observe(&feed, 1, 10),
      pallet_deos_actors::ScalarObservationState::Fresh {
        value: 50,
        observed_at: 1,
      }
    );
    System::set_block_number(12);
    assert_eq!(
      <crate::configs::actor_config::TmctolObservationProvider as pallet_deos_actors::ObservationProvider<
        primitives::OracleFeedId,
        crate::BlockNumber,
      >>::observe(&feed, 12, 10),
      pallet_deos_actors::ScalarObservationState::Stale
    );
  });
}

#[test]
fn router_fee_routing_notifies_burn_actor_via_runtime_ingress_adapter() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let burn_actor_id = primitives::ecosystem::actor_ids::BURN_ACTOR_ID;
    let schedule = on_address_event_schedule(SourceFilter::Any, AssetFilter::Any);
    assert_ok!(update_actor_contract_partial(
      RuntimeOrigin::root(),
      burn_actor_id,
      (schedule.trigger, schedule.cooldown_blocks, None),
    ));
    System::set_block_number(2);
    assert_ok!(update_actor_contract_partial!(
      RuntimeOrigin::root(),
      burn_actor_id,
      transfer_contract_steps(BOB, AssetKind::Native, 777),
      None,
    ));
    let bob_before = native_balance(&BOB);
    assert_ok!(
      crate::configs::deos_router_config::FeeManagerImpl::<Runtime>::route_fee(
        &ALICE,
        AssetKind::Native,
        10_000,
      )
    );
    run_idle(Weight::MAX);
    assert_eq!(native_balance(&BOB), bob_before.saturating_add(777));
  });
}

#[test]
fn deos_sovereign_account_policy_reserves_genesis_custody_accounts() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    // Every genesis System Actors custody account (including the Fee Sink) is host-reserved by
    // DeosSovereignAccountPolicy; a hashed sovereign derivation can never alias them.
    let ids = primitives::ecosystem::actor_ids::BURN_ACTOR_ID
      ..=primitives::ecosystem::actor_ids::NATIVE_STAKING_LIQUIDITY_ACTOR_ID;
    for id in ids {
      let sovereign = crate::Actors::sovereign_account_id_system(id);
      assert!(
        crate::configs::actor_config::DeosSovereignAccountPolicy::is_reserved(&sovereign),
        "genesis System Actors id {id} sovereign must be reserved"
      );
    }
    // A User-slot derived sovereign is not reserved, so ordinary creation remains admissible.
    let slot = 200u8;
    let user_sovereign = crate::Actors::sovereign_account_id(&ALICE, slot);
    assert!(
      !crate::configs::actor_config::DeosSovereignAccountPolicy::is_reserved(&user_sovereign)
    );
  });
}

#[test]
fn genesis_system_locator_is_recoverable_after_close_through_reattachment() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    // A genesis System locator (the Fee Sink) is host-reserved for fresh derivation
    // but MUST be recoverable by reattaching a fresh actor to its exact registered
    // Vacant locator after close: context-aware reservation.
    let fee_sink_id = primitives::ecosystem::actor_ids::FEE_SINK_ACTORS_ID;
    let sovereign = crate::Actors::sovereign_account_id_system(fee_sink_id);
    let original_sovereign_balance_before = Balances::free_balance(&sovereign);
    let preserved = crate::EXISTENTIAL_DEPOSIT.saturating_mul(777);
    let _ = <Balances as Currency<crate::AccountId>>::deposit_creating(&sovereign, preserved);
    let original_identity = Actors::actor_identity(fee_sink_id).expect("genesis identity");
    let _original_nonce = original_identity.cycle_nonce;

    assert_ok!(Actors::close_actor(RuntimeOrigin::root(), fee_sink_id));
    assert_eq!(
      crate::Actors::system_sovereigns(fee_sink_id),
      Some(pallet_deos_actors::SystemSovereignState::Vacant)
    );

    // Reattachment to the exact registered Vacant locator is allowed even though the
    // account belongs to the genesis System custody range.
    let fresh_id = crate::Actors::next_actor_id();
    assert_ok!(Actors::create_system_actor_at_sovereign_id(
      RuntimeOrigin::root(),
      fee_sink_id,
      ALICE,
      Mutability::Mutable,
      system_active_contract(
        manual_schedule(),
        None,
        transfer_contract_steps(BOB, AssetKind::Native, 1),
      ),
    ));
    let fresh = Actors::active_actor_state(fresh_id).expect("fresh Fee Sink identity");
    assert_ne!(fresh_id, fee_sink_id);
    assert_eq!(fresh.identity.sovereign_account, sovereign);
    // Reattachment mints a fresh identity with a fresh nonce sequence (zero), never
    // inheriting the closed actor's nonce or run state.
    assert_eq!(
      fresh.identity.cycle_nonce, 0,
      "reattachment resets the nonce"
    );
    assert_eq!(
      Balances::free_balance(&sovereign),
      preserved + original_sovereign_balance_before,
      "reattachment preserves residual custody balances"
    );
  });
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn user_exact_slot_recovery_reuses_residual_runtime_custody() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let slot = 200u8;
    let steps = transfer_contract_steps(BOB, AssetKind::Native, 333);
    prefund_user_sovereign(&ALICE, slot, &steps);
    let first_id = Actors::next_actor_id();
    assert_ok!(Actors::create_user_actor_at_slot(
      RuntimeOrigin::signed(ALICE),
      slot,
      Mutability::Mutable,
      user_active_contract(manual_schedule(), None, steps.clone()),
    ));
    let sovereign = Actors::sovereign_account_id(&ALICE, slot);
    let residual = 10_000_000_000_000u128;
    let _ = <Balances as Currency<crate::AccountId>>::deposit_creating(&sovereign, residual);
    let preserved = Balances::free_balance(&sovereign);

    assert_ok!(Actors::close_actor(RuntimeOrigin::signed(ALICE), first_id));
    assert_eq!(Balances::free_balance(&sovereign), preserved);

    let fresh_id = Actors::next_actor_id();
    assert_ok!(Actors::create_user_actor_at_slot(
      RuntimeOrigin::signed(ALICE),
      slot,
      Mutability::Mutable,
      user_active_contract(manual_schedule(), None, steps),
    ));
    let fresh = Actors::active_actor_state(fresh_id).expect("fresh User identity exists");
    assert_ne!(fresh_id, first_id);
    assert_eq!(fresh.identity.sovereign_account, sovereign);
    assert_eq!(fresh.identity.cycle_nonce, 0);
    assert_eq!(Balances::free_balance(&sovereign), preserved);

    let bob_before = Balances::free_balance(BOB);
    assert_ok!(Actors::manual_trigger(
      RuntimeOrigin::signed(ALICE),
      fresh_id
    ));
    run_idle(Weight::MAX);
    assert_eq!(Balances::free_balance(BOB), bob_before.saturating_add(333));
    assert!(Balances::free_balance(&sovereign) < preserved);
  });
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn ingress_adapter_without_source_matches_any_source_filter() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let receiver_id = create_user(
      ALICE,
      on_address_event_schedule(SourceFilter::Any, AssetFilter::Any),
      None,
      transfer_contract_steps(BOB, AssetKind::Native, 333),
    );
    let receiver_sovereign = actor_account(receiver_id);
    fund_native(receiver_id, 100_000_000_000_000);
    let bob_before = native_balance(&BOB);
    assert_ok!(RuntimeAddressEventIngress::on_inbound_without_source(
      &receiver_sovereign,
      AssetKind::Native,
      5_000,
    ));
    run_idle(Weight::MAX);
    assert_eq!(native_balance(&BOB), bob_before.saturating_add(333));
  });
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn ingress_adapter_without_source_is_ignored_by_owner_only_filter() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let receiver_id = create_user(
      ALICE,
      on_address_event_schedule(SourceFilter::OwnerOnly, AssetFilter::Any),
      None,
      transfer_contract_steps(BOB, AssetKind::Native, 333),
    );
    let receiver_sovereign = actor_account(receiver_id);
    fund_native(receiver_id, 100_000_000_000_000);
    let bob_before = native_balance(&BOB);
    assert_ok!(RuntimeAddressEventIngress::on_inbound_without_source(
      &receiver_sovereign,
      AssetKind::Native,
      5_000,
    ));
    run_idle(Weight::MAX);
    assert_eq!(native_balance(&BOB), bob_before);
  });
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn transfer_ingress_updates_live_system_balance_without_pause_resume() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let steps = BoundedVec::try_from(vec![make_step(Task::Transfer {
      to: BOB,
      asset: AssetKind::Native,
      amount: AmountResolution::Percent(Perbill::from_percent(50)),
    })])
    .expect("steps fits");
    let target_id = create_system(ALICE, manual_schedule(), None, steps);
    assert_ok!(update_actor_contract_partial!(
      RuntimeOrigin::signed(ALICE),
      target_id,
      FundingSourcePolicy::AnyVerifiedIngress
    ));
    fund_native_via_call(ALICE, target_id, 10_000_000_000_000);
    assert_ok!(Actors::manual_trigger(
      RuntimeOrigin::signed(ALICE),
      target_id
    ));
    run_idle_until_cycle_nonce(target_id, 1);
    System::set_block_number(2);
    assert_ok!(Actors::manual_trigger(
      RuntimeOrigin::signed(ALICE),
      target_id
    ));
    run_idle_until_cycle_nonce(target_id, 2);
    System::set_block_number(3);
    assert_ok!(Actors::manual_trigger(
      RuntimeOrigin::signed(ALICE),
      target_id
    ));
    run_idle_until_cycle_nonce(target_id, 3);
    let instance = Actors::active_actor_state(target_id).expect("Actors exists");
    assert_eq!(
      instance.hot.lifecycle,
      pallet_deos_actors::ActiveLifecycle::Active
    );
    let target_sovereign = actor_account(target_id);
    let balance_before_refill = native_balance(&target_sovereign);
    let refill_amount = 8_000_000_000_000u128;
    let sender_id = create_user(
      CHARLIE,
      manual_schedule(),
      None,
      transfer_contract_steps(target_sovereign, AssetKind::Native, refill_amount),
    );
    fund_native(sender_id, 100_000_000_000_000);
    assert_ok!(Actors::manual_trigger(
      RuntimeOrigin::signed(CHARLIE),
      sender_id
    ));
    run_idle(Weight::MAX);
    System::set_block_number(System::block_number().saturating_add(1));
    run_idle(Weight::MAX);
    assert_eq!(
      native_balance(&actor_account(target_id)),
      balance_before_refill.saturating_add(refill_amount)
    );
    assert!(!has_actor_event(|event| {
      matches!(event, Event::ActorResumed { actor_id: id } if *id == target_id)
    }));
  });
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn xcm_ingress_with_source_triggers_owner_only_on_address_event() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let amount = 444u128;
    let actor_id = create_user(
      ALICE,
      on_address_event_schedule(SourceFilter::OwnerOnly, AssetFilter::Any),
      None,
      transfer_contract_steps(BOB, AssetKind::Native, amount),
    );
    let sovereign = actor_account(actor_id);
    fund_native(actor_id, 100_000_000_000_000);
    let bob_before = native_balance(&BOB);
    let recipient = account_location(sovereign.clone());
    let origin = account_location(ALICE);
    let context = xcm::latest::XcmContext {
      origin: Some(origin),
      message_id: [7u8; 32],
      topic: None,
    };
    let asset = native_xcm_asset(5_000);
    assert!(
      <crate::configs::ActorAwareAssetTransactor as TransactAsset>::deposit_asset(
        asset_to_holding(asset),
        &recipient,
        Some(&context),
      )
      .is_ok()
    );
    run_idle(Weight::MAX);
    assert_eq!(native_balance(&BOB), bob_before.saturating_add(amount));
  });
}

#[test]
fn system_runtime_policy_defaults_deny_signals_for_signed_internal_and_xcm_provenance() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let steps = BoundedVec::try_from(vec![make_step(Task::Transfer {
      to: BOB,
      asset: AssetKind::Native,
      amount: AmountResolution::Percent(Perbill::one()),
    })])
    .expect("execution plan fits");
    let actor_id = create_system(ALICE, manual_schedule(), None, steps);
    let sovereign = actor_account(actor_id);
    let recipient = account_location(sovereign.clone());
    let sourced_amount = 10_000_000_000_000;
    let context = xcm::latest::XcmContext {
      origin: Some(account_location(ALICE)),
      message_id: [6u8; 32],
      topic: None,
    };
    assert!(
      <crate::configs::ActorAwareAssetTransactor as TransactAsset>::deposit_asset(
        asset_to_holding(native_xcm_asset(sourced_amount)),
        &recipient,
        Some(&context),
      )
      .is_ok()
    );
    let source_less_amount = 7_000_000_000_000;
    assert!(
      <crate::configs::ActorAwareAssetTransactor as TransactAsset>::deposit_asset(
        asset_to_holding(native_xcm_asset(source_less_amount)),
        &recipient,
        None,
      )
      .is_ok()
    );
    assert_ok!(Actors::notify_address_event(
      actor_id,
      AssetKind::Native,
      3_000,
      &ALICE
    ));
    assert_ok!(Actors::notify_internal_address_event(
      actor_id,
      AssetKind::Native,
      4_000,
      &ALICE
    ));
    assert_eq!(
      native_balance(&sovereign),
      sourced_amount.saturating_add(source_less_amount)
    );
    assert!(!Actors::pending_signal(actor_id));
  });
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn xcm_source_less_deposit_ignores_legacy_scheduler_exhaustion() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let actor_id = create_user(
      ALICE,
      on_address_event_schedule(SourceFilter::Any, AssetFilter::Any),
      None,
      transfer_contract_steps(BOB, AssetKind::Native, 1),
    );
    let sovereign = actor_account(actor_id);
    let recipient = account_location(sovereign.clone());
    // Retained paged-FIFO ticket exhaustion cannot close the destination Actor or
    // prevent canonical Service publication after either XCM deposit path.
    assert_eq!(pallet_deos_actors::ActorReadyOccupancy::<Runtime>::get(), 0);
    pallet_deos_actors::ActorReadyHead::<Runtime>::put(u64::MAX);
    pallet_deos_actors::ActorReadyTail::<Runtime>::put(u64::MAX);
    let before = native_balance(&sovereign);
    let asset = native_xcm_asset(5_000);
    assert_ok!(
      <crate::configs::ActorAwareAssetTransactor as TransactAsset>::deposit_asset(
        asset_to_holding(asset.clone()),
        &recipient,
        None,
      )
    );
    assert_eq!(
      native_balance(&sovereign),
      before
        .saturating_add(5_000)
        .saturating_sub(address_event_trigger_fee()),
      "source-less deposit commits while useful readiness pays its Trigger fee"
    );
    assert!(Actors::active_actor_state(actor_id).is_some());
    assert!(Actors::pending_signal(actor_id));
    assert!(pallet_deos_actors::ActorControlLocators::<Runtime>::get(actor_id).is_none());

    assert_ok!(
      <crate::configs::ActorAwareAssetTransactor as TransactAsset>::deposit_asset_with_surplus(
        asset_to_holding(asset.clone()),
        &recipient,
        None,
      )
    );
    assert_eq!(
      native_balance(&sovereign),
      before
        .saturating_add(10_000)
        .saturating_sub(address_event_trigger_fee()),
      "latched surplus deposit commits without a redundant Trigger fee"
    );
    assert!(Actors::active_actor_state(actor_id).is_some());
    assert!(Actors::pending_signal(actor_id));
    assert!(pallet_deos_actors::ActorControlLocators::<Runtime>::get(actor_id).is_none());
  });
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn xcm_native_deposit_sees_arriving_fees_and_rolls_back_late_ingress_refusal() {
  for sourced in [false, true] {
    for surplus in [false, true] {
      for refuse_placement in [false, true] {
        seeded_test_ext().execute_with(|| {
          System::set_block_number(1);
          let actor_id = create_user(
            ALICE,
            on_address_event_schedule(SourceFilter::Any, AssetFilter::Any),
            None,
            transfer_contract_steps(BOB, AssetKind::Native, 1),
          );
          let sovereign = actor_account(actor_id);
          let floor = <Runtime as pallet_deos_actors::Config>::MinUserBalance::get();
          assert_ok!(Balances::force_set_balance(
            RuntimeOrigin::root(),
            polkadot_sdk::sp_runtime::MultiAddress::Id(sovereign.clone()),
            floor,
          ));
          if refuse_placement {
            pallet_deos_actors::ServiceHeader::<Runtime>::mutate(|header| {
              header.count = u32::MAX;
            });
          }
          let recipient = account_location(sovereign.clone());
          let context = xcm::latest::XcmContext {
            origin: Some(account_location(ALICE)),
            message_id: [90u8; 32],
            topic: None,
          };
          let context = sourced.then_some(&context);
          let amount = address_event_trigger_fee();
          assert!(amount > 0);
          let issuance_before = Balances::total_issuance();
          let holding = AssetsInHolding::new_from_fungible_credit(
            xcm::latest::AssetId(xcm::latest::Location::here()),
            Box::new(<Balances as polkadot_sdk::frame_support::traits::fungible::Balanced<
              AccountId,
            >>::issue(amount)),
          );
          let fee_sink = <Runtime as pallet_deos_actors::Config>::FeeSink::get();
          let sink_before = Balances::free_balance(&fee_sink);
          let root_before = polkadot_sdk::sp_io::storage::root(crate::VERSION.state_version());
          let result = if surplus {
            <crate::configs::ActorAwareAssetTransactor as TransactAsset>::deposit_asset_with_surplus(
              holding, &recipient, context,
            )
            .map(|weight| assert_eq!(weight, Weight::zero()))
          } else {
            <crate::configs::ActorAwareAssetTransactor as TransactAsset>::deposit_asset(
              holding, &recipient, context,
            )
          };
          if refuse_placement {
            let (returned, error) = result.expect_err("late Service publication must refuse");
            assert_eq!(error, xcm::latest::Error::FailedToTransactAsset(if sourced {
              "Actors funding precommit failed"
            } else {
              "Actors ingress precommit failed"
            }));
            assert_eq!(returned.assets_iter().collect::<Vec<_>>(), vec![native_xcm_asset(amount)]);
            assert_eq!(
              polkadot_sdk::sp_io::storage::root(crate::VERSION.state_version()),
              root_before,
              "late ingress refusal restores the ledger, fee, events and Actor authority",
            );
            assert_eq!(Balances::total_issuance(), issuance_before + amount);
            drop(returned);
            assert_eq!(Balances::total_issuance(), issuance_before);
          } else {
            assert_ok!(result);
            assert_eq!(Balances::free_balance(&sovereign), floor);
            assert_eq!(Balances::free_balance(&fee_sink), sink_before + amount);
            assert_eq!(Balances::total_issuance(), issuance_before + amount);
            assert!(Actors::pending_signal(actor_id));
            assert_eq!(
              pallet_deos_actors::ServiceNodes::<Runtime>::get(actor_id)
                .expect("funded ingress publishes one Pending member")
                .eligible_from,
              2,
            );
          }
        });
      }
    }
  }
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn xcm_foreign_deposit_refusal_preserves_both_ledgers_and_credit_issuance() {
  for sourced in [false, true] {
    for surplus in [false, true] {
      seeded_test_ext().execute_with(|| {
        System::set_block_number(1);
        let location = xcm::latest::Location::parent();
        assert_ok!(crate::AssetRegistry::register_foreign_asset(
          RuntimeOrigin::root(),
          location.clone(),
          primitives::assets::CurrencyMetadata {
            name: b"Relay Reserve".to_vec(),
            symbol: b"RLY".to_vec(),
            decimals: 12,
          },
          1,
          true,
        ));
        let asset_id = crate::AssetRegistry::location_to_asset(location.clone()).unwrap();
        let actor_id = create_user(
          ALICE,
          on_address_event_schedule(SourceFilter::Any, AssetFilter::Any),
          None,
          transfer_contract_steps(BOB, AssetKind::Native, 1),
        );
        fund_native(actor_id, address_event_trigger_fee());
        let sovereign = actor_account(actor_id);
        let recipient = account_location(sovereign.clone());
        let context = xcm::latest::XcmContext {
          origin: Some(account_location(ALICE)),
          message_id: [91u8; 32],
          topic: None,
        };
        let context = sourced.then_some(&context);
        pallet_deos_actors::ServiceHeader::<Runtime>::mutate(|header| {
          header.count = u32::MAX;
        });
        let amount = 100;
        let issuance_before = Assets::total_issuance(asset_id);
        let native_issuance = Balances::total_issuance();
        let holding = AssetsInHolding::new_from_fungible_credit(
          xcm::latest::AssetId(location.clone()),
          Box::new(
            <Assets as polkadot_sdk::frame_support::traits::fungibles::Balanced<AccountId>>::issue(
              asset_id, amount,
            ),
          ),
        );
        let root = polkadot_sdk::sp_io::storage::root(crate::VERSION.state_version());
        let result = if surplus {
          <crate::configs::ActorAwareAssetTransactor as TransactAsset>::deposit_asset_with_surplus(
            holding, &recipient, context,
          )
          .map(|_| ())
        } else {
          <crate::configs::ActorAwareAssetTransactor as TransactAsset>::deposit_asset(
            holding, &recipient, context,
          )
        };
        let (returned, error) =
          result.expect_err("foreign deposit must propagate late ingress refusal");
        assert_eq!(
          error,
          xcm::latest::Error::FailedToTransactAsset(if sourced {
            "Actors funding precommit failed"
          } else {
            "Actors ingress precommit failed"
          })
        );
        assert_eq!(
          returned.assets_iter().collect::<Vec<_>>(),
          vec![xcm::latest::Asset {
            id: xcm::latest::AssetId(location),
            fun: xcm::latest::Fungibility::Fungible(amount),
          }]
        );
        assert_eq!(
          polkadot_sdk::sp_io::storage::root(crate::VERSION.state_version()),
          root
        );
        assert_eq!(Assets::total_issuance(asset_id), issuance_before + amount);
        assert_eq!(Balances::total_issuance(), native_issuance);
        drop(returned);
        assert_eq!(Assets::total_issuance(asset_id), issuance_before);
        assert_eq!(Balances::total_issuance(), native_issuance);
      });
    }
  }
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn xcm_deposit_overflow_preserves_state_and_exact_holding() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let actor_id = create_user(
      ALICE,
      on_address_event_schedule(SourceFilter::Any, AssetFilter::Any),
      None,
      transfer_contract_steps(BOB, AssetKind::Native, 1),
    );
    let sovereign = actor_account(actor_id);
    assert_ok!(Balances::force_set_balance(
      RuntimeOrigin::root(),
      polkadot_sdk::sp_runtime::MultiAddress::Id(sovereign.clone()),
      u128::MAX,
    ));
    let recipient = account_location(sovereign);
    let root_before =
      polkadot_sdk::sp_io::storage::root(polkadot_sdk::sp_runtime::StateVersion::V1);
    let asset = native_xcm_asset(1);
    let result = <crate::configs::ActorAwareAssetTransactor as TransactAsset>::deposit_asset(
      asset_to_holding(asset.clone()),
      &recipient,
      None,
    );
    let Err((returned, _)) = result else {
      panic!("ledger overflow must reject the deposit");
    };
    assert_eq!(returned.assets_iter().collect::<Vec<_>>(), vec![asset]);
    assert_eq!(
      polkadot_sdk::sp_io::storage::root(polkadot_sdk::sp_runtime::StateVersion::V1),
      root_before,
      "deposit refusal preserves Actor state, events, ledger, and holding"
    );
  });
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn xcm_ingress_without_source_is_ignored_for_owner_only() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let amount = 444u128;
    let actor_id = create_user(
      ALICE,
      on_address_event_schedule(SourceFilter::OwnerOnly, AssetFilter::Any),
      None,
      transfer_contract_steps(BOB, AssetKind::Native, amount),
    );
    let sovereign = actor_account(actor_id);
    fund_native(actor_id, 100_000_000_000_000);
    let bob_before = native_balance(&BOB);
    let recipient = account_location(sovereign);
    let asset = native_xcm_asset(5_000);
    assert!(
      <crate::configs::ActorAwareAssetTransactor as TransactAsset>::deposit_asset(
        asset_to_holding(asset),
        &recipient,
        None,
      )
      .is_ok()
    );
    run_idle(Weight::MAX);
    assert_eq!(native_balance(&BOB), bob_before);
  });
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn xcm_mixed_ingress_single_deposit_triggers_single_cycle() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let amount = 444u128;
    let actor_id = create_user(
      ALICE,
      on_address_event_schedule(SourceFilter::Any, AssetFilter::Any),
      None,
      transfer_contract_steps(BOB, AssetKind::Native, amount),
    );
    let sovereign = actor_account(actor_id);
    fund_native(actor_id, 100_000_000_000_000);
    let bob_before = native_balance(&BOB);
    let recipient = account_location(sovereign);
    let origin = account_location(ALICE);
    let context = xcm::latest::XcmContext {
      origin: Some(origin),
      message_id: [9u8; 32],
      topic: None,
    };
    let asset = native_xcm_asset(5_000);
    assert!(
      <crate::configs::ActorAwareAssetTransactor as TransactAsset>::deposit_asset(
        asset_to_holding(asset),
        &recipient,
        Some(&context),
      )
      .is_ok()
    );
    run_idle(Weight::MAX);
    run_idle(Weight::MAX);
    let instance = Actors::active_actor_state(actor_id).expect("Actors exists");
    assert_eq!(instance.identity.cycle_nonce, 1);
    assert_eq!(native_balance(&BOB), bob_before.saturating_add(amount));
  });
}

// --- Actors Platform: Scheduling & Budget ---

#[test]
fn mandatory_base_pass_executes_independently_of_later_idle_budget() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let actor_id = create_system(
      ALICE,
      manual_schedule(),
      None,
      transfer_contract_steps(BOB, AssetKind::Native, 1),
    );
    fund_native(actor_id, 1_000_000_000_000);
    assert_ok!(Actors::manual_trigger(
      RuntimeOrigin::signed(ALICE),
      actor_id
    ));
    System::set_block_number(2);
    run_idle(Weight::zero());
    let instance = Actors::active_actor_state(actor_id).expect("Actors exists");
    assert_eq!(instance.identity.cycle_nonce, 1);
    assert!(!instance.hot.pending_signal);
  });
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn underfunded_manual_trigger_preserves_runtime_user_process() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let heavy_task = Task::RemoveLiquidity {
      lp_asset: AssetKind::Local(ASSET_A),
      asset_a: AssetKind::Local(1),
      asset_b: AssetKind::Local(2),
      lp_amount: AmountResolution::Fixed(1),
      min_amount_a: 1,
      min_amount_b: 1,
    };
    let step = make_step(heavy_task.clone());
    let steps = BoundedVec::try_from(vec![step.clone(), step.clone(), step]).expect("steps fits");
    let fee_envelope = Actors::attempt_fee_envelope(ActorType::User, &steps, 0)
      .expect("runtime plan has a checked fee envelope");
    let min_balance = <Runtime as pallet_deos_actors::Config>::MinUserBalance::get();
    assert!(
      fee_envelope.total < min_balance,
      "reference Weight-derived fee should remain below MinUserBalance"
    );
    let prefunded = user_prefunding_requirement(&steps);
    let actor_id = create_user(ALICE, manual_schedule(), None, steps);
    deplete_user_sovereign(actor_id, prefunded);
    fund_native(actor_id, min_balance.saturating_sub(1));
    assert_noop!(
      Actors::manual_trigger(RuntimeOrigin::signed(ALICE), actor_id),
      Error::<Runtime>::InsufficientFee
    );
    let state = Actors::active_actor_state(actor_id).expect("process remains live");
    assert!(!state.hot.pending_signal);
    assert!(state.hot.queue_ticket.is_none());
    assert!(!has_actor_event(|event| matches!(
      event,
      Event::ActorClosed { actor_id: id, .. } if *id == actor_id
    )));
  });
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn scheduler_fifo_order_is_deterministic_across_actor_types() {
  let cases = [(2u32, 2u32), (3u32, 3u32), (4u32, 2u32)];
  for (system_count, user_count) in cases {
    let run_case = || -> (alloc::vec::Vec<ActorId>, alloc::vec::Vec<ActorId>) {
      seeded_test_ext().execute_with(|| {
        System::set_block_number(1);
        let schedule = Schedule {
          trigger: Trigger::cadenced(1),
          cooldown_blocks: 0,
        };
        let steps = BoundedVec::try_from(vec![make_step(inert_task())]).expect("steps fits");
        let mut tracked: alloc::vec::Vec<ActorId> = alloc::vec::Vec::new();
        for _ in 0..system_count {
          tracked.push(create_system(ALICE, schedule.clone(), None, steps.clone()));
        }
        for _ in 0..user_count {
          let user_id = create_user(ALICE, schedule.clone(), None, steps.clone());
          fund_native(user_id, 100_000_000_000);
          tracked.push(user_id);
        }
        for actor_id in tracked.iter().copied() {
          let hot = Actors::actor_hot(actor_id).expect("cadenced actor remains active");
          assert!(hot.queue_ticket.is_none());
          assert!(hot.wakeup_pointer.is_none());
        }

        System::set_block_number(2);
        run_idle(Weight::MAX);
        System::set_block_number(3);
        run_idle(Weight::MAX);
        System::set_block_number(4);
        run_idle(Weight::MAX);
        let mut first_attempt_order = Vec::new();
        for actor_id in actor_events().into_iter().filter_map(|event| match event {
          Event::CycleStarted { actor_id, .. } if tracked.contains(&actor_id) => Some(actor_id),
          _ => None,
        }) {
          if !first_attempt_order.contains(&actor_id) {
            first_attempt_order.push(actor_id);
          }
        }
        (tracked, first_attempt_order)
      })
    };
    let first = run_case();
    let second = run_case();
    assert_eq!(first.1, first.0, "scheduler must preserve FIFO order");
    assert_eq!(
      first, second,
      "FIFO order must be deterministic for system_count={}, user_count={}",
      system_count, user_count
    );
  }
}

#[test]
fn mandatory_base_and_drain_preserve_strict_heavy_head_order() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    // Heavy head first: three transfer steps make its cycle envelope strictly larger than the
    // single-step followers behind it, while the constrained remainder admits the head's probes
    // and consume but not its full cycle admission.
    let step = |amount| {
      make_step(Task::Transfer {
        to: BOB,
        asset: AssetKind::Native,
        amount: AmountResolution::Fixed(amount),
      })
    };
    let heavy_plan =
      BoundedVec::try_from(vec![step(1), step(2), step(3)]).expect("plan fits runtime bound");
    let head = create_system(ALICE, manual_schedule(), None, heavy_plan);
    fund_native(head, 1_000_000_000_000_000);
    let light_a = create_system(
      ALICE,
      manual_schedule(),
      None,
      transfer_contract_steps(BOB, AssetKind::Native, 1),
    );
    fund_native(light_a, 1_000_000_000_000_000);
    let light_b = create_system(
      ALICE,
      manual_schedule(),
      None,
      transfer_contract_steps(BOB, AssetKind::Native, 1),
    );
    fund_native(light_b, 1_000_000_000_000_000);
    for actor_id in [head, light_a, light_b] {
      assert_ok!(Actors::manual_trigger(
        RuntimeOrigin::signed(ALICE),
        actor_id
      ));
    }
    let header = Actors::service_header();
    assert_eq!(header.count, 3);
    assert_eq!(
      header.cursor.map(|actor| actor.actor_id),
      Some(head),
      "canonical Service order starts at the heavy head"
    );
    let head_node = Actors::service_nodes(head).expect("heavy head owns Service residence");
    let light_a_node = Actors::service_nodes(light_a).expect("light A owns Service residence");
    let light_b_node = Actors::service_nodes(light_b).expect("light B owns Service residence");
    assert_eq!(head_node.eligible_from, 2);
    assert_eq!(light_a_node.eligible_from, 2);
    assert_eq!(light_b_node.eligible_from, 2);
    assert_eq!(head_node.next.actor_id, light_a);
    assert_eq!(light_a_node.next.actor_id, light_b);
    assert_eq!(light_b_node.next.actor_id, head);
    assert_eq!(head_node.previous.actor_id, light_b);
    for actor_id in [head, light_a, light_b] {
      let hot = Actors::actor_hot(actor_id).expect("triggered actor remains active");
      assert!(hot.queue_ticket.is_none());
      assert!(hot.wakeup_pointer.is_none());
    }

    System::set_block_number(2);
    System::reset_events();
    run_idle(starvation_blocked_budget(head));

    let mut started: Vec<_> = System::events()
      .iter()
      .filter_map(|record| match record.event {
        RuntimeEvent::Actors(Event::CycleStarted { actor_id, .. }) => Some(actor_id),
        _ => None,
      })
      .collect();
    assert_eq!(started.first(), Some(&head));

    System::set_block_number(3);
    System::reset_events();
    run_idle(Weight::MAX);
    started.extend(
      System::events()
        .into_iter()
        .filter_map(|record| match record.event {
          RuntimeEvent::Actors(Event::CycleStarted { actor_id, .. }) => Some(actor_id),
          _ => None,
        }),
    );
    started.dedup();
    assert_eq!(started, vec![head, light_a, light_b]);
    for id in [head, light_a, light_b] {
      assert_eq!(
        Actors::active_actor_state(id)
          .expect("actor executed")
          .identity
          .cycle_nonce,
        1
      );
    }
  });
}

#[test]
fn exact_input_task_uses_measured_caller_aware_router_weight() {
  seeded_test_ext().execute_with(|| {
    let task = Task::SwapIn {
      asset_in: AssetKind::Native,
      asset_out: AssetKind::Local(ASSET_A),
      amount_in: AmountResolution::Fixed(1),
      slippage_tolerance: Perbill::from_percent(1),
    };
    let actor_upper = Actors::weight_upper_bound(&task);
    let measured =
      <<Runtime as pallet_deos_actors::Config>::WeightInfo as WeightInfo>::task_dex_exact_in();
    assert_eq!(actor_upper, measured);
  });
}

#[test]
fn exact_output_task_uses_generated_native_router_weight() {
  seeded_test_ext().execute_with(|| {
    let exact_in = Task::SwapIn {
      asset_in: AssetKind::Native,
      asset_out: AssetKind::Local(ASSET_A),
      amount_in: AmountResolution::Fixed(1),
      slippage_tolerance: Perbill::from_percent(1),
    };
    let exact_out = Task::SwapOut {
      asset_out: AssetKind::Local(ASSET_A),
      amount_out: AmountResolution::Fixed(1),
      asset_in: AssetKind::Native,
      input_limit: InputLimit::Absolute(10),
      slippage_tolerance: Perbill::from_percent(1),
    };
    let exact_out_upper = Actors::weight_upper_bound(&exact_out);
    let measured =
      <<Runtime as pallet_deos_actors::Config>::WeightInfo as WeightInfo>::task_dex_exact_out();
    assert_eq!(exact_out_upper, measured);
    assert_eq!(
      Actors::weight_upper_bound(&exact_in),
      <<Runtime as pallet_deos_actors::Config>::WeightInfo as WeightInfo>::task_dex_exact_in()
    );
  });
}

#[test]
fn staking_tasks_use_separate_generated_runtime_weights() {
  seeded_test_ext().execute_with(|| {
    let stake = Task::Stake {
      asset: AssetKind::Local(ASSET_A),
      amount: AmountResolution::Fixed(1),
    };
    let unstake = Task::Unstake {
      asset: AssetKind::Local(ASSET_A),
      shares: AmountResolution::Fixed(1),
    };
    assert_eq!(
      Actors::weight_upper_bound(&stake),
      <<Runtime as pallet_deos_actors::Config>::WeightInfo as WeightInfo>::task_stake()
    );
    assert_eq!(
      Actors::weight_upper_bound(&unstake),
      <<Runtime as pallet_deos_actors::Config>::WeightInfo as WeightInfo>::task_unstake()
    );
    assert!(
      Actors::weight_upper_bound(&unstake).ref_time()
        > Actors::weight_upper_bound(&stake).ref_time()
    );
  });
}

#[test]
fn liquidity_tasks_use_separate_generated_runtime_weights() {
  seeded_test_ext().execute_with(|| {
    let add = Task::AddLiquidity {
      asset_a: AssetKind::Native,
      asset_b: AssetKind::Local(ASSET_A),
      amount_a: AmountResolution::Fixed(1),
      amount_b: AmountResolution::Fixed(1),
      min_lp_out: 1,
    };
    let donation = Task::DonateLiquidity {
      asset_a: AssetKind::Local(0),
      asset_b: AssetKind::Local(ASSET_A),
      max_amount_a: AmountResolution::Fixed(1),
      max_ratio_error: Perbill::zero(),
    };
    let remove = Task::RemoveLiquidity {
      lp_asset: AssetKind::Local(ASSET_A),
      asset_a: AssetKind::Local(1),
      asset_b: AssetKind::Local(2),
      lp_amount: AmountResolution::Fixed(1),
      min_amount_a: 1,
      min_amount_b: 1,
    };
    assert_eq!(
      Actors::weight_upper_bound(&add),
      <<Runtime as pallet_deos_actors::Config>::WeightInfo as WeightInfo>::task_add_liquidity()
    );
    assert_eq!(
      Actors::weight_upper_bound(&donation),
      <<Runtime as pallet_deos_actors::Config>::WeightInfo as WeightInfo>::task_donate_liquidity()
    );
    assert_eq!(
      Actors::weight_upper_bound(&remove),
      <<Runtime as pallet_deos_actors::Config>::WeightInfo as WeightInfo>::task_remove_liquidity()
    );
    assert_ne!(
      Actors::weight_upper_bound(&remove),
      Actors::weight_upper_bound(&add)
    );
  });
}

#[test]
fn mandatory_deadline_authority_profile_selects_explicit_provider() {
  type Selected = <Runtime as pallet_deos_actors::Config>::AdmissionCertificateAuthority;
  #[cfg(feature = "benchmark-authority-scaffolding")]
  type Expected = crate::configs::actor_config::BenchmarkAdmissionCertificateAuthority;
  #[cfg(not(feature = "benchmark-authority-scaffolding"))]
  type Expected = RuntimeAdmissionCertificateAuthority;
  assert_eq!(
    std::any::TypeId::of::<Selected>(),
    std::any::TypeId::of::<Expected>()
  );
  assert_eq!(
    Selected::current(),
    RuntimeAdmissionCertificateAuthority::current()
  );
  let authority = Selected::current().expect("configured authority without externalities");
  assert_eq!(
    RuntimeAdmissionCertificateAuthority::user_identity_capacity(authority),
    None
  );
  let capacity = cfg!(feature = "benchmark-authority-scaffolding")
    .then_some(<Runtime as pallet_deos_actors::Config>::MaxActorIdentities::get());
  assert_eq!(Selected::user_identity_capacity(authority), capacity);
  let mut stale = authority;
  stale.runtime_actor_semantics_version += 1;
  assert_eq!(Selected::user_identity_capacity(stale), None);
  let supplements = cfg!(all(
    feature = "benchmark-authority-scaffolding",
    feature = "runtime-benchmarks"
  ));
  let behavior = pallet_deos_actors::BehaviorControlWeightContext {
    policy_bytes: 17,
    monitor_bytes: 5,
    clauses: 1,
    atoms: 2,
    metrics: 1,
    counter_slots: 0,
    requires_clean_cycle: false,
  };
  assert_eq!(
    Selected::behavior_close_additional_weight(behavior),
    supplements.then_some(Weight::from_parts(4, 22))
  );
  for bytes in [0, 1, u32::MAX] {
    for (actual, time) in [
      (Selected::financial_wait_entry_weight(bytes), 100),
      (Selected::financial_wait_close_additional_weight(bytes), 10),
      (Selected::financial_wait_due_weight(bytes), 200),
      (Selected::financial_wait_service_weight(bytes), 300),
      (Selected::financial_wait_ingress_weight(bytes), 400),
    ] {
      assert_eq!(
        actual,
        supplements.then_some(Weight::from_parts(time, u64::from(bytes)))
      );
    }
  }
  assert_eq!(Selected::service_refusal_completion_weight(), None);
}

#[test]
fn mandatory_deadline_reservation_composes_both_clock_branch_maxima() {
  type W = crate::weights::pallet_deos_actors::SubstrateWeight<Runtime>;
  let maximum = |branches: &[Weight]| {
    branches
      .iter()
      .copied()
      .fold(Weight::zero(), |acc, branch| acc.max(branch))
  };
  // Park reviews are Block-clock owned. Their raw branch union is independent of the Close
  // allowance admitted before extraction; the Tick branch owns another mutually live allowance.
  let review = maximum(&[
    W::process_due_parked_balance_review(),
    W::process_due_parked_balance_review_deep_index(),
    W::process_pending_parked_balance_event(),
  ])
  .saturating_add(Actors::close_dispatch_weight_upper());
  let block = maximum(&[
    W::return_due_block_deadline_to_service(),
    W::return_due_block_deadline_to_service_deep_index(),
    review,
  ]);
  let occurrence = maximum(&[
    W::at_time_trigger_occurrence(),
    W::cadenced_trigger_occurrence(),
    W::cadenced_running_rearm(),
    W::cadenced_suspended_service_rearm(),
    W::cadenced_suspended_deadline_rearm(),
  ]);
  use codec::MaxEncodedLen;
  type Authority = <Runtime as pallet_deos_actors::Config>::AdmissionCertificateAuthority;
  let bytes = u32::try_from(pallet_deos_actors::FinancialWaitEpisode::<Balance>::max_encoded_len())
    .expect("financial episode encoding fits its bound");
  let lifecycle = Authority::current()
    .expect("reference lifecycle authority exists")
    .maximum_lifecycle_weight;
  let mut tick = occurrence.saturating_add(Actors::close_dispatch_weight_upper());
  let entry = Authority::financial_wait_entry_weight(bytes);
  let close = Authority::financial_wait_close_additional_weight(bytes);
  let due = Authority::financial_wait_due_weight(bytes);
  assert_eq!(
    entry.is_some(),
    cfg!(all(
      feature = "benchmark-authority-scaffolding",
      feature = "runtime-benchmarks"
    ))
  );
  assert_eq!(
    close.is_some(),
    cfg!(all(
      feature = "benchmark-authority-scaffolding",
      feature = "runtime-benchmarks"
    ))
  );
  assert_eq!(
    due.is_some(),
    cfg!(all(
      feature = "benchmark-authority-scaffolding",
      feature = "runtime-benchmarks"
    ))
  );
  if let (Some(entry), Some(_)) = (entry, close) {
    // Qualified fixture entry and lifecycle are co-reachable; due expiry is an alternative.
    tick = occurrence
      .saturating_add(entry)
      .saturating_add(lifecycle.max(Actors::close_dispatch_weight_upper()));
  }
  if let Some(due) = due {
    tick = tick.max(due.saturating_add(lifecycle));
  }
  let required = W::classify_due_block_deadline()
    .saturating_add(block)
    .saturating_add(W::classify_due_tick_deadline())
    .saturating_add(tick);
  assert_eq!(
    Actors::deadline_service_weight_upper(),
    required,
    "mandatory Prepass must reserve both clocks with independent Park-review and temporal cleanup"
  );
  assert!(
    required.all_lte(BlockResourceBudgetValue::get().limits().actor_control()),
    "the two-clock reservation must fit Actor Control in both dimensions"
  );
}

#[test]
fn service_outer_and_mandatory_deadline_branches_fit_their_own_budgets() {
  seeded_test_ext().execute_with(|| {
    type W = crate::weights::pallet_deos_actors::SubstrateWeight<Runtime>;
    let service_outer = Actors::scheduler_complete_outer_weight_upper();
    for branch in [
      W::scheduler_service_retry_to_deadline(),
      W::scheduler_service_retry_to_deadline_new_key(),
      // Retained conservative Service selector entries; the live due return is Prepass-owned.
      W::scheduler_due_deadline_to_service(),
      W::scheduler_due_deadline_to_service_deep_index(),
    ] {
      assert!(
        branch.all_lte(service_outer),
        "Service selector must fit: {branch:?}"
      );
    }
    let mandatory_deadline = Actors::deadline_service_weight_upper();
    for branch in [
      W::return_due_block_deadline_to_service(),
      W::return_due_block_deadline_to_service_deep_index(),
    ] {
      assert!(
        branch.all_lte(mandatory_deadline),
        "Prepass branch must fit: {branch:?}"
      );
    }
    let actor_control = <BlockResourceBudgetValue as polkadot_sdk::frame_support::traits::Get<
      pallet_deos_actors::BlockResourceBudget,
    >>::get()
    .limits()
    .actor_control();
    assert!(service_outer.all_lte(actor_control));
    assert!(mandatory_deadline.all_lte(actor_control));
  });
}

#[test]
fn scheduler_actor_probe_admission_uses_generated_runtime_weights() {
  seeded_test_ext().execute_with(|| {
    let state =
      <<Runtime as pallet_deos_actors::Config>::WeightInfo as WeightInfo>::scheduler_actor_state_probe();
    assert_eq!(Actors::scheduler_actor_state_probe_weight_upper(), state);
    assert_eq!(Actors::scheduler_actor_probe_weight_upper(), state);
  });
}

#[test]
fn transaction_extension_ingress_uses_generated_runtime_weights() {
  seeded_test_ext().execute_with(|| {
    let call = RuntimeCall::Balances(polkadot_sdk::pallet_balances::Call::transfer_allow_death {
      dest: polkadot_sdk::sp_runtime::MultiAddress::Id(BOB),
      value: 1,
    });
    let measured_notify = <<Runtime as pallet_deos_actors::Config>::WeightInfo as WeightInfo>::transaction_extension_ingress_notify();
    let base = <<Runtime as pallet_deos_actors::Config>::WeightInfo as WeightInfo>::transaction_extension_ingress_base();
    let notify = Weight::from_parts(
      base.ref_time().max(measured_notify.ref_time()),
      base.proof_size().max(measured_notify.proof_size()),
    );
    assert_eq!(AddressEventIngressExtension.weight(&call), notify);
    assert!(base.all_lte(notify));
    assert!(base.proof_size() > 0);
    let unmatched_refund = AddressEventIngressExtension::post_dispatch_refund(false, false);
    assert_eq!(notify.saturating_sub(unmatched_refund), base);
    assert_eq!(
      AddressEventIngressExtension::post_dispatch_refund(false, true),
      Weight::zero()
    );
    assert_eq!(
      AddressEventIngressExtension::post_dispatch_refund(true, false),
      notify
    );
  });
}

#[test]
fn certified_ingress_inventory_is_closed_and_typed() {
  seeded_test_ext().execute_with(|| {
    let inventory = RuntimeAddressEventIngress::certified_producer_inventory();
    assert!(
      !inventory.is_empty(),
      "inventory must name every producer path"
    );
    let mut ids = alloc::vec::Vec::new();
    for producer in inventory {
      assert!(!producer.id.is_empty());
      assert!(!producer.credited_surface.is_empty());
      assert!(!producer.source_provenance.is_empty());
      assert!(!producer.preflight_owner.is_empty());
      assert!(!producer.consequence_owner.is_empty());
      assert!(!producer.rollback_owner.is_empty());
      assert!(matches!(
        producer.protocol,
        crate::configs::address_event_ingress::CertifiedMovementProtocol::PostMovementNotify
          | crate::configs::address_event_ingress::CertifiedMovementProtocol::BlockAtomicPostDispatch
          | crate::configs::address_event_ingress::CertifiedMovementProtocol::XcmTransactionalPrecommit
      ));
      assert!(!producer.weight_owner.is_empty());
      ids.push(producer.id);
    }
    let unique = ids
      .iter()
      .collect::<alloc::collections::BTreeSet<_>>()
      .len();
    assert_eq!(ids.len(), unique, "producer ids must be unique");
    let task_transfer = inventory
      .iter()
      .find(|producer| producer.id == "TmctolAssetOps::transfer")
      .expect("task transfer is a certified ingress producer");
    assert_eq!(
      task_transfer.weight_owner,
      "task_transfer generated weights",
      "internal recipient ingress belongs to the invoking Task effect, not an extra source charge"
    );
    // The runtime adapter implements the typed boundary: absent destinations are
    // balance-only no-ops for both preflight and notify.
    let event = pallet_deos_actors::AddressEvent {
      destination: BOB,
      source: Some(ALICE),
      asset: AssetKind::Native,
      amount: 1,
      provenance: Some(pallet_deos_actors::FundingProvenance::Signed),
    };
    assert_ok!(
      <RuntimeAddressEventIngress as pallet_deos_actors::AddressEventIngress<
        AccountId,
        AssetKind,
        Balance,
      >>::preflight(&event)
    );
    assert_ok!(
      <RuntimeAddressEventIngress as pallet_deos_actors::AddressEventIngress<
        AccountId,
        AssetKind,
        Balance,
      >>::notify(&event)
    );
  });
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn certified_extension_ignores_legacy_scheduler_exhaustion_without_rejecting_value() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let signer_pair = sr25519::Pair::from_seed(&[53u8; 32]);
    let signer = crate::AccountId::from(signer_pair.public());
    let _ = <Balances as Currency<crate::AccountId>>::deposit_creating(
      &signer,
      1_000_000_000_000_000_000,
    );
    let actor_id = create_user(
      ALICE,
      on_address_event_schedule(SourceFilter::Any, AssetFilter::Any),
      None,
      BoundedVec::try_from(vec![make_step(inert_task())]).expect("execution plan fits"),
    );
    let sovereign = actor_account(actor_id);
    // Retained paged-FIFO ticket exhaustion has no authority over canonical Service
    // publication and cannot reject the certified movement or close the Actor.
    assert_eq!(pallet_deos_actors::ActorReadyOccupancy::<Runtime>::get(), 0);
    pallet_deos_actors::ActorReadyHead::<Runtime>::put(u64::MAX);
    pallet_deos_actors::ActorReadyTail::<Runtime>::put(u64::MAX);
    let sovereign_before = native_balance(&sovereign);
    let signer_before = native_balance(&signer);
    let transfer_amount = 25_000_000_000_000u128;
    let call = RuntimeCall::Balances(polkadot_sdk::pallet_balances::Call::transfer_allow_death {
      dest: Address::Id(sovereign.clone()),
      value: transfer_amount,
    });
    assert!(matches!(
      Executive::apply_extrinsic(signed_extrinsic(&signer_pair, 0, call)),
      Ok(Ok(_))
    ));
    assert_eq!(
      native_balance(&sovereign),
      sovereign_before
        .saturating_add(transfer_amount)
        .saturating_sub(address_event_trigger_fee()),
      "certified movement survives closure while useful readiness pays its Trigger fee"
    );
    assert!(native_balance(&signer) < signer_before);
    assert!(Actors::active_actor_state(actor_id).is_some());
    assert!(Actors::pending_signal(actor_id));
    assert!(pallet_deos_actors::ActorControlLocators::<Runtime>::get(actor_id).is_none());
  });
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn asset_ops_transfer_ignores_legacy_scheduler_exhaustion() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let actor_id = create_user(
      ALICE,
      on_address_event_schedule(SourceFilter::Any, AssetFilter::Any),
      None,
      BoundedVec::try_from(vec![make_step(inert_task())]).expect("execution plan fits"),
    );
    let sovereign = actor_account(actor_id);
    let _ = <Balances as Currency<crate::AccountId>>::deposit_creating(&ALICE, 100_000_000_000_000);
    // Retained paged-FIFO ticket exhaustion cannot close the destination Actor or
    // prevent canonical Service publication after the certified movement.
    assert_eq!(pallet_deos_actors::ActorReadyOccupancy::<Runtime>::get(), 0);
    pallet_deos_actors::ActorReadyHead::<Runtime>::put(u64::MAX);
    pallet_deos_actors::ActorReadyTail::<Runtime>::put(u64::MAX);
    let actor_before = native_balance(&sovereign);
    assert_ok!(TmctolAssetOps::transfer(
      &ALICE,
      &sovereign,
      AssetKind::Native,
      5_000,
    ));
    assert_eq!(
      native_balance(&sovereign),
      actor_before
        .saturating_add(5_000)
        .saturating_sub(address_event_trigger_fee()),
      "certified transfer commits while useful readiness pays its Trigger fee"
    );
    assert!(Actors::active_actor_state(actor_id).is_some());
    assert!(Actors::pending_signal(actor_id));
    assert!(pallet_deos_actors::ActorControlLocators::<Runtime>::get(actor_id).is_none());
    // A non-Actor destination is balance-only: the same transfer succeeds and
    // performs no Actors work.
    let bob_before = native_balance(&BOB);
    assert_ok!(TmctolAssetOps::transfer(
      &ALICE,
      &BOB,
      AssetKind::Native,
      3_000,
    ));
    assert_eq!(native_balance(&BOB), bob_before.saturating_add(3_000));
  });
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn asset_ops_source_less_mint_ignores_legacy_scheduler_exhaustion() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let actor_id = create_user(
      ALICE,
      on_address_event_schedule(SourceFilter::Any, AssetFilter::Any),
      None,
      BoundedVec::try_from(vec![make_step(inert_task())]).expect("execution plan fits"),
    );
    let sovereign = actor_account(actor_id);
    // Retained paged-FIFO ticket exhaustion cannot close the destination Actor or
    // prevent canonical Service publication after the source-less mint.
    assert_eq!(pallet_deos_actors::ActorReadyOccupancy::<Runtime>::get(), 0);
    pallet_deos_actors::ActorReadyHead::<Runtime>::put(u64::MAX);
    pallet_deos_actors::ActorReadyTail::<Runtime>::put(u64::MAX);
    let before = native_balance(&sovereign);
    assert_ok!(TmctolAssetOps::mint(&sovereign, AssetKind::Native, 5_000));
    assert_eq!(
      native_balance(&sovereign),
      before
        .saturating_add(5_000)
        .saturating_sub(address_event_trigger_fee()),
      "source-less mint commits while useful readiness pays its Trigger fee"
    );
    assert!(Actors::active_actor_state(actor_id).is_some());
    assert!(Actors::pending_signal(actor_id));
    assert!(pallet_deos_actors::ActorControlLocators::<Runtime>::get(actor_id).is_none());
  });
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn asset_ops_native_mint_ledger_failure_precedes_notification() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let actor_id = create_user(
      ALICE,
      on_address_event_schedule(SourceFilter::Any, AssetFilter::Any),
      None,
      BoundedVec::try_from(vec![make_step(inert_task())]).expect("execution plan fits"),
    );
    let sovereign = actor_account(actor_id);
    assert_ok!(Balances::force_set_balance(
      RuntimeOrigin::root(),
      polkadot_sdk::sp_runtime::MultiAddress::Id(sovereign.clone()),
      u128::MAX,
    ));
    let root_before =
      polkadot_sdk::sp_io::storage::root(polkadot_sdk::sp_runtime::StateVersion::V1);
    let failure = TmctolAssetOps::mint(&sovereign, AssetKind::Native, 1)
      .expect_err("exact native mint must reject ledger overflow");
    assert_eq!(failure.retry, RetryClass::Permanent);
    assert_eq!(
      polkadot_sdk::sp_io::storage::root(polkadot_sdk::sp_runtime::StateVersion::V1),
      root_before,
      "failed value movement cannot leave a certified notification"
    );
  });
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn signed_balance_deposits_accumulate_in_live_available_balance() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let owner_pair = sr25519::Pair::from_seed(&[45u8; 32]);
    let donor_pair = sr25519::Pair::from_seed(&[46u8; 32]);
    let owner = crate::AccountId::from(owner_pair.public());
    let donor = crate::AccountId::from(donor_pair.public());
    for account in [&owner, &donor] {
      let _ = <Balances as Currency<crate::AccountId>>::deposit_creating(
        account,
        1_000_000_000_000_000_000,
      );
    }
    let steps = BoundedVec::try_from(vec![make_step(Task::Transfer {
      to: BOB,
      asset: AssetKind::Native,
      amount: AmountResolution::Percent(Perbill::one()),
    })])
    .expect("execution plan fits");
    let actor_id = create_user(owner.clone(), manual_schedule(), None, steps);
    let sovereign = actor_account(actor_id);
    let sovereign_before = native_balance(&sovereign);
    let donor_amount = 9_000_000_000_000;
    let donor_call =
      RuntimeCall::Balances(polkadot_sdk::pallet_balances::Call::transfer_allow_death {
        dest: Address::Id(sovereign.clone()),
        value: donor_amount,
      });
    assert!(matches!(
      Executive::apply_extrinsic(signed_extrinsic(&donor_pair, 0, donor_call)),
      Ok(Ok(_))
    ));
    let dust_call =
      RuntimeCall::Balances(polkadot_sdk::pallet_balances::Call::transfer_allow_death {
        dest: Address::Id(sovereign.clone()),
        value: 1,
      });
    assert!(matches!(
      Executive::apply_extrinsic(signed_extrinsic(&donor_pair, 1, dust_call)),
      Ok(Ok(_))
    ));
    assert_eq!(
      native_balance(&sovereign),
      sovereign_before
        .saturating_add(donor_amount)
        .saturating_add(1)
    );
    let owner_amount = 11_000_000_000_000;
    let owner_call =
      RuntimeCall::Balances(polkadot_sdk::pallet_balances::Call::transfer_allow_death {
        dest: Address::Id(sovereign.clone()),
        value: owner_amount,
      });
    assert!(matches!(
      Executive::apply_extrinsic(signed_extrinsic(&owner_pair, 0, owner_call)),
      Ok(Ok(_))
    ));
    assert_eq!(
      native_balance(&sovereign),
      sovereign_before
        .saturating_add(donor_amount)
        .saturating_add(1)
        .saturating_add(owner_amount)
    );
  });
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn signed_asset_deposits_accumulate_in_live_available_balance() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let owner_pair = sr25519::Pair::from_seed(&[47u8; 32]);
    let donor_pair = sr25519::Pair::from_seed(&[48u8; 32]);
    let owner = crate::AccountId::from(owner_pair.public());
    let donor = crate::AccountId::from(donor_pair.public());
    for account in [&owner, &donor] {
      let _ = <Balances as Currency<crate::AccountId>>::deposit_creating(
        account,
        1_000_000_000_000_000_000,
      );
    }
    let asset_id = 4_242u32;
    assert_ok!(create_test_asset(asset_id, &owner));
    assert_ok!(mint_tokens(asset_id, &owner, &owner, 100_000));
    assert_ok!(mint_tokens(asset_id, &owner, &donor, 100_000));
    let tracked_asset = AssetKind::Local(asset_id);
    let steps = BoundedVec::try_from(vec![make_step(Task::Transfer {
      to: BOB,
      asset: tracked_asset,
      amount: AmountResolution::Percent(Perbill::one()),
    })])
    .expect("execution plan fits");
    let actor_id = create_user(owner.clone(), manual_schedule(), None, steps);
    let sovereign = actor_account(actor_id);
    let donor_amount = 9_000;
    let donor_call = RuntimeCall::Assets(polkadot_sdk::pallet_assets::Call::transfer {
      id: asset_id,
      target: Address::Id(sovereign.clone()),
      amount: donor_amount,
    });
    assert!(matches!(
      Executive::apply_extrinsic(signed_extrinsic(&donor_pair, 0, donor_call)),
      Ok(Ok(_))
    ));
    assert_eq!(Assets::balance(asset_id, sovereign.clone()), donor_amount);
    let owner_amount = 11_000;
    let owner_call = RuntimeCall::Assets(polkadot_sdk::pallet_assets::Call::transfer {
      id: asset_id,
      target: Address::Id(sovereign.clone()),
      amount: owner_amount,
    });
    assert!(matches!(
      Executive::apply_extrinsic(signed_extrinsic(&owner_pair, 0, owner_call)),
      Ok(Ok(_))
    ));
    assert_eq!(
      Assets::balance(asset_id, sovereign),
      donor_amount.saturating_add(owner_amount)
    );
  });
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn dynamic_asset_producers_notify_directly_with_balance_only_provenance() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let owner_pair = sr25519::Pair::from_seed(&[50u8; 32]);
    let donor_pair = sr25519::Pair::from_seed(&[51u8; 32]);
    let delegate_pair = sr25519::Pair::from_seed(&[52u8; 32]);
    let owner = crate::AccountId::from(owner_pair.public());
    let donor = crate::AccountId::from(donor_pair.public());
    let delegate = crate::AccountId::from(delegate_pair.public());
    for account in [&owner, &donor, &delegate] {
      let _ = <Balances as Currency<crate::AccountId>>::deposit_creating(
        account,
        1_000_000_000_000_000_000,
      );
    }
    let asset_id = 4_243u32;
    assert_ok!(create_test_asset(asset_id, &owner));
    assert_ok!(mint_tokens(asset_id, &owner, &donor, 100_000));
    let tracked_asset = AssetKind::Local(asset_id);
    let make_actor = || {
      create_user(
        owner.clone(),
        on_address_event_schedule(SourceFilter::Any, AssetFilter::Any),
        None,
        BoundedVec::try_from(vec![make_step(Task::Transfer {
          to: BOB,
          asset: tracked_asset,
          amount: AmountResolution::Percent(Perbill::one()),
        })])
        .expect("execution plan fits"),
      )
    };

    let mint_actor = make_actor();
    let mint_sovereign = actor_account(mint_actor);
    let mint_call = RuntimeCall::Assets(polkadot_sdk::pallet_assets::Call::mint {
      id: asset_id,
      beneficiary: Address::Id(mint_sovereign.clone()),
      amount: 7_000,
    });
    assert!(matches!(
      Executive::apply_extrinsic(signed_extrinsic(&owner_pair, 0, mint_call)),
      Ok(Ok(_))
    ));
    assert_eq!(Assets::balance(asset_id, mint_sovereign), 7_000);
    assert!(
      Actors::actor_hot(mint_actor)
        .expect("mint actor")
        .pending_signal
    );

    let force_actor = make_actor();
    let force_sovereign = actor_account(force_actor);
    let force_call = RuntimeCall::Assets(polkadot_sdk::pallet_assets::Call::force_transfer {
      id: asset_id,
      source: Address::Id(donor.clone()),
      dest: Address::Id(force_sovereign.clone()),
      amount: 8_000,
    });
    assert!(matches!(
      Executive::apply_extrinsic(signed_extrinsic(&owner_pair, 1, force_call)),
      Ok(Ok(_))
    ));
    assert_eq!(Assets::balance(asset_id, force_sovereign), 8_000);
    assert!(
      Actors::actor_hot(force_actor)
        .expect("force actor")
        .pending_signal
    );

    let approved_actor = make_actor();
    let approved_sovereign = actor_account(approved_actor);
    let approve_call = RuntimeCall::Assets(polkadot_sdk::pallet_assets::Call::approve_transfer {
      id: asset_id,
      delegate: Address::Id(delegate.clone()),
      amount: 9_000,
    });
    assert!(matches!(
      Executive::apply_extrinsic(signed_extrinsic(&donor_pair, 0, approve_call)),
      Ok(Ok(_))
    ));
    let approved_call = RuntimeCall::Assets(polkadot_sdk::pallet_assets::Call::transfer_approved {
      id: asset_id,
      owner: Address::Id(donor),
      destination: Address::Id(approved_sovereign.clone()),
      amount: 9_000,
    });
    assert!(matches!(
      Executive::apply_extrinsic(signed_extrinsic(&delegate_pair, 0, approved_call)),
      Ok(Ok(_))
    ));
    assert_eq!(Assets::balance(asset_id, approved_sovereign), 9_000);
    assert!(
      Actors::actor_hot(approved_actor)
        .expect("approved actor")
        .pending_signal
    );
  });
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn signed_transfer_all_records_actual_post_fee_live_balance() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let owner_signer = sr25519::Pair::from_seed(&[49u8; 32]);
    let owner = crate::AccountId::from(owner_signer.public());
    let donor_signer = sr25519::Pair::from_seed(&[50u8; 32]);
    let donor = crate::AccountId::from(donor_signer.public());
    let _ =
      <Balances as Currency<crate::AccountId>>::deposit_creating(&owner, 1_000_000_000_000_000_000);
    let _ =
      <Balances as Currency<crate::AccountId>>::deposit_creating(&donor, 1_000_000_000_000_000_000);
    let steps = BoundedVec::try_from(vec![make_step(Task::Transfer {
      to: BOB,
      asset: AssetKind::Native,
      amount: AmountResolution::Percent(Perbill::one()),
    })])
    .expect("execution plan fits");
    let actor_id = create_user(owner.clone(), manual_schedule(), None, steps);
    assert_ok!(update_actor_contract_partial(
      RuntimeOrigin::signed(owner),
      actor_id,
      FundingSourcePolicy::AnyVerifiedIngress,
    ));
    let sovereign = actor_account(actor_id);
    let sovereign_before = native_balance(&sovereign);
    let call = RuntimeCall::Balances(polkadot_sdk::pallet_balances::Call::transfer_all {
      dest: Address::Id(sovereign.clone()),
      keep_alive: true,
    });

    let result = Executive::apply_extrinsic(signed_extrinsic(&donor_signer, 0, call));
    assert!(
      matches!(result, Ok(Ok(_))),
      "transfer_all result: {result:?}"
    );
    let actual = native_balance(&sovereign).saturating_sub(sovereign_before);
    assert!(actual > 0);
    assert_eq!(
      native_balance(&sovereign),
      sovereign_before.saturating_add(actual)
    );
  });
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn executive_pipeline_covers_transaction_extension_ingress_and_refunds() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let signer = sr25519::Pair::from_seed(&[42u8; 32]);
    let signer_account = crate::AccountId::from(signer.public());
    let _ = <Balances as Currency<crate::AccountId>>::deposit_creating(
      &signer_account,
      1_000_000_000_000_000_000_000_000,
    );
    let actor_id = create_user(
      signer_account.clone(),
      Schedule {
        trigger: Trigger::address_event(SourceFilter::Any, AssetFilter::Any),
        cooldown_blocks: 0,
      },
      None,
      BoundedVec::try_from(vec![make_step(Task::Transfer {
        to: BOB,
        asset: AssetKind::Native,
        amount: AmountResolution::Percent(Perbill::one()),
      })])
      .expect("execution plan fits"),
    );
    let sovereign = actor_account(actor_id);
    let sovereign_before = native_balance(&sovereign);
    let notify_weight =
      <<Runtime as pallet_deos_actors::Config>::WeightInfo as WeightInfo>::transaction_extension_ingress_notify();
    let base_weight =
      <<Runtime as pallet_deos_actors::Config>::WeightInfo as WeightInfo>::transaction_extension_ingress_base();
    let transfer_amount = 10_000_000_000_000;
    let matched = RuntimeCall::Balances(polkadot_sdk::pallet_balances::Call::transfer_allow_death {
      dest: Address::Id(sovereign.clone()),
      value: transfer_amount,
    });
    let balance_before_matched = native_balance(&signer_account);
    let matched_result = Executive::apply_extrinsic(signed_extrinsic(&signer, 0, matched));
    assert!(matches!(matched_result, Ok(Ok(_))), "{matched_result:?}");
    let matched_fee = balance_before_matched
      .saturating_sub(native_balance(&signer_account))
      .saturating_sub(transfer_amount);
    assert!(Actors::pending_signal(actor_id));
    assert_eq!(
      native_balance(&sovereign),
      sovereign_before
        .saturating_add(transfer_amount)
        .saturating_sub(address_event_trigger_fee())
    );
    let unmatched = RuntimeCall::Balances(
      polkadot_sdk::pallet_balances::Call::transfer_allow_death {
        dest: Address::Id(BOB),
        value: transfer_amount,
      },
    );
    let balance_before_unmatched = native_balance(&signer_account);
    assert!(matches!(
      Executive::apply_extrinsic(signed_extrinsic(&signer, 1, unmatched)),
      Ok(Ok(_))
    ));
    let unmatched_fee = balance_before_unmatched
      .saturating_sub(native_balance(&signer_account))
      .saturating_sub(transfer_amount);
    assert!(
      unmatched_fee < matched_fee,
      "successful tracked calls without an Actors recipient must refund the unused notification envelope"
    );
    assert!(notify_weight.saturating_sub(base_weight) != Weight::zero());
    assert!(Actors::pending_signal(actor_id));
    let untracked = RuntimeCall::System(polkadot_sdk::frame_system::Call::remark {
      remark: b"untracked ingress call".to_vec(),
    });
    assert!(matches!(
      Executive::apply_extrinsic(signed_extrinsic(&signer, 2, untracked)),
      Ok(Ok(_))
    ));
    assert!(Actors::pending_signal(actor_id));
    let failed_value = native_balance(&signer_account).saturating_add(1);
    let failed = RuntimeCall::Balances(polkadot_sdk::pallet_balances::Call::transfer_allow_death {
      dest: Address::Id(sovereign),
      value: failed_value,
    });
    let failed_extrinsic = signed_extrinsic(&signer, 3, failed);
    let declared_failed_fee = polkadot_sdk::pallet_transaction_payment::Pallet::<Runtime>::compute_fee(
      failed_extrinsic.encoded_size() as u32,
      &failed_extrinsic.get_dispatch_info(),
      0,
    );
    let balance_before_failed = native_balance(&signer_account);
    assert!(matches!(
      Executive::apply_extrinsic(failed_extrinsic),
      Ok(Err(_))
    ));
    let failed_fee = balance_before_failed.saturating_sub(native_balance(&signer_account));
    assert!(Actors::pending_signal(actor_id));
    assert!(
      failed_fee < declared_failed_fee,
      "failed tracked calls must pay less than their declared envelope after post-dispatch refund"
    );
  });
}

#[test]
fn transfer_attempt_and_cleanup_fit_derived_service_envelope() {
  seeded_test_ext().execute_with(|| {
    let task = Task::Transfer {
      asset: AssetKind::Native,
      to: BOB,
      amount: AmountResolution::Fixed(100),
    };
    let plan: ContractSteps<Runtime> =
      BoundedVec::try_from(vec![make_step(task)]).expect("one Transfer Task fits");
    let service = Actors::guaranteed_actor_service_weight().expect("runtime envelope is valid");

    let maximum_attempt = Actors::contract_steps_admission_weight_upper(ActorType::System, &plan);
    assert!(
      maximum_attempt.all_lte(service),
      "maximum_attempt={maximum_attempt:?}, service={service:?}"
    );
    assert!(Actors::close_dispatch_weight_upper().all_lte(service));
  });
}

#[test]
fn actor_caller_dispatch_owners_match_reference_bindings() {
  // DispatchInfo only: no call is executed and these inputs are not source-admission evidence.
  type W = crate::weights::pallet_deos_actors::SubstrateWeight<Runtime>;
  let db = <Runtime as polkadot_sdk::frame_system::Config>::DbWeight::get();
  let reference_db = crate::weights::RocksDbWeight::get();
  assert_eq!(db.read, reference_db.read);
  assert_eq!(db.write, reference_db.write);
  assert_eq!(Actors::close_dispatch_weight_upper(), W::close_actor());
  let contract = user_active_contract(manual_schedule(), None, ContractSteps::<Runtime>::default())
    .expect("static declaration input");
  let calls = [
    (
      RuntimeCall::Actors(pallet_deos_actors::Call::create_user_actor {
        mutability: Mutability::Mutable,
        contract: None,
      }),
      W::create_user_actor(),
    ),
    (
      RuntimeCall::Actors(pallet_deos_actors::Call::create_user_actor_at_slot {
        owner_slot: 0,
        mutability: Mutability::Mutable,
        contract: None,
      }),
      W::create_user_actor_at_slot(),
    ),
    (
      RuntimeCall::Actors(pallet_deos_actors::Call::activate_actor {
        actor_id: 0,
        contract: contract.clone(),
      }),
      W::activate_actor(),
    ),
    (
      RuntimeCall::Actors(pallet_deos_actors::Call::update_contract {
        actor_id: 0,
        contract,
      }),
      W::update_contract().saturating_add(W::close_actor()),
    ),
  ];
  for (call, expected) in calls {
    let info = call.get_dispatch_info();
    assert_eq!(info.call_weight, expected);
    assert_eq!(info.extension_weight, Weight::zero());
    assert_eq!(info.class, DispatchClass::Normal);
    assert_eq!(
      info.pays_fee,
      polkadot_sdk::frame_support::dispatch::Pays::Yes
    );
  }
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn maximum_user_creation_and_replacement_pass_real_transaction_extensions() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let signer_pair = sr25519::Pair::from_seed(&[55u8; 32]);
    let signer = AccountId::from(signer_pair.public());
    let _ = <Balances as Currency<AccountId>>::deposit_creating(&signer, 1_000_000_000_000_000_000);
    let steps = transfer_contract_steps(BOB, AssetKind::Native, 1);
    prefund_active_user_creation(&signer, &steps);
    let actor_id = Actors::next_actor_id();
    let create = RuntimeCall::Actors(pallet_deos_actors::Call::create_user_actor {
      mutability: Mutability::Mutable,
      contract: user_active_contract(manual_schedule(), None, steps.clone()),
    });
    let create_info = create.get_dispatch_info();
    let expected_create = <Runtime as pallet_deos_actors::Config>::WeightInfo::create_user_actor();
    assert_eq!(create_info.call_weight, expected_create);
    let create_extrinsic = signed_extrinsic(&signer_pair, 0, create);
    assert_ok!(Executive::validate_transaction(
      TransactionSource::External,
      create_extrinsic.clone(),
      System::block_hash(0),
    ));
    ensure_current_resource_state();
    assert_ok!(Executive::apply_extrinsic(create_extrinsic).expect("valid creation extrinsic"));
    assert!(Actors::active_actor_state(actor_id).is_some());

    age_fixture_control_clock(actor_id);
    let replacement = RuntimeCall::Actors(pallet_deos_actors::Call::update_contract {
      actor_id,
      contract: user_active_contract(
        RuntimeSchedule {
          trigger: Trigger::manual(),
          cooldown_blocks: 1,
        },
        None,
        steps,
      )
      .expect("active replacement contract"),
    });
    let replacement_info = replacement.get_dispatch_info();
    assert_eq!(
      replacement_info.call_weight,
      <Runtime as pallet_deos_actors::Config>::WeightInfo::update_contract()
        .saturating_add(Actors::close_dispatch_weight_upper())
    );
    let replacement_extrinsic = signed_extrinsic(&signer_pair, 1, replacement);
    assert_ok!(Executive::validate_transaction(
      TransactionSource::External,
      replacement_extrinsic.clone(),
      System::block_hash(0),
    ));
    ensure_current_resource_state();
    assert_ok!(
      Executive::apply_extrinsic(replacement_extrinsic).expect("valid replacement extrinsic")
    );
    assert_eq!(
      Actors::active_actor_state(actor_id)
        .expect("updated actor remains active")
        .contract
        .cooldown_blocks,
      1
    );
  });
}

#[test]
fn running_inner_fixture_admission_frontier_is_class_neutral() {
  seeded_test_ext().execute_with(|| {
    let maximum = <Runtime as pallet_deos_actors::Config>::MaxContractSteps::get();
    let predicates = <Runtime as pallet_deos_actors::Config>::MaxPredicatesPerStep::get();
    let chunk = pallet_deos_actors::MAX_STEPS_PER_TAIL_CHUNK;
    let funding = <Runtime as pallet_deos_actors::Config>::MaxFundingTrackedAssets::get();
    let service = Actors::guaranteed_actor_service_weight().expect("reference service exists");
    let overhead = Actors::scheduler_admission_overhead();
    let cleanup = Actors::close_dispatch_weight_upper();
    for complete in [true, false] {
      for fragment in (if complete { 1 } else { 2 })..=chunk {
        let count = if !complete && fragment == chunk {
          maximum
        } else {
          1 + fragment + ((maximum - 1 - fragment) / chunk) * chunk
        };
        let target = if complete {
          count - 1
        } else if fragment == chunk {
          1
        } else {
          count - fragment
        };
        for current_predicates in [0, predicates] {
          let mut steps: ContractSteps<Runtime> = (0..count).map(|index| {
            let a = if index == 0 { AssetKind::Native } else { AssetKind::Local(10_000 + index * 2) };
            let b = AssetKind::Local(10_001 + index * 2);
            RuntimeStep {
              precondition: all_preconditions((0..predicates).map(|p| {
                let asset = if p % 2 == 0 { a } else { b };
                pallet_deos_actors::Predicate::BalanceAbove {
                  asset,
                  threshold: if asset == AssetKind::Native { u128::MAX - u128::from(p + 1) } else { u128::from(p + 1) },
                }
              }).collect()),
              task: Task::AddLiquidity {
                asset_a: a, asset_b: b,
                amount_a: AmountResolution::Percent(Perbill::one()),
                amount_b: AmountResolution::Percent(Perbill::one()),
                min_lp_out: 1,
              },
              on_error: StepErrorPolicy::AbortCycle,
            }
          }).collect::<Vec<_>>().try_into().expect("reference Contract bound fits");
          let full_geometry = Actors::contract_steps_admission_weight_upper(ActorType::System, &steps);
          steps[target as usize] = RuntimeStep {
            precondition: all_preconditions((0..current_predicates).map(|p| {
              pallet_deos_actors::Predicate::BalanceAbove {
                asset: AssetKind::Local(20_000 + p), threshold: 1,
              }
            }).collect()),
            task: if complete { Task::StopCycle } else {
              Task::Transfer { to: BOB, asset: AssetKind::Local(30_000),
                amount: AmountResolution::Percent(Perbill::from_percent(50)) }
            },
            on_error: StepErrorPolicy::AbortCycle,
          };
          let required = Actors::contract_steps_admission_weight_upper(ActorType::System, &steps);
          assert_eq!(required, Actors::contract_steps_admission_weight_upper(ActorType::User, &steps));
          let mut maximum_step = Weight::zero();
          let mut opening_control = Weight::zero();
          let mut opening_effect = Weight::zero();
          let mut ref_cursor = 0;
          let mut proof_cursor = 0;
          for (cursor, step) in steps.iter().enumerate() {
            let cursor = cursor as u32;
            let context = StepControlWeightContext {
              cursor,
              steps_in_fragment: if cursor == 0 { 1 } else {
                (count - (1 + ((cursor - 1) / chunk) * chunk)).min(chunk)
              },
              opening_tail_chunks: if cursor == 0 { (count - 1).div_ceil(chunk) } else { 0 },
              predicate_evaluation_units: step.precondition.as_ref().map_or(0, |p| p.evaluation_units()),
            };
            let control = RuntimeStepControlWeight::maximum_control_weight(context, step)
              .expect("authored context has a control owner");
            let effect = TmctolTaskEffectWeight::maximum_effect_weight(&step.task)
              .expect("authored Task has an effect owner");
            if cursor == 0 {
              opening_control = control;
              opening_effect = effect;
            }
            let total = control.checked_add(&effect).expect("bounded Step sum fits");
            if total.ref_time() > maximum_step.ref_time() { ref_cursor = cursor; }
            if total.proof_size() > maximum_step.proof_size() { proof_cursor = cursor; }
            maximum_step = Weight::from_parts(maximum_step.ref_time().max(total.ref_time()), maximum_step.proof_size().max(total.proof_size()));
          }
          assert_eq!(required, overhead.checked_add(&maximum_step).and_then(|w| w.checked_add(&cleanup)).expect("admission sum fits"));
          assert!(
            required.all_lte(service) && full_geometry.all_lte(service),
            "selected complete Step admission must fit both dimensions of the guaranteed Service floor: required={required:?}, full_geometry={full_geometry:?}, service={service:?}"
          );
          let selected_opening = overhead
            .saturating_add(opening_control)
            .saturating_add(opening_effect)
            .saturating_add(cleanup);
          assert_eq!(
            full_geometry, selected_opening,
            "the selected full-geometry maximum must be its effectful Opening, not an unexamined tail or outer comparator"
          );
          let max_transfer = <crate::weights::pallet_deos_actors::SubstrateWeight<Runtime> as WeightInfo>::task_transfer();
          let transfer_opening = overhead
            .saturating_add(opening_control)
            .saturating_add(max_transfer)
            .saturating_add(cleanup);
          assert!(
            transfer_opening.all_lte(service),
            "the selected effectful Opening control plus Transfer effect and cleanup must fit Service: transfer={transfer_opening:?}, service={service:?}"
          );
          println!("ACTOR_RUNNING_ADMISSION_V1 complete={complete} fragment={fragment} predicates={current_predicates} steps={count} target={target} opening_entries=0 funding_bound={funding} required={required:?} service={service:?} fits={} overhead={overhead:?} cleanup={cleanup:?} maximum_step={maximum_step:?} ref_cursor={ref_cursor} proof_cursor={proof_cursor} opening_control={opening_control:?} opening_effect={opening_effect:?} full_geometry={full_geometry:?}", required.all_lte(service));
        }
      }
    }
  });
}

#[test]
fn actor_resource_runtime_api_backing_projects_budget_current_state_and_finalized_telemetry() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    assert_ok!(Actors::set_user_creation_enabled(
      RuntimeOrigin::root(),
      true
    ));
    assert_ok!(Actors::set_global_circuit_breaker(
      RuntimeOrigin::root(),
      true
    ));
    assert_eq!(
      Actors::machine_control_flags(),
      pallet_deos_actors::ActorMachineControlFlags {
        user_creation_enabled: true,
        machine_frozen: true,
      }
    );
    assert_ok!(Actors::set_global_circuit_breaker(
      RuntimeOrigin::root(),
      false
    ));
    assert_eq!(
      Actors::machine_control_flags(),
      pallet_deos_actors::ActorMachineControlFlags {
        user_creation_enabled: true,
        machine_frozen: false,
      }
    );
    ensure_actor_prepass_context();
    assert_ok!(Actors::actor_prepass(RuntimeOrigin::none()));

    let budget = crate::configs::BlockResourceBudgetValue::get();
    assert_eq!(budget, crate::configs::BlockResourceBudgetValue::get());
    let current = Actors::block_resource_state().expect("current resource state projects");
    assert_eq!(current.block_number(), 1);
    assert_eq!(
      current.phase(),
      pallet_deos_actors::BlockResourcePhase::ExternalPhase
    );

    Actors::on_idle(1, Weight::MAX);
    let finalized =
      Actors::finalized_block_resource_telemetry().expect("finalized telemetry projects");
    assert_eq!(finalized.block_number(), 1);
  });
}

#[test]
fn production_full_block_resource_harness_records_actor_and_user_contention() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let actor_id = create_system(
      ALICE,
      manual_schedule(),
      None,
      transfer_contract_steps(BOB, AssetKind::Native, 1),
    );
    fund_native(actor_id, 100_000_000_000_000);
    assert_ok!(Actors::manual_trigger(
      RuntimeOrigin::signed(ALICE),
      actor_id
    ));

    System::set_block_number(2);
    ensure_actor_prepass_context();
    assert_ok!(Actors::actor_prepass(RuntimeOrigin::none()));

    let signer_pair = sr25519::Pair::from_seed(&[57u8; 32]);
    let signer = AccountId::from(signer_pair.public());
    let _ = <Balances as Currency<AccountId>>::deposit_creating(&signer, 1_000_000_000_000_000);
    let user_call = RuntimeCall::System(polkadot_sdk::frame_system::Call::remark {
      remark: vec![1, 2, 3],
    });
    let user_extrinsic = signed_extrinsic(&signer_pair, 0, user_call);
    assert_ok!(Executive::apply_extrinsic(user_extrinsic));

    let current = Actors::block_resource_state().expect("resource state remains authoritative");
    let usage = current.usage();
    let limits = crate::configs::BlockResourceBudgetValue::get().limits();
    assert_ne!(usage.actor_effect_used(), Weight::zero());
    assert_ne!(usage.user_dispatch_used(), Weight::zero());
    assert!(usage.actor_effect_used().all_lte(limits.actor_base_turn()));
    assert!(
      usage
        .shared_used()
        .expect("shared usage reconciles")
        .all_lte(limits.shared_economic())
    );

    Actors::on_idle(2, Weight::MAX);
    let finalized = Actors::finalized_block_resource_telemetry()
      .expect("mixed Actor/user block finalizes telemetry");
    let finalized_usage = finalized.usage();
    assert_eq!(
      finalized_usage.actor_effect_used(),
      usage.actor_effect_used()
    );
    assert_eq!(
      finalized_usage.user_dispatch_used(),
      usage.user_dispatch_used()
    );
    assert!(
      usage
        .actor_control_used()
        .all_lte(finalized_usage.actor_control_used())
    );
  });
}

#[test]
fn actor_prepass_requires_timestamp_and_parachain_context_before_mutation() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    polkadot_sdk::pallet_timestamp::Now::<Runtime>::kill();
    polkadot_sdk::cumulus_pallet_parachain_system::ValidationData::<Runtime>::kill();
    assert_noop!(
      Actors::actor_prepass(RuntimeOrigin::none()),
      pallet_deos_actors::Error::<Runtime>::PrepassContextIncomplete
    );
    assert!(Actors::block_resource_state().is_none());

    set_consensus_timestamp(1);
    assert_noop!(
      Actors::actor_prepass(RuntimeOrigin::none()),
      pallet_deos_actors::Error::<Runtime>::PrepassContextIncomplete
    );
    assert!(Actors::block_resource_state().is_none());

    polkadot_sdk::cumulus_pallet_parachain_system::ValidationData::<Runtime>::put(
      polkadot_sdk::cumulus_primitives_core::PersistedValidationData::default(),
    );
    assert_ok!(Actors::actor_prepass(RuntimeOrigin::none()));
    assert_eq!(
      Actors::block_resource_state().map(|state| state.phase()),
      Some(pallet_deos_actors::BlockResourcePhase::ExternalPhase)
    );
  });
}

#[test]
fn actor_prepass_executes_mandatory_base_work_without_legacy_cutoff() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let amount = 1_000u128;
    let actor_id = create_system(
      ALICE,
      manual_schedule(),
      None,
      transfer_contract_steps(BOB, AssetKind::Native, amount),
    );
    fund_native(actor_id, 100_000_000_000_000);
    let bob_before = native_balance(&BOB);
    assert_ok!(Actors::manual_trigger(
      RuntimeOrigin::signed(ALICE),
      actor_id
    ));
    assert_eq!(
      Actors::service_nodes(actor_id)
        .expect("manual trigger publishes canonical Service work")
        .eligible_from,
      2
    );
    assert_eq!(Actors::combined_queue_occupancy(), 0);
    let generation = Actors::service_nodes(actor_id).unwrap().generation;

    System::set_block_number(2);
    assert_eq!(Actors::on_initialize(2), Weight::zero());
    ensure_actor_prepass_context();
    let consumed = Actors::actor_prepass(RuntimeOrigin::none())
      .expect("mandatory prepass succeeds")
      .actual_weight
      .expect("mandatory prepass reports actual Weight");
    assert!(
      <crate::weights::pallet_deos_actors::SubstrateWeight<Runtime> as WeightInfo>::scheduler_on_initialize_cutoff()
        .all_lte(consumed)
    );
    assert!(Actors::prepass_execution_cutoff().is_none());
    let state = Actors::active_actor_state(actor_id).expect("completed Actor remains active");
    assert_eq!(state.identity.cycle_nonce, 1);
    assert_eq!(state.hot.cycle_state, pallet_deos_actors::CycleState::Idle);
    assert!(!state.hot.pending_signal);
    assert!(state.run_state.is_none());
    assert!(Actors::service_nodes(actor_id).is_none());
    assert!(Actors::deadline_handles(actor_id).is_none());
    let process = Actors::actor_processes(actor_id).expect("passive Idle retains process authority");
    assert_eq!(process.generation, generation);
    assert_eq!(process.last_attempted, Some(2));
    assert_eq!(process.residence, None);
    assert!(matches!(
      process.status,
      pallet_deos_actors::ProcessStatus::Disabled(disablement)
        if disablement.cause == pallet_deos_actors::ProcessDisableCause::Protocol
          && disablement.revival_authority == pallet_deos_actors::ProcessRevivalAuthority::Protocol
          && disablement.basis == pallet_deos_actors::SuspendedProcessBasis::Idle
    ));
    assert_eq!(Actors::combined_queue_occupancy(), 0);
    assert_eq!(native_balance(&BOB), bob_before.saturating_add(amount));
    assert!(has_actor_event(|event| {
      matches!(
        event,
        Event::CycleStarted {
          actor_id: id,
          cycle_nonce: 1,
        } if *id == actor_id
      )
    }));
  });
}

#[test]
fn mandatory_prepass_deadlines_survive_saturated_service_before_external_dispatch() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    set_consensus_timestamp(500);
    ensure_actor_prepass_context();
    assert_ok!(Actors::actor_prepass(RuntimeOrigin::none()));
    Actors::on_idle(1, Weight::MAX);
    Actors::on_finalize(1);
    let mut retry_step = make_step(Task::Transfer {
      to: BOB,
      asset: AssetKind::Native,
      amount: AmountResolution::Fixed(1_000_000 * crate::EXISTENTIAL_DEPOSIT),
    });
    retry_step.on_error = StepErrorPolicy::RetryLater { max_attempts: 2 };
    let mut schedule = manual_schedule();
    schedule.cooldown_blocks = 2;
    let sleeper = create_system(
      ALICE,
      schedule,
      None,
      BoundedVec::try_from(vec![retry_step]).unwrap(),
    );
    fund_native(sleeper, 1_000 * crate::EXISTENTIAL_DEPOSIT);
    assert_ok!(Actors::manual_trigger(
      RuntimeOrigin::signed(ALICE),
      sleeper
    ));
    System::set_block_number(2);
    set_consensus_timestamp(1_000);
    assert_ok!(Actors::actor_prepass(RuntimeOrigin::none()));
    assert_eq!(
      Actors::deadline_handles(sleeper).unwrap().key,
      WakeupKey::Block(4)
    );
    let run = Actors::actor_run_state(sleeper).unwrap();
    let custody = native_balance(&actor_account(sleeper));
    Actors::on_idle(2, Weight::MAX);
    Actors::on_finalize(2);
    let timer = create_system(ALICE, at_time_schedule(2), None, BoundedVec::default());
    let residents = (0..128)
      .map(|_| {
        let id = create_system(
          ALICE,
          manual_schedule(),
          None,
          transfer_contract_steps(BOB, AssetKind::Native, crate::EXISTENTIAL_DEPOSIT),
        );
        fund_native(id, 100 * crate::EXISTENTIAL_DEPOSIT);
        assert_ok!(Actors::manual_trigger(RuntimeOrigin::signed(ALICE), id));
        id
      })
      .collect::<Vec<_>>();
    System::set_block_number(4);
    set_consensus_timestamp(2_000);
    let consumed = Actors::actor_prepass(RuntimeOrigin::none())
      .unwrap()
      .actual_weight
      .unwrap();
    assert!(Actors::deadline_handles(sleeper).is_none());
    assert!(Actors::trigger_deadline_handles(timer).is_none());
    assert_eq!(Actors::actor_run_state(sleeper), Some(run));
    assert_eq!(native_balance(&actor_account(sleeper)), custody);
    for id in [sleeper, timer] {
      assert_eq!(Actors::service_nodes(id).unwrap().eligible_from, 5);
      assert_eq!(Actors::actor_identity(id).unwrap().cycle_nonce, 0);
    }
    let completed = residents
      .iter()
      .filter(|id| Actors::actor_identity(**id).unwrap().cycle_nonce == 1)
      .count();
    assert!(
      completed > 0 && completed < residents.len(),
      "ordinary Service remains resource-saturated"
    );
    let state = Actors::block_resource_state().unwrap();
    assert_eq!(
      state.phase(),
      pallet_deos_actors::BlockResourcePhase::ExternalPhase
    );
    assert_eq!(state.outstanding_reservations(), 0);
    assert!(
      !state.optional_actor_work_halted(),
      "capacity exhaustion is not an accounting fault"
    );
    let prepass_used = state
      .usage()
      .actor_control_used()
      .saturating_add(state.usage().actor_effect_used());
    assert_eq!(
      consumed, prepass_used,
      "hook actual and owning domains reconcile before external dispatch"
    );
    assert!(
      consumed.all_lte(
        BlockResourceBudgetValue::get()
          .limits()
          .actor_control()
          .saturating_add(BlockResourceBudgetValue::get().limits().actor_base_turn())
      )
    );
    let finalization = <Runtime as pallet_deos_actors::Config>::WeightInfo::scheduler_on_idle_base(
    )
    .saturating_add(<Runtime as pallet_deos_actors::Config>::WeightInfo::block_resource_finalize());
    assert!(
      state
        .usage()
        .actor_control_used()
        .saturating_add(finalization)
        .all_lte(BlockResourceBudgetValue::get().limits().actor_control())
    );
    let drain_actual = Actors::on_idle(4, Weight::MAX);
    let finalized = Actors::block_resource_state().unwrap();
    assert_eq!(
      finalized.phase(),
      pallet_deos_actors::BlockResourcePhase::Finalizable
    );
    assert!(!finalized.optional_actor_work_halted());
    assert_eq!(finalized.outstanding_reservations(), 0);
    assert_eq!(
      finalized
        .usage()
        .actor_control_used()
        .saturating_add(finalized.usage().actor_effect_used()),
      prepass_used.saturating_add(drain_actual),
      "Drain preserves the same exact domain attribution"
    );
    Actors::on_finalize(4);
  });
}

#[test]
fn resource_meter_extension_uses_generated_production_owner() {
  use polkadot_sdk::sp_runtime::traits::TransactionExtension;

  let extension = crate::configs::resource_meter::BlockResourceMeterExtension;
  let call = RuntimeCall::System(polkadot_sdk::frame_system::Call::remark { remark: Vec::new() });
  assert_eq!(
    extension.weight(&call),
    <crate::weights::pallet_deos_actors::SubstrateWeight<Runtime> as pallet_deos_actors::WeightInfo>::block_resource_meter_extension()
  );
}

#[test]
fn actor_control_uses_exact_one_third_of_schedulable_weight() {
  let budget = BlockResourceBudgetValue::get();
  let schedulable = crate::MAXIMUM_BLOCK_WEIGHT
    .checked_sub(&budget.fixed_envelope())
    .expect("configured fixed context fits maximum block");
  let limits = budget.limits();
  assert_eq!(
    limits.actor_control(),
    Weight::from_parts(schedulable.ref_time() / 3, schedulable.proof_size() / 3)
  );
  assert_eq!(
    limits
      .actor_control()
      .saturating_add(limits.shared_economic()),
    schedulable
  );
  type W = crate::weights::pallet_deos_actors::SubstrateWeight<Runtime>;
  let scan = W::dependency_scan_source_probe().saturating_add(
    W::process_dependency_scan_unit().max(W::process_dependency_scan_completion_unit()),
  );
  let mandatory = W::scheduler_on_initialize_cutoff()
    .saturating_add(Actors::deadline_service_weight_upper())
    .saturating_add(scan)
    .saturating_add(W::scheduler_on_idle_base())
    .saturating_add(W::block_resource_finalize());
  assert!(mandatory.all_lte(limits.actor_control()));
  println!(
    "ACTOR_CONTROL_THIRD_V1 limit={:?} mandatory={mandatory:?} available={:?}",
    limits.actor_control(),
    limits.actor_control().saturating_sub(mandatory),
  );
}

#[test]
fn actor_cutoff_capture_is_owned_by_actor_control() {
  assert_eq!(
    ActorControlInitializationWeight::get(),
    <crate::weights::pallet_deos_actors::SubstrateWeight<Runtime> as pallet_deos_actors::WeightInfo>::scheduler_on_initialize_cutoff()
  );
  assert_ne!(ActorControlInitializationWeight::get(), Weight::zero());
}

#[cfg(feature = "runtime-benchmarks")]
#[test]
fn session_rotation_benchmark_matches_trusted_production_topology() {
  use crate::configs::{RuntimeSessionRotation, staking_config::RuntimeNativeSecurityModeProvider};
  use pallet_session_rotation::{BenchmarkHelper, SessionRotation as Rotation};
  use pallet_staking::{NativeSecurityMode, NativeSecurityModeProvider};

  seeded_test_ext().execute_with(|| {
    // Portable staking benchmarks still need an explicit LP-backed fixture.
    RuntimeNativeSecurityModeProvider::benchmark_prepare_lp_backed_selection();
    assert_eq!(
      RuntimeNativeSecurityModeProvider::mode(),
      NativeSecurityMode::LpBackedSelection
    );
    RuntimeSessionRotation::prepare_rotation();
    assert_eq!(
      RuntimeNativeSecurityModeProvider::mode(),
      NativeSecurityMode::TrustedSet
    );
    let maximum: u32 =
      <Runtime as polkadot_sdk::pallet_collator_selection::Config>::MaxInvulnerables::get();
    let maximum = maximum as usize;
    assert_eq!(
      polkadot_sdk::pallet_session::QueuedKeys::<Runtime>::decode_len(),
      Some(maximum)
    );
    assert_eq!(
      polkadot_sdk::pallet_collator_selection::Invulnerables::<Runtime>::decode_len(),
      Some(maximum)
    );
    let previous = polkadot_sdk::pallet_aura::Authorities::<Runtime>::get();
    let replacement = Session::queued_keys()
      .into_iter()
      .map(|(_, keys)| keys.aura)
      .collect::<Vec<_>>();
    assert_eq!(previous.len(), maximum);
    assert_eq!(Session::validators().len(), maximum);
    assert_eq!(&previous[..maximum - 1], &replacement[..maximum - 1]);
    assert_ne!(previous.last(), replacement.last());
    assert!(polkadot_sdk::pallet_session::QueuedChanged::<Runtime>::get());
    RuntimeSessionRotation::rotate();
    RuntimeSessionRotation::verify_rotation();
    assert_eq!(
      polkadot_sdk::pallet_session::Validators::<Runtime>::decode_len(),
      Some(maximum)
    );
    assert_eq!(
      polkadot_sdk::pallet_aura::Authorities::<Runtime>::decode_len(),
      Some(maximum)
    );
    let mut roster =
      polkadot_sdk::pallet_collator_selection::Invulnerables::<Runtime>::get().into_inner();
    let mut oversized = roster.clone();
    oversized.push(ALICE);
    assert_noop!(
      crate::CollatorSelection::set_invulnerables(RuntimeOrigin::root(), oversized),
      polkadot_sdk::pallet_collator_selection::Error::<Runtime>::TooManyInvulnerables,
    );
    roster.truncate(2);
    assert_ok!(crate::CollatorSelection::set_invulnerables(
      RuntimeOrigin::root(),
      roster.clone(),
    ));
    // The already queued maximum remains active until the replacement's next rotation.
    RuntimeSessionRotation::rotate();
    assert_eq!(
      polkadot_sdk::pallet_aura::Authorities::<Runtime>::decode_len(),
      Some(maximum),
    );
    assert_eq!(
      polkadot_sdk::pallet_session::QueuedKeys::<Runtime>::decode_len(),
      Some(roster.len()),
    );
    RuntimeSessionRotation::rotate();
    assert_eq!(Session::validators(), roster);
    assert_eq!(
      polkadot_sdk::pallet_aura::Authorities::<Runtime>::get().into_inner(),
      Session::queued_keys()
        .into_iter()
        .map(|(_, keys)| keys.aura)
        .collect::<Vec<_>>(),
    );
  });
}

#[test]
fn session_rotation_hook_uses_the_generated_bounded_owner() {
  use polkadot_sdk::frame_executive::OnInitializeWithWeightRegistration;

  seeded_test_ext().execute_with(|| {
    let period = crate::configs::Period::get();
    // Independent prior charges catch accidental replacement of any FRAME class counter.
    for (class, weight) in [
      (DispatchClass::Mandatory, Weight::from_parts(11_000, 37)),
      (DispatchClass::Normal, Weight::from_parts(23_000, 53)),
      (DispatchClass::Operational, Weight::from_parts(31_000, 71)),
    ] {
      System::register_extra_weight_unchecked(weight, class);
    }
    let initial_weight = System::block_weight();
    let initial_index = Session::current_index();
    System::set_block_number(period - 1);
    assert_eq!(
      <(SessionRotation,) as OnInitializeWithWeightRegistration<Runtime>>::on_initialize_with_weight_registration(period - 1),
      Weight::zero(),
    );
    assert_eq!(System::block_weight(), initial_weight);
    assert_eq!(Session::current_index(), initial_index);

    System::set_block_number(period);
    assert_eq!(Session::on_initialize(period), Weight::zero());
    let generated = <crate::weights::pallet_session_rotation::SubstrateWeight<Runtime> as pallet_session_rotation::WeightInfo>::rotate_session();
    let before = System::block_weight();
    assert_eq!(
      <(SessionRotation,) as OnInitializeWithWeightRegistration<Runtime>>::on_initialize_with_weight_registration(period),
      generated,
    );
    assert_eq!(Session::current_index(), initial_index + 1);
    let mut expected = before;
    expected.accrue(generated, DispatchClass::Mandatory);
    assert_eq!(System::block_weight(), expected);
    assert_ne!(generated, Weight::zero());
  });
}

#[test]
fn governance_prefix_charge_is_registered_once_but_freeze_retains_its_maximum() {
  use pallet_governance::WeightInfo as _;
  use polkadot_sdk::frame_executive::OnInitializeWithWeightRegistration;
  use polkadot_sdk::sp_runtime::StateVersion;

  seeded_test_ext().execute_with(|| {
    type W = crate::weights::pallet_governance::SubstrateWeight<Runtime>;
    System::set_block_number(1);
    assert!(pallet_governance::PendingEnactments::<Runtime>::get().is_empty());
    assert_eq!(pallet_governance::LastProcessedEpoch::<Runtime>::get(), 0);
    let configured = BlockResourceBudgetValue::get();
    let maximum = GovernanceFixedWeight::get();
    let quiet = W::service_pending_enactments(0)
      .checked_add(&W::service_epoch_catch_up())
      .expect("quiet Governance declarations fit");
    let before = System::block_weight();
    // Invoke the SDK's actual per-pallet Executive registration wrapper, not a copied debit.
    let charged = <(crate::Governance,) as OnInitializeWithWeightRegistration<Runtime>>::on_initialize_with_weight_registration(1);
    assert_eq!(charged, quiet);
    assert_eq!(pallet_governance::LastProcessedEpoch::<Runtime>::get(), 1);
    let mut expected_registered = before;
    expected_registered.accrue(charged, DispatchClass::Mandatory);
    assert_eq!(System::block_weight(), expected_registered);
    assert!(charged.all_lte(maximum));
    assert_ne!(charged, maximum);

    let root_before_finalize = polkadot_sdk::sp_io::storage::root(StateVersion::V1);
    crate::Governance::on_finalize(1);
    assert_eq!(
      polkadot_sdk::sp_io::storage::root(StateVersion::V1),
      root_before_finalize
    );
    assert_eq!(System::block_weight(), expected_registered);
    ensure_actor_prepass_context();
    assert_ok!(Actors::actor_prepass(RuntimeOrigin::none()));
    let frozen = Actors::block_resource_state()
      .expect("ordinary Prepass freezes its resource state")
      .budget()
      .expect("Prepass budget is available");
    assert_eq!(frozen, configured);
    assert_eq!(frozen.fixed_envelope(), FixedBlockWeight::get());
    assert_eq!(System::block_weight(), expected_registered);

    let non_governance = configured
      .fixed_envelope()
      .checked_sub(&maximum)
      .expect("configured fixed composition contains Governance once");
    let declaration_only_replacement = non_governance
      .checked_add(&charged)
      .expect("counterfactual declaration sum fits");
    assert!(declaration_only_replacement.all_lte(frozen.fixed_envelope()));
    assert_ne!(declaration_only_replacement, frozen.fixed_envelope());
    let pair = |weight: Weight| [weight.ref_time(), weight.proof_size()];
    println!(
      "GOVERNANCE_PREFIX_OWNER_V1 {}",
      serde_json::json!({
        "governanceMaximum": pair(maximum),
        "registeredQuietCharge": pair(charged),
        "frozenFixed": pair(frozen.fixed_envelope()),
        "nonGovernanceConfiguredFixed": pair(non_governance),
        "declarationOnlyGovernanceReplacement": pair(declaration_only_replacement),
        "systemQuarter": pair(crate::MAXIMUM_BLOCK_WEIGHT / 4),
        "scope": "isolated real hook/SDK registration plus direct contextual Prepass; not full Executive, physical cost or an installed credit",
      })
    );
  });
}

#[cfg(not(feature = "runtime-benchmarks"))]
#[test]
fn message_queue_backlog_service_exceeds_context_quarter_headroom() {
  use codec::{Decode, DecodeAll};
  use polkadot_sdk::{
    cumulus_pallet_parachain_system::parachain_inherent::{
      BasicParachainInherentData, InboundDownwardMessages, InboundHrmpMessages, InboundMessagesData,
    },
    cumulus_pallet_xcmp_queue::WeightInfoExt as _,
    cumulus_primitives_core::{
      AggregateMessageOrigin, InboundDownwardMessage, InboundHrmpMessage, ParaId,
      XcmpMessageFormat, XcmpMessageHandler,
    },
    frame_executive::OnInitializeWithWeightRegistration,
    frame_support::{
      BoundedSlice,
      traits::{BuildGenesisConfig, EnqueueMessage, QueueFootprintQuery},
    },
    pallet_message_queue::MaxMessageLenOf,
    staging_xcm::{
      VersionedXcm,
      latest::{Instruction::ClearOrigin, Xcm},
    },
  };

  seeded_test_ext().execute_with(|| {
    polkadot_sdk::staging_parachain_info::GenesisConfig::<Runtime> {
      parachain_id: 100u32.into(),
      _config: Default::default(),
    }
    .build();
    System::set_block_number(1);
    let origin = AggregateMessageOrigin::Parent;
    let message = VersionedXcm::from(Xcm::<RuntimeCall>(Vec::new())).encode();
    let bounded: BoundedSlice<'_, u8, MaxMessageLenOf<Runtime>> =
      message.as_slice().try_into().unwrap();
    const MESSAGES: u64 = 2048;
    // Public queue preparation, not a claimed accepted relay/Executive ancestry.
    <MessageQueue as EnqueueMessage<AggregateMessageOrigin>>::enqueue_messages(
      core::iter::repeat_n(bounded, MESSAGES as usize),
      origin.clone(),
    );
    assert_eq!(MessageQueue::footprint(origin.clone()).storage.count, MESSAGES);
    let before = System::block_weight();
    let charged = <(MessageQueue,) as OnInitializeWithWeightRegistration<Runtime>>::on_initialize_with_weight_registration(1);
    let mut expected = before;
    expected.accrue(charged, DispatchClass::Mandatory);
    assert_eq!(System::block_weight(), expected);
    assert!(charged.all_lte(MessageQueueServiceWeight::get()));
    let remaining = MessageQueue::footprint(origin.clone()).storage.count;
    assert!(remaining > 0 && remaining < MESSAGES);
    let maximum = crate::configs::RuntimeBlockWeights::get().max_block;
    let quarter = Weight::from_parts(maximum.ref_time() / 4, maximum.proof_size() / 4);
    let context = MaximumContextMeasuredWeight::get();
    let headroom = quarter.checked_sub(&context).unwrap();
    assert!(charged.ref_time() > headroom.ref_time());
    let combined = charged.checked_add(&context).unwrap();
    assert!(combined.ref_time() > quarter.ref_time());
    assert!(combined.proof_size() <= quarter.proof_size());
    let pair = |weight: Weight| [weight.ref_time(), weight.proof_size()];
    println!(
      "MQ_CONTEXT_HEADROOM_COUNTEREXAMPLE_V1 {}",
      serde_json::json!({
        "queued": MESSAGES, "remaining": remaining,
        "registeredService": pair(charged), "serviceCap": pair(MessageQueueServiceWeight::get()),
        "contextDeclaration": pair(context), "quarter": pair(quarter),
        "servicePlusContextDeclaration": pair(combined),
        "ordinaryProcessor": true, "acceptedAncestryEstablished": false,
        "jointMaximumContextExecuted": false, "physicalQualification": false,
        "scope": "MQ prefix snapshot; context continuation reported separately; no complete Executive block",
      })
    );

    // Reuse the stored-Basic helper's exact operand, without its benchmark-only processor.
    let downward = (0..MaxInboundDownwardMessagesPerContext::get())
      .map(|_| InboundDownwardMessage { sent_at: 1, msg: vec![0; 65_536] })
      .collect::<Vec<_>>();
    let channels = MaxInboundHorizontalChannelsPerContext::get();
    let mut horizontal = BTreeMap::new();
    for index in 0..MaxInboundHorizontalMessagesPerContext::get() {
      horizontal.entry(ParaId::from(index % channels + 1))
        .or_insert_with(Vec::new)
        .push(InboundHrmpMessage { sent_at: 1, data: vec![0] });
    }
    let bytes = include_bytes!("../../fixtures/maximum-context-basic.scale");
    let data = BasicParachainInherentData::decode(&mut bytes.as_slice()).unwrap();
    assert_eq!(data.encode(), bytes.as_slice());
    let collection_limit = (maximum.proof_size() / 6) as usize;
    let mut limit = collection_limit;
    let downward = InboundDownwardMessages::new(downward).into_abridged(&mut limit);
    limit = limit.saturating_add(collection_limit);
    let horizontal = InboundHrmpMessages::from_map(horizontal).into_abridged(&mut limit);
    let inbound = InboundMessagesData::new(downward, horizontal);
    let (full, hashed) = inbound.downward_messages.messages();
    let full_downward = full.len() as u64;
    let hashed_downward = hashed.len();
    assert_eq!(full_downward, (maximum.proof_size() / 6 / 65_536).min(u64::from(MaxInboundDownwardMessagesPerContext::get())));
    assert_eq!(full.len() + hashed.len(), MaxInboundDownwardMessagesPerContext::get() as usize);
    assert!(full.iter().all(|message| message.msg.len() == 65_536));
    let (full, hashed) = inbound.horizontal_messages.messages();
    assert_eq!(full.len(), MaxInboundHorizontalMessagesPerContext::get() as usize);
    assert!(full.iter().all(|(_, message)| message.data == [0]));
    assert!(hashed.is_empty());
    assert_eq!(full.iter().map(|(sender, _)| *sender).collect::<BTreeSet<_>>().len(), channels as usize);
    assert_ok!(crate::apis::validate_inbound_messages_geometry(&inbound));
    let xcmp_bootstrap = <Runtime as polkadot_sdk::cumulus_pallet_xcmp_queue::Config>::WeightInfo::uncached_enqueue_xcmp_messages();
    let xcmp_limit = ReservedXcmpWeight::get();
    assert_eq!(xcmp_limit.proof_size(), 0);
    assert!(xcmp_bootstrap.proof_size() > xcmp_limit.proof_size());
    let before_context = System::block_weight();
    let transaction_level_key = polkadot_sdk::frame_support::storage::transactional::TRANSACTION_LEVEL_KEY;
    assert!(!polkadot_sdk::sp_io::storage::exists(transaction_level_key));
    polkadot_sdk::sp_io::storage::start_transaction();
    assert_ok!(crate::ParachainSystem::set_validation_data(RuntimeOrigin::none(), data, inbound));
    let after_context = System::block_weight();
    // The DMP prefix runs before the XCMP bootstrap refuses; do not censor incurred work.
    assert_eq!(MessageQueue::footprint(origin.clone()).storage.count, remaining + full_downward);
    assert_eq!(
      u64::from(polkadot_sdk::cumulus_pallet_parachain_system::ProcessedDownwardMessages::<Runtime>::get()),
      full_downward,
    );
    let delta = after_context.get(DispatchClass::Mandatory)
      .checked_sub(before_context.get(DispatchClass::Mandatory)).unwrap();
    assert_eq!(after_context.get(DispatchClass::Normal), before_context.get(DispatchClass::Normal));
    assert_eq!(after_context.get(DispatchClass::Operational), before_context.get(DispatchClass::Operational));
    polkadot_sdk::sp_io::storage::commit_transaction();
    assert!(!polkadot_sdk::sp_io::storage::exists(transaction_level_key));
    let context_registered = Some(delta);
    let registered_pair = context_registered.map(|weight| charged.checked_add(&weight).unwrap());
    println!(
      "MQ_CONTEXT_DIRECT_REGISTRATION_V1 {}",
      serde_json::json!({
        "mqRegistered": pair(charged), "contextDirectRegistered": context_registered.map(pair),
        "combinedRegistered": registered_pair.map(pair), "carriedContextDeclaration": pair(context),
        "quarter": pair(quarter), "combinedRegisteredFitsQuarter": registered_pair.map(|weight| weight.all_lte(quarter)),
        "debugAssertions": cfg!(debug_assertions), "contextCompleted": context_registered.is_some(),
        "xcmpLimit": pair(xcmp_limit), "xcmpUncachedBootstrap": pair(xcmp_bootstrap),
        "partialDmpEnqueueBeforeRefusalOrReturn": full_downward,
        "contextRollbackPreservesPriorMq": context_registered.is_none(),
        "fullDownward": full_downward, "hashedDownward": hashed_downward,
        "fullHorizontal": MaxInboundHorizontalMessagesPerContext::get(), "channels": channels,
        "oldParentBacklog": remaining, "provisionalAddedParentMessages": full_downward,
        "contextDidNotServiceParentBacklog": true,
        "bareBaseAndEncodedBytesIncluded": false,
        "completeExecutiveExecuted": false, "acceptedAncestryEstablished": false,
        "physicalQualification": false,
        "scope": "patched ordinary context returns controlled refusal in both profiles; retained allowance still does not qualify XCMP enqueue coverage",
      })
    );
    if context_registered.is_some() {
      let program = VersionedXcm::from(Xcm::<RuntimeCall>(vec![ClearOrigin]));
      let payload = program.encode();
      let mut wire = XcmpMessageFormat::ConcatenatedVersionedXcm.encode();
      wire.extend_from_slice(&payload);
      let mut cursor = wire.as_slice();
      assert_eq!(XcmpMessageFormat::decode(&mut cursor).unwrap(), XcmpMessageFormat::ConcatenatedVersionedXcm);
      let decoded = VersionedXcm::<RuntimeCall>::decode_all(&mut cursor).unwrap();
      assert_eq!(decoded.encode(), payload);
      let sender = ParaId::from(1u32);
      let cold_origin = AggregateMessageOrigin::Sibling(sender);
      assert_eq!(MessageQueue::footprint(cold_origin.clone()).storage.count, 0);
      let frame_before_handler = System::block_weight();
      let handler_weight = <XcmpQueue as XcmpMessageHandler>::handle_xcmp_messages(
        core::iter::once((sender, 1, wire.as_slice())), xcmp_limit,
      ).1;
      assert_eq!(handler_weight, Weight::zero());
      assert_eq!(MessageQueue::footprint(cold_origin.clone()).storage.count, 0);
      assert_eq!(System::block_weight(), frame_before_handler);
      // Independent queue admission control: no replacement handler budget is supplied.
      let root_before_control = polkadot_sdk::sp_io::storage::root(crate::VERSION.state_version());
      polkadot_sdk::sp_io::storage::start_transaction();
      let bounded: BoundedSlice<'_, u8, MaxMessageLenOf<Runtime>> = payload.as_slice().try_into().unwrap();
      <MessageQueue as EnqueueMessage<AggregateMessageOrigin>>::enqueue_message(bounded, cold_origin.clone());
      assert_eq!(MessageQueue::footprint(cold_origin.clone()).storage.count, 1);
      polkadot_sdk::sp_io::storage::rollback_transaction();
      assert_eq!(polkadot_sdk::sp_io::storage::root(crate::VERSION.state_version()), root_before_control);
      assert_eq!(MessageQueue::footprint(cold_origin).storage.count, 0);
      println!(
        "XCMP_COLD_PAYLOAD_BUDGET_REFUSAL_V1 {}",
        serde_json::json!({
          "sender": 1, "wireBytes": wire.len(), "versionedPayloadBytes": payload.len(),
          "codecValidNonemptyXcm": true, "instruction": "ClearOrigin",
          "configuredLimit": pair(xcmp_limit), "uncachedBootstrap": pair(xcmp_bootstrap),
          "handlerReturned": pair(handler_weight), "queuedAfterHandler": 0,
          "directQueueControlCount": 1, "controlRootRestored": true,
          "productionLimitUnchanged": ReservedXcmpWeight::get() == xcmp_limit,
          "budgetOverride": false, "acceptedRelayAncestry": false,
          "xcmExecutionSuccessClaimed": false, "physicalQualification": false,
          "scope": "one wire-valid cold sender callback; no full relay/context/Executive ancestry or replacement reserve",
        })
      );
    }
  });
}

#[cfg(not(feature = "runtime-benchmarks"))]
#[test]
fn xcmp_sdk_candidate_allowance_exposes_internal_and_outer_boundaries() {
  use codec::{Decode, DecodeAll};
  use cumulus_primitives_parachain_inherent::MessageQueueChain;
  use cumulus_test_relay_sproof_builder::RelayStateSproofBuilder;
  use polkadot_sdk::{
    cumulus_pallet_parachain_system::{
      ReservedXcmpWeightOverride,
      parachain_inherent::{
        BasicParachainInherentData, InboundDownwardMessages, InboundHrmpMessages,
        InboundMessagesData,
      },
    },
    cumulus_pallet_xcmp_queue::{WeightInfo, WeightInfoExt},
    cumulus_primitives_core::{
      AggregateMessageOrigin, PersistedValidationData, XcmpMessageFormat, XcmpMessageHandler,
      relay_chain::HeadData,
    },
    frame_executive::OnInitializeWithWeightRegistration,
    frame_support::{
      BoundedSlice,
      traits::{EnqueueMessage, QueueFootprintQuery},
    },
    frame_system::pallet_prelude::HeaderFor,
    pallet_message_queue::MaxMessageLenOf,
    sp_runtime::traits::Header as _,
    staging_xcm::{
      VersionedXcm,
      latest::{Instruction::ClearOrigin, Xcm},
    },
  };
  type W = <Runtime as polkadot_sdk::cumulus_pallet_xcmp_queue::Config>::WeightInfo;
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let payload = VersionedXcm::from(Xcm::<RuntimeCall>(vec![ClearOrigin])).encode();
    VersionedXcm::<RuntimeCall>::decode_all(&mut payload.as_slice()).unwrap();
    let bounded: BoundedSlice<'_, u8, MaxMessageLenOf<Runtime>> = payload.as_slice().try_into().unwrap();
    let mut wire = XcmpMessageFormat::ConcatenatedVersionedXcm.encode();
    wire.extend_from_slice(&payload);
    let mut wire_cursor = wire.as_slice();
    assert_eq!(
      XcmpMessageFormat::decode(&mut wire_cursor).unwrap(),
      XcmpMessageFormat::ConcatenatedVersionedXcm
    );
    assert_eq!(
      VersionedXcm::<RuntimeCall>::decode_all(&mut wire_cursor)
        .unwrap()
        .encode(),
      payload
    );
    assert!(wire_cursor.is_empty());
    let sender = ParaId::from(1u32);
    let sibling = AggregateMessageOrigin::Sibling(sender);
    let parent = AggregateMessageOrigin::Parent;
    // Actual registered earlier work, not a synthetic paid-prefix counter.
    <MessageQueue as EnqueueMessage<AggregateMessageOrigin>>::enqueue_message(bounded, parent.clone());
    let before_mq = System::block_weight();
    let prior_mq = <(MessageQueue,) as OnInitializeWithWeightRegistration<Runtime>>::on_initialize_with_weight_registration(1);
    let mut frame_before_context = before_mq;
    frame_before_context.accrue(prior_mq, DispatchClass::Mandatory);
    assert_eq!(System::block_weight(), frame_before_context);
    assert!(prior_mq.ref_time() > 0);
    assert_eq!(MessageQueue::footprint(parent.clone()).storage.count, 0);
    let root = || polkadot_sdk::sp_io::storage::root(crate::VERSION.state_version());
    let baseline_root = root();
    let cold_footprints =
      MessageQueue::get_batches_footprints(sibling.clone(), core::iter::once(bounded), 1);
    assert_eq!(cold_footprints.first_page_pos, 0);
    assert_eq!(cold_footprints.footprints.len(), 1);
    assert_eq!(cold_footprints.footprints[0].msgs_count, 1);
    assert_eq!(cold_footprints.footprints[0].size_in_bytes, payload.len());
    assert_eq!(cold_footprints.footprints[0].new_pages_count, 1);
    let cold_publication = W::enqueue_xcmp_messages(0, &cold_footprints.footprints[0], true);
    polkadot_sdk::sp_io::storage::start_transaction();
    <MessageQueue as EnqueueMessage<AggregateMessageOrigin>>::enqueue_message(bounded, sibling.clone());
    let tail_footprints =
      MessageQueue::get_batches_footprints(sibling.clone(), core::iter::once(bounded), 1);
    assert_eq!(tail_footprints.footprints.len(), 1);
    let tail_pos: u32 = tail_footprints.first_page_pos.try_into().unwrap();
    assert!(tail_pos > 0);
    assert_eq!(tail_footprints.footprints[0].msgs_count, 1);
    assert_eq!(tail_footprints.footprints[0].size_in_bytes, payload.len());
    assert_eq!(tail_footprints.footprints[0].new_pages_count, 0);
    let warm_publication = W::enqueue_xcmp_messages(tail_pos, &tail_footprints.footprints[0], false);
    let persisted_publication = W::enqueue_xcmp_messages(tail_pos, &tail_footprints.footprints[0], true);
    let legacy_footprints =
      MessageQueue::get_batches_footprints(sibling.clone(), core::iter::once(bounded), 1);
    let legacy_publication = W::enqueue_xcmp_messages(
      legacy_footprints.first_page_pos.try_into().unwrap(),
      legacy_footprints.search_best_by(|_| core::cmp::Ordering::Less),
      true,
    );
    assert_eq!(legacy_publication, persisted_publication);
    assert_eq!(warm_publication.ref_time(), persisted_publication.ref_time());
    assert_eq!(warm_publication.proof_size(), 0);
    assert!(persisted_publication.proof_size() > 0);
    let tail_pair_footprints = MessageQueue::get_batches_footprints(
      sibling.clone(),
      [bounded, bounded].into_iter(),
      1,
    );
    assert_eq!(tail_pair_footprints.footprints.len(), 2);
    assert_eq!(tail_pair_footprints.first_page_pos, tail_footprints.first_page_pos);
    assert_eq!(tail_pair_footprints.footprints[0], tail_footprints.footprints[0]);
    assert_eq!(tail_pair_footprints.footprints[1].msgs_count, 2);
    assert_eq!(tail_pair_footprints.footprints[1].size_in_bytes, payload.len() * 2);
    let tail_pair_partial_publication = W::enqueue_xcmp_messages(
      tail_pos,
      &tail_pair_footprints.footprints[0],
      false,
    );
    let tail_pair_full_publication = W::enqueue_xcmp_messages(
      tail_pos,
      &tail_pair_footprints.footprints[1],
      false,
    );
    assert_eq!(tail_pair_partial_publication, warm_publication);
    assert!(tail_pair_full_publication.any_gt(tail_pair_partial_publication));
    <MessageQueue as EnqueueMessage<AggregateMessageOrigin>>::enqueue_message(bounded, sibling.clone());
    let two_footprints =
      MessageQueue::get_batches_footprints(sibling.clone(), core::iter::once(bounded), 1);
    assert_eq!(two_footprints.footprints.len(), 1);
    let two_pos: u32 = two_footprints.first_page_pos.try_into().unwrap();
    assert!(two_pos > tail_pos);
    assert_eq!(two_footprints.footprints[0].msgs_count, 1);
    assert_eq!(two_footprints.footprints[0].size_in_bytes, payload.len());
    assert_eq!(two_footprints.footprints[0].new_pages_count, 0);
    let ready_tail_warm_publication =
      W::enqueue_xcmp_messages(two_pos, &two_footprints.footprints[0], false);
    assert_eq!(ready_tail_warm_publication.proof_size(), 0);
    assert!(ready_tail_warm_publication.any_gt(warm_publication));
    polkadot_sdk::sp_io::storage::rollback_transaction();
    assert_eq!(root(), baseline_root);
    let bootstrap = W::uncached_enqueue_xcmp_messages();
    let decoder_base = W::take_first_concatenated_xcm(0);
    let decode = W::take_first_concatenated_xcm(payload.len().try_into().unwrap());
    assert!(decode.any_gt(decoder_base));
    // Selected 0.36 settles the per-message decoder through bootstrap + message length;
    // there is no separate page-access owner.
    let cold_page = bootstrap
      .checked_add(&decode)
      .and_then(|weight| weight.checked_add(&cold_publication))
      .unwrap();
    let warm_page = decode.checked_add(&warm_publication).unwrap();
    let allowance = cold_page.checked_add(&warm_page).unwrap();
    assert!(allowance.proof_size() > 0);
    // This finite SDK-meter model is not a legal-domain/physical production bound.
    polkadot_sdk::sp_io::storage::start_transaction();
    ReservedXcmpWeightOverride::<Runtime>::put(allowance);
    let downward = InboundDownwardMessage { sent_at: 1, msg: payload.clone() };
    let mut builder = RelayStateSproofBuilder::default();
    builder.para_id = crate::ParachainInfo::parachain_id();
    builder.dmq_mqc_head = Some(MessageQueueChain::default().extend_downward(&downward).head());
    builder.included_para_head = Some(HeadData(HeaderFor::<Runtime>::new(0, Default::default(), Default::default(), Default::default(), Default::default()).encode()));
    let messages = [1, 2]
      .into_iter()
      .map(|sent_at| InboundHrmpMessage { sent_at, data: wire.clone() })
      .collect::<Vec<_>>();
    let mut head = MessageQueueChain::default();
    for message in &messages { head.extend_hrmp(message); }
    let channel = builder.upsert_inbound_channel(sender);
    channel.max_message_size = 65_536;
    channel.mqc_head = Some(head.head());
    let (relay_parent_storage_root, relay_chain_state) = builder.into_state_root_and_proof();
    let basic = BasicParachainInherentData {
      validation_data: PersistedValidationData { relay_parent_number: 2, relay_parent_storage_root, max_pov_size: crate::MAXIMUM_BLOCK_WEIGHT.proof_size().try_into().unwrap(), ..Default::default() },
      relay_chain_state, relay_parent_descendants: Vec::new(), collator_peer_id: None,
    };
    let mut size_limit = (crate::MAXIMUM_BLOCK_WEIGHT.proof_size() / 6) as usize;
    let dmp = InboundDownwardMessages::new(vec![downward]).into_abridged(&mut size_limit);
    size_limit += (crate::MAXIMUM_BLOCK_WEIGHT.proof_size() / 6) as usize;
    let hrmp = InboundHrmpMessages::from_map(BTreeMap::from([(sender, messages)])).into_abridged(&mut size_limit);
    let inbound = InboundMessagesData::new(dmp, hrmp);
    assert_ok!(crate::apis::validate_inbound_messages_geometry(&inbound));
    assert_ok!(crate::ParachainSystem::set_validation_data(
      RuntimeOrigin::none(), basic.clone(), inbound.clone(),
    ));
    assert_eq!(MessageQueue::footprint(parent.clone()).storage.count, 1);
    assert_eq!(MessageQueue::footprint(sibling.clone()).storage.count, 2);
    let dmp_charge = <polkadot_sdk::cumulus_pallet_parachain_system::weights::SubstrateWeight<Runtime> as polkadot_sdk::cumulus_pallet_parachain_system::WeightInfo>::enqueue_inbound_downward_messages(1);
    // Empty unincluded segment: consensus read + prune(2r/1w) + HRMP(2r/3w).
    let caller_charge = <Runtime as polkadot_sdk::frame_system::Config>::DbWeight::get().reads_writes(5, 4);
    let context_charge = dmp_charge.checked_add(&allowance).and_then(|w| w.checked_add(&caller_charge)).unwrap();
    let mut context_frame = frame_before_context.clone();
    context_frame.accrue(context_charge, DispatchClass::Mandatory);
    // `polkadot-stable2611` has no page-access owner: the handler charges the decoder per
    // message and the batch publication owner, then reports what it consumed. This model
    // therefore bounds the charge instead of predicting it exactly; an exact 2611 XCMP price
    // belongs to the M3 inbound card.
    let observed = System::block_weight();
    let observed_mandatory = *observed.get(DispatchClass::Mandatory);
    let expected_ceiling = *context_frame.get(DispatchClass::Mandatory);
    let floor = frame_before_context
      .get(DispatchClass::Mandatory)
      .saturating_add(dmp_charge)
      .saturating_add(caller_charge);
    assert!(observed_mandatory.all_lte(expected_ceiling));
    assert!(observed_mandatory.all_gte(floor));
    println!(
      "XCMP_CANDIDATE_ALLOWANCE_BOUND_V1 {}",
      serde_json::json!({
        "bootstrap": [bootstrap.ref_time(), bootstrap.proof_size()],
        "decode": [decode.ref_time(), decode.proof_size()],
        "coldPublication": [cold_publication.ref_time(), cold_publication.proof_size()],
        "warmPublication": [warm_publication.ref_time(), warm_publication.proof_size()],
        "candidateAllowance": [allowance.ref_time(), allowance.proof_size()],
        "observedMandatory": [observed_mandatory.ref_time(), observed_mandatory.proof_size()],
        "modelIsUpperBound": true, "priceQualified": false,
      })
    );
    // The retired page-access owner no longer exists; the selected decoder charge and the
    // actual persisted enqueue tail above carry the model's proof cost.
    assert_ne!(root(), baseline_root);
    // Deliberate outer rejection after publication, not an Executive/root-invalid block.
    polkadot_sdk::sp_io::storage::rollback_transaction();
    assert_eq!(root(), baseline_root);
    assert_eq!(System::block_weight(), frame_before_context);
    assert_eq!(MessageQueue::footprint(parent.clone()).storage.count, 0);
    assert_eq!(MessageQueue::footprint(sibling.clone()).storage.count, 0);
    assert!(ReservedXcmpWeightOverride::<Runtime>::get().is_none());
    let mut refusals = Vec::new();
    // A funded decoder with no publication capacity must not manufacture an empty queue.
    // `polkadot-stable2611` may commit the opaque capability status before the page budget is
    // exhausted, so a refused page does not leave the root untouched. Require instead that the
    // refusal is repeatable — the same root twice — and that no queue custody appears.
    let refused_root = |limit: Weight| {
      polkadot_sdk::sp_io::storage::start_transaction();
      let used = <XcmpQueue as XcmpMessageHandler>::handle_xcmp_messages(
        core::iter::once((sender, 1, wire.as_slice())),
        limit,
      )
      .1;
      assert!(used.all_lte(limit));
      assert_eq!(MessageQueue::footprint(sibling.clone()).storage.count, 0);
      let root = root();
      polkadot_sdk::sp_io::storage::rollback_transaction();
      root
    };
    let empty_limit = bootstrap.checked_add(&decode).unwrap();
    let first_refusal = refused_root(empty_limit);
    let second_refusal = refused_root(empty_limit);
    assert_eq!(first_refusal, second_refusal);
    assert_eq!(root(), baseline_root);
    polkadot_sdk::sp_io::storage::start_transaction();
    <MessageQueue as EnqueueMessage<AggregateMessageOrigin>>::enqueue_message(bounded, sibling.clone());
    let prefix_root = root();
    // No separate page-access owner: bootstrap is the fixed initialization charge and each
    // message pays its selected actual encoding decode plus the actual enqueue tail publication.
    let initialization = bootstrap;
    // Same context, old MQ registration and packets; only the target queue now starts with a ready tail.
    // The second processed page lands at the next selected tail position, not the first tail.
    let with_ready_tail = initialization
      + decode + decode + persisted_publication + ready_tail_warm_publication;
    let context_with_ready_tail = dmp_charge + with_ready_tail + caller_charge;
    polkadot_sdk::sp_io::storage::start_transaction();
    ReservedXcmpWeightOverride::<Runtime>::put(with_ready_tail);
    assert_ok!(crate::ParachainSystem::set_validation_data(
      RuntimeOrigin::none(), basic, inbound,
    ));
    assert_eq!(MessageQueue::footprint(parent).storage.count, 1);
    assert_eq!(MessageQueue::footprint(sibling.clone()).storage.count, 3);
    let mut frame_with_ready_tail = frame_before_context.clone();
    frame_with_ready_tail.accrue(context_with_ready_tail, DispatchClass::Mandatory);
    assert_eq!(System::block_weight(), frame_with_ready_tail);
    polkadot_sdk::sp_io::storage::rollback_transaction();
    assert_eq!(root(), prefix_root);
    assert_eq!(System::block_weight(), frame_before_context);
    let decode_edge = initialization.checked_add(&decode).unwrap();
    let publication_edge = decode_edge.checked_add(&persisted_publication).unwrap();
    for (label, limit, publishes) in [
      ("exact", publication_edge, true),
      ("decode-ref-1", decode_edge.checked_sub(&Weight::from_parts(1, 0)).unwrap(), false),
      ("persisted-tail-proof-1", publication_edge.checked_sub(&Weight::from_parts(0, 1)).unwrap(), false),
      ("publication-ref-1", publication_edge.checked_sub(&Weight::from_parts(1, 0)).unwrap(), false),
    ] {
      polkadot_sdk::sp_io::storage::start_transaction();
      let returned = <XcmpQueue as XcmpMessageHandler>::handle_xcmp_messages(core::iter::once((sender, 1, wire.as_slice())), limit).1;
      assert!(returned.all_lte(limit));
      assert_eq!(MessageQueue::footprint(sibling.clone()).storage.count, 1 + u64::from(publishes));
      if publishes { assert_eq!(returned, publication_edge); }
      else { assert_eq!(root(), prefix_root); }
      polkadot_sdk::sp_io::storage::rollback_transaction();
      assert_eq!(root(), prefix_root);
      assert_eq!(System::block_weight(), frame_before_context);
      refusals.push(serde_json::json!({"boundary": label, "limit": [limit.ref_time(), limit.proof_size()], "returned": [returned.ref_time(), returned.proof_size()], "published": publishes, "admissionInvariantViolated": false}));
    }
    // A malformed first packet pays counted decode work but does not destroy funded initialization.
    polkadot_sdk::sp_io::storage::start_transaction();
    let truncated = &payload[..payload.len() - 1];
    let mut invalid_wire = XcmpMessageFormat::ConcatenatedVersionedXcm.encode();
    invalid_wire.extend_from_slice(truncated);
    // A truncated Simple decode fails before the byte-scaled extra is charged, so the
    // malformed page pays bootstrap plus only the decoder base.
    let truncated_decode = W::take_first_concatenated_xcm(truncated.len().try_into().unwrap());
    assert!(truncated_decode.any_gt(decoder_base));
    let malformed_page = bootstrap.checked_add(&decoder_base).unwrap();
    // The malformed page ends with an empty batch but still records the sender as known, so
    // the second page skips the first-sender bootstrap/proof and pays the warm tail quote.
    let recovery_limit = malformed_page
      .checked_add(&decode)
      .and_then(|weight| weight.checked_add(&warm_publication))
      .unwrap();
    let (recovery_processed, recovery_used) =
      <XcmpQueue as XcmpMessageHandler>::handle_xcmp_messages(
        [(sender, 1, invalid_wire.as_slice()), (sender, 1, wire.as_slice())].into_iter(),
        recovery_limit,
      );
    assert_eq!(recovery_processed, 2);
    assert_eq!(recovery_used, recovery_limit);
    assert_eq!(MessageQueue::footprint(sibling.clone()).storage.count, 2);
    polkadot_sdk::sp_io::storage::rollback_transaction();
    assert_eq!(root(), prefix_root);
    assert_eq!(MessageQueue::footprint(sibling.clone()).storage.count, 1);
    // Isolated malformed-only first Simple page on the same seeded tail, in its own rolled-back
    // invocation. The combined recovery above proves that a latched first-sender initialization
    // still carries the following valid page; it can only assert the *sum* of the two pages, so
    // an accidental extra charge on the malformed page could be masked by an undercharge on the
    // valid one. This separate invocation receives the same generous allowance and isolates the
    // malformed page's own settlement: exactly one page processed and exactly
    // bootstrap + decoder base charged, so a byte-scaled decoder extra, a publication quote, or a
    // second bootstrap would move `used` away from `malformed_page`. Custody and root must stay
    // at the seeded tail because an empty decoded batch writes nothing.
    polkadot_sdk::sp_io::storage::start_transaction();
    let (malformed_only_processed, malformed_only_used) =
      <XcmpQueue as XcmpMessageHandler>::handle_xcmp_messages(
        core::iter::once((sender, 1, invalid_wire.as_slice())),
        recovery_limit,
      );
    assert_eq!(malformed_only_processed, 1);
    assert_eq!(malformed_only_used, malformed_page);
    assert!(malformed_only_used.any_lt(recovery_limit));
    assert_eq!(MessageQueue::footprint(sibling.clone()).storage.count, 1);
    assert_eq!(root(), prefix_root);
    polkadot_sdk::sp_io::storage::rollback_transaction();
    assert_eq!(root(), prefix_root);
    assert_eq!(MessageQueue::footprint(sibling.clone()).storage.count, 1);
    polkadot_sdk::sp_io::storage::rollback_transaction();
    assert_eq!(root(), baseline_root);
    assert_eq!(MessageQueue::footprint(sibling.clone()).storage.count, 0);
    assert_eq!(System::block_weight(), frame_before_context);
    assert_eq!(ReservedXcmpWeight::get().proof_size(), 0);
    println!("XCMP_SDK_ADMISSION_BOUNDARY_V1 {}", serde_json::json!({
      "candidateInternalAllowance": [allowance.ref_time(), allowance.proof_size()],
      "contextChargedBeforeCallerRollback": [context_charge.ref_time(), context_charge.proof_size()],
      "readyTailInternalAllowance": [with_ready_tail.ref_time(), with_ready_tail.proof_size()],
      "readyTailContextCharged": [context_with_ready_tail.ref_time(), context_with_ready_tail.proof_size()],
      "priorMqCharge": [prior_mq.ref_time(), prior_mq.proof_size()],
      "coldAndSameInvocationWarmEnqueued": 2, "dmpEnqueued": 1,
      "refusals": refusals, "debugAssertions": cfg!(debug_assertions),
      "malformedThenFundedWarmRecovered": true, "emptyCandidatePreservesRoot": true,
      "malformedOnlyFirstPageControl": {
        "processed": malformed_only_processed,
        "used": [malformed_only_used.ref_time(), malformed_only_used.proof_size()],
        "exactBootstrapPlusDecoderBase": true, "custodyPreserved": true, "rootPreserved": true,
      },
      "rootAndPriorMqRestored": true, "physicalQualification": false,
      "productionAllowanceChanged": false, "acceptedExecutiveHistory": false,
      "scope": "coherent native context and finite SDK-meter allowance; test-local override rolled back; no full-domain bound or production repair",
    }));
  });
}

#[cfg(not(feature = "runtime-benchmarks"))]
#[test]
fn xcmp_failed_bootstrap_cache_reuse_exposes_unpaid_sender_initialization() {
  use polkadot_sdk::{
    cumulus_pallet_xcmp_queue::{WeightInfo, WeightInfoExt},
    cumulus_primitives_core::{AggregateMessageOrigin, XcmpMessageFormat, XcmpMessageHandler},
    frame_support::{BoundedSlice, traits::QueueFootprintQuery},
    pallet_message_queue::MaxMessageLenOf,
    staging_xcm::{
      VersionedXcm,
      latest::{Instruction::ClearOrigin, Xcm},
    },
  };
  type W = <Runtime as polkadot_sdk::cumulus_pallet_xcmp_queue::Config>::WeightInfo;
  seeded_test_ext().execute_with(|| {
    let sender = ParaId::from(1u32);
    let origin = AggregateMessageOrigin::Sibling(sender);
    let payload = VersionedXcm::from(Xcm::<RuntimeCall>(vec![ClearOrigin])).encode();
    let bounded: BoundedSlice<'_, u8, MaxMessageLenOf<Runtime>> = payload.as_slice().try_into().unwrap();
    let mut wire = XcmpMessageFormat::ConcatenatedVersionedXcm.encode();
    wire.extend_from_slice(&payload);
    assert_eq!(MessageQueue::footprint(origin.clone()).storage.count, 0);
    let footprints = MessageQueue::get_batches_footprints(origin.clone(), core::iter::once(bounded), 1);
    let publication = W::enqueue_xcmp_messages(footprints.first_page_pos.try_into().unwrap(), footprints.search_best_by(|_| core::cmp::Ordering::Less), false);
    let without_bootstrap = W::take_first_concatenated_xcm(payload.len().try_into().unwrap()).checked_add(&publication).unwrap();
    let bootstrap = W::uncached_enqueue_xcmp_messages();
    let limit = ReservedXcmpWeight::get();
    assert!(!bootstrap.all_lte(limit));
    assert!(without_bootstrap.all_lte(limit));
    let cold_quote = bootstrap.checked_add(&without_bootstrap).unwrap();
    assert!(cold_quote.any_gt(limit));
    let frame = System::block_weight();
    let root = || polkadot_sdk::sp_io::storage::root(crate::VERSION.state_version());
    let before = root();
    polkadot_sdk::sp_io::storage::start_transaction();
    let returned = <XcmpQueue as XcmpMessageHandler>::handle_xcmp_messages(core::iter::repeat_n((sender, 1, wire.as_slice()), 2), limit).1;
    assert_eq!(returned, Weight::zero());
    assert!(returned.all_lte(limit));
    assert_eq!(MessageQueue::footprint(origin.clone()).storage.count, 0);
    assert_eq!(root(), before);
    assert_eq!(System::block_weight(), frame);
    polkadot_sdk::sp_io::storage::rollback_transaction();
    assert_eq!(root(), before);
    assert_eq!(MessageQueue::footprint(origin).storage.count, 0);
    assert_eq!(System::block_weight(), frame);
    println!("XCMP_FAILED_BOOTSTRAP_CACHE_V1 {}", serde_json::json!({
      "suppliedLimit": [limit.ref_time(), limit.proof_size()],
      "requiredBootstrap": [bootstrap.ref_time(), bootstrap.proof_size()],
      "coldSdkQuote": [cold_quote.ref_time(), cold_quote.proof_size()],
      "returned": [returned.ref_time(), returned.proof_size()],
      "packets": 2, "queuedBeforeRollback": 0,
      "bootstrapFunded": false, "debugAssertions": cfg!(debug_assertions),
      "rootRestored": true, "physicalQualification": false, "acceptedRelayHistory": false,
      "productionAllowanceChanged": false,
      "scope": "repaired funded-cache admission under unchanged configured allowance; two valid packets refuse without publication; no accepted relay ancestry or physical qualification",
    }));
  });
}
#[cfg(not(feature = "runtime-benchmarks"))]
#[test]
fn xcmp_sdk_packet_geometry_does_not_bound_decoded_message_charge_to_quarter() {
  use codec::DecodeAll;
  use polkadot_sdk::{
    cumulus_pallet_xcmp_queue::{WeightInfo, WeightInfoExt},
    cumulus_primitives_core::XcmpMessageFormat,
    staging_xcm::{
      VersionedXcm,
      latest::{Instruction::ClearOrigin, Xcm},
    },
  };
  type W = <Runtime as polkadot_sdk::cumulus_pallet_xcmp_queue::Config>::WeightInfo;
  let payload = VersionedXcm::from(Xcm::<RuntimeCall>(vec![ClearOrigin])).encode();
  VersionedXcm::<RuntimeCall>::decode_all(&mut payload.as_slice()).unwrap();
  let packet_limit = 65_536usize;
  let header = XcmpMessageFormat::ConcatenatedVersionedXcm.encode();
  let messages_per_packet = (packet_limit - header.len()) / payload.len();
  let mut packet = header;
  for _ in 0..messages_per_packet {
    packet.extend_from_slice(&payload);
  }
  assert!(packet.len() <= packet_limit);
  let packet_count = 4u32;
  assert_ok!(
    ContextMessageLimits::new(
      MaxInboundDownwardMessagesPerContext::get(),
      MaxInboundHorizontalMessagesPerContext::get(),
      MaxInboundHorizontalChannelsPerContext::get()
    )
    .validate(ContextMessageGeometry::new(
      0,
      0,
      packet_count,
      0,
      packet_count
    ))
  );
  assert!(
    packet.len() * (packet_count as usize)
      < (crate::MAXIMUM_BLOCK_WEIGHT.proof_size() / 6) as usize
  );
  let decoded = messages_per_packet as u64 * packet_count as u64;
  let charged_decode = W::take_first_concatenated_xcm(payload.len().try_into().unwrap())
    .checked_mul(decoded)
    .unwrap();
  let bootstrap = W::uncached_enqueue_xcmp_messages()
    .checked_mul(packet_count as u64)
    .unwrap();
  let partial_handler = bootstrap.checked_add(&charged_decode).unwrap();
  let partial_joint = MessageQueueServiceWeight::get()
    .checked_add(&partial_handler)
    .unwrap();
  let quarter = crate::MAXIMUM_BLOCK_WEIGHT / 4;
  assert!(partial_joint.ref_time() > quarter.ref_time());
  assert!(partial_joint.proof_size() < quarter.proof_size());
  println!(
    "XCMP_SDK_PACKET_DOMAIN_V1 {}",
    serde_json::json!({
      "packets": packet_count, "packetBytes": packet.len(), "decodedXcms": decoded,
      "decodePlusBootstrap": [partial_handler.ref_time(), partial_handler.proof_size()],
      "mqCapPlusPartialHandler": [partial_joint.ref_time(), partial_joint.proof_size()],
      "quarter": [quarter.ref_time(), quarter.proof_size()],
      "scope": "supported packet/count shape and current SDK charge algebra only; publication/DMP/OtherFixed omitted, not a dispatched context, joint ancestry, physical lower bound or qualified complete owner",
    })
  );
}
#[test]
fn message_queue_service_is_fixed_initialize_work_not_external_idle_work() {
  use polkadot_sdk::frame_executive::OnInitializeWithWeightRegistration;
  use polkadot_sdk::pallet_message_queue::WeightInfo as _;
  use polkadot_sdk::sp_runtime::StateVersion;

  assert!(MessageQueue::index() < Actors::index());
  assert_eq!(
    <<Runtime as polkadot_sdk::pallet_message_queue::Config>::ServiceWeight as Get<
      Option<Weight>,
    >>::get(),
    Some(MessageQueueServiceWeight::get())
  );
  assert_eq!(
    <<Runtime as polkadot_sdk::pallet_message_queue::Config>::IdleMaxServiceWeight as Get<
      Option<Weight>,
    >>::get(),
    None
  );
  assert!(XcmpQueue::index() < Actors::index());
  assert_ne!(XcmpQueue::on_idle_weight(), Weight::zero());

  seeded_test_ext().execute_with(|| {
    type W = <Runtime as polkadot_sdk::pallet_message_queue::Config>::WeightInfo;
    System::set_block_number(1);
    assert!(polkadot_sdk::pallet_message_queue::ServiceHead::<Runtime>::get().is_none());
    let configured = BlockResourceBudgetValue::get();
    let before = System::block_weight();
    let charged = <(MessageQueue,) as OnInitializeWithWeightRegistration<Runtime>>::on_initialize_with_weight_registration(1);
    assert_eq!(charged, W::bump_service_head());
    assert_ne!(charged, Weight::zero());
    assert!(charged.all_lte(MessageQueueServiceWeight::get()));
    assert_ne!(charged, MessageQueueServiceWeight::get());
    let mut expected_registered = before;
    expected_registered.accrue(charged, DispatchClass::Mandatory);
    assert_eq!(System::block_weight(), expected_registered);
    assert!(polkadot_sdk::pallet_message_queue::ServiceHead::<Runtime>::get().is_none());

    ensure_actor_prepass_context();
    assert_ok!(Actors::actor_prepass(RuntimeOrigin::none()));
    let frozen = Actors::block_resource_state()
      .expect("ordinary Prepass freezes the resource state")
      .budget()
      .expect("Prepass budget is available");
    assert_eq!(frozen, configured);
    assert_eq!(System::block_weight(), expected_registered);

    let root_after_prepass = polkadot_sdk::sp_io::storage::root(StateVersion::V1);
    let idle = MessageQueue::on_idle(1, Weight::MAX);
    assert_eq!(idle, Weight::zero());
    MessageQueue::on_finalize(1);
    assert_eq!(
      polkadot_sdk::sp_io::storage::root(StateVersion::V1),
      root_after_prepass
    );
    assert_eq!(System::block_weight(), expected_registered);
    let pair = |weight: Weight| [weight.ref_time(), weight.proof_size()];
    println!(
      "MESSAGE_QUEUE_PREFIX_OWNER_V1 {}",
      serde_json::json!({
        "configuredServiceCap": pair(MessageQueueServiceWeight::get()),
        "registeredEmptyRingCharge": pair(charged),
        "idleCharge": pair(idle),
        "frozenFixed": pair(frozen.fixed_envelope()),
        "scope": "empty ready ring, native hook/SDK registration and direct contextual Prepass; no processor, full Executive, physical cost or installed credit",
      })
    );
  });
}

#[test]
fn shared_parachain_inherent_exposes_complete_context_geometry() {
  use polkadot_sdk::cumulus_pallet_parachain_system::parachain_inherent::{
    InboundDownwardMessages, InboundHrmpMessages, InboundMessagesData,
  };

  let downward = InboundDownwardMessages::new(vec![
    InboundDownwardMessage {
      sent_at: 1,
      msg: vec![1],
    },
    InboundDownwardMessage {
      sent_at: 2,
      msg: vec![2],
    },
  ]);
  let mut downward_full_bytes = 1usize;
  let downward = downward.into_abridged(&mut downward_full_bytes);

  let mut horizontal = BTreeMap::new();
  horizontal.insert(
    ParaId::from(2_001u32),
    vec![InboundHrmpMessage {
      sent_at: 1,
      data: vec![1],
    }],
  );
  horizontal.insert(
    ParaId::from(2_002u32),
    vec![InboundHrmpMessage {
      sent_at: 2,
      data: vec![2],
    }],
  );
  let mut horizontal_full_bytes = 1usize;
  let horizontal =
    InboundHrmpMessages::from_map(horizontal).into_abridged(&mut horizontal_full_bytes);
  let data = InboundMessagesData::new(downward, horizontal);

  let (downward_full, downward_hashed) = data.downward_messages.messages();
  let (horizontal_full, horizontal_hashed) = data.horizontal_messages.messages();
  let channels = horizontal_full
    .iter()
    .map(|(sender, _)| *sender)
    .chain(horizontal_hashed.iter().map(|(sender, _)| *sender))
    .collect::<BTreeSet<_>>();
  let geometry = ContextMessageGeometry::new(
    u32::try_from(downward_full.len()).unwrap_or(u32::MAX),
    u32::try_from(downward_hashed.len()).unwrap_or(u32::MAX),
    u32::try_from(horizontal_full.len()).unwrap_or(u32::MAX),
    u32::try_from(horizontal_hashed.len()).unwrap_or(u32::MAX),
    u32::try_from(channels.len()).unwrap_or(u32::MAX),
  );
  let limits = ContextMessageLimits::new(2, 2, 2);
  assert_eq!(limits.validate(geometry), Ok(()));
  assert_eq!(
    crate::apis::validate_inbound_messages_geometry(&data),
    Ok(())
  );
}

#[test]
#[allow(deprecated)] // The runtime Executive still uses this SDK bare-validation trait.
fn runtime_context_validator_accepts_exact_dmp_and_rejects_full_mixed_and_channel_overflow() {
  use crate::configs::unsigned::RuntimeUnsignedValidator;
  use polkadot_sdk::{
    cumulus_pallet_parachain_system::parachain_inherent::{
      BasicParachainInherentData, InboundDownwardMessages, InboundHrmpMessages, InboundMessagesData,
    },
    sp_runtime::{traits::ValidateUnsigned, transaction_validity::InvalidTransaction},
  };

  // Empty Basic data deliberately tests count admission only, never context dispatch.
  let check = |inbound: InboundMessagesData,
               expected: Result<(), pallet_deos_actors::BlockResourceError>| {
    assert_eq!(
      crate::apis::validate_inbound_messages_geometry(&inbound),
      expected
    );
    let call = RuntimeCall::ParachainSystem(
      polkadot_sdk::cumulus_pallet_parachain_system::Call::set_validation_data {
        data: BasicParachainInherentData {
          validation_data: Default::default(),
          relay_chain_state: polkadot_sdk::sp_trie::StorageProof::empty(),
          relay_parent_descendants: Vec::new(),
          collator_peer_id: None,
        },
        inbound_messages_data: inbound,
      },
    );
    assert_eq!(
      RuntimeUnsignedValidator::pre_dispatch(&call),
      expected.map_err(|_| InvalidTransaction::ExhaustsResources.into()),
    );
  };
  let expected = |count, cap| {
    if count <= cap {
      Ok(())
    } else {
      Err(pallet_deos_actors::BlockResourceError::ContextGeometryExceeded)
    }
  };
  let empty_horizontal = || {
    let mut bytes = usize::MAX;
    InboundHrmpMessages::from_map(BTreeMap::new()).into_abridged(&mut bytes)
  };
  let empty_downward = || {
    let mut bytes = usize::MAX;
    InboundDownwardMessages::new(Vec::new()).into_abridged(&mut bytes)
  };
  // Full-only and mixed representations share each aggregate allowance.
  for count in [512, 513] {
    for mut bytes in [usize::MAX, 1] {
      let downward = InboundDownwardMessages::new(
        (0..count)
          .map(|sent_at| InboundDownwardMessage {
            sent_at,
            msg: vec![1],
          })
          .collect(),
      )
      .into_abridged(&mut bytes);
      check(
        InboundMessagesData::new(downward, empty_horizontal()),
        expected(count, 512),
      );
    }
  }
  for count in [131_072, 131_073] {
    for mut bytes in [usize::MAX, 1] {
      // The mixed arm repeats the same sender in full and hashed vectors: union size is one.
      let horizontal = InboundHrmpMessages::from_map(BTreeMap::from([(
        ParaId::from(1u32),
        vec![
          InboundHrmpMessage {
            sent_at: 1,
            data: vec![1]
          };
          count as usize
        ],
      )]))
      .into_abridged(&mut bytes);
      check(
        InboundMessagesData::new(empty_downward(), horizontal),
        expected(count, 131_072),
      );
    }
  }
  for count in [128, 129] {
    for mut bytes in [usize::MAX, 1] {
      let channels = (1..=count)
        .map(|sender| {
          (
            ParaId::from(sender),
            vec![InboundHrmpMessage {
              sent_at: sender,
              data: vec![1],
            }],
          )
        })
        .collect();
      let horizontal = InboundHrmpMessages::from_map(channels).into_abridged(&mut bytes);
      check(
        InboundMessagesData::new(empty_downward(), horizontal),
        expected(count, 128),
      );
    }
  }
}

#[test]
fn context_geometry_accepts_count_valid_full_hrmp_payload_above_constructor_byte_limit() {
  use cumulus_primitives_parachain_inherent::HashedMessage;
  use polkadot_sdk::cumulus_pallet_parachain_system::parachain_inherent::{
    InboundDownwardMessages, InboundHrmpMessages, InboundMessagesData,
  };

  let max_block = crate::configs::RuntimeBlockWeights::get().max_block;
  let constructor_limit = 2 * (max_block.proof_size() / 6) as usize;
  let mandatory_length = (*crate::configs::RuntimeBlockLength::get()
    .max
    .get(DispatchClass::Mandatory)) as usize;
  let message_size = 65_536usize;
  let message_count = constructor_limit / message_size + 1;
  assert!(u32::try_from(message_count).unwrap() <= MaxInboundHorizontalMessagesPerContext::get());
  assert!(MaxInboundHorizontalChannelsPerContext::get() >= 1);
  let sender = ParaId::from(1u32);
  let messages = (0..message_count)
    .map(|index| InboundHrmpMessage {
      sent_at: u32::try_from(index + 1).unwrap(),
      data: vec![0u8; message_size],
    })
    .collect::<Vec<_>>();
  let mut bytes = usize::MAX;
  let horizontal = InboundHrmpMessages::from_map(BTreeMap::from([(sender, messages.clone())]))
    .into_abridged(&mut bytes);
  let mut bytes = usize::MAX;
  let downward = InboundDownwardMessages::new(Vec::new()).into_abridged(&mut bytes);
  let inbound = InboundMessagesData::new(downward, horizontal);

  let (downward_full, downward_hashed) = inbound.downward_messages.messages();
  assert!(downward_full.is_empty());
  assert!(downward_hashed.is_empty());
  let (horizontal_full, horizontal_hashed) = inbound.horizontal_messages.messages();
  assert_eq!(horizontal_full.len(), message_count);
  assert!(horizontal_hashed.is_empty());
  assert_eq!(
    horizontal_full
      .iter()
      .map(|(sender, _)| *sender)
      .collect::<BTreeSet<_>>(),
    BTreeSet::from([sender])
  );
  assert!(
    horizontal_full
      .iter()
      .all(|(_, message)| message.data.len() == message_size)
  );

  let payload_bytes = horizontal_full
    .iter()
    .map(|(_, message)| message.data.len())
    .sum::<usize>();
  assert!(payload_bytes > constructor_limit);
  assert!(inbound.horizontal_messages.encode().len() > constructor_limit);
  assert!(inbound.encode().len() < mandatory_length);
  // Geometry-only admission: raw InboundMessagesData built with unlimited
  // bytes, no relay-proof fixture or channel MQC heads and no dispatch.
  assert_eq!(
    crate::apis::validate_inbound_messages_geometry(&inbound),
    Ok(())
  );

  // The same input through the real constructor split at the computed maximum
  // combined budget with empty DMP: the all-full view above is therefore not
  // constructor reachable.
  let mut budget = constructor_limit;
  let budgeted_downward = InboundDownwardMessages::new(Vec::new()).into_abridged(&mut budget);
  assert_eq!(budget, constructor_limit);
  let (budgeted_downward_full, budgeted_downward_hashed) = budgeted_downward.messages();
  assert!(budgeted_downward_full.is_empty());
  assert!(budgeted_downward_hashed.is_empty());
  let budgeted_horizontal =
    InboundHrmpMessages::from_map(BTreeMap::from([(sender, messages.clone())]))
      .into_abridged(&mut budget);
  let full_count = constructor_limit / message_size;
  let hashed_count = message_count - full_count;
  let remaining_bytes = constructor_limit - full_count * message_size;
  let (budgeted_full, budgeted_hashed) = budgeted_horizontal.messages();
  assert_eq!(hashed_count, 1);
  assert_eq!(budgeted_full.len(), full_count);
  assert_eq!(budgeted_hashed.len(), hashed_count);
  assert_eq!(budget, remaining_bytes);
  assert!(full_count < horizontal_full.len());
  for (index, (actual_sender, actual_message)) in budgeted_full.iter().enumerate() {
    assert_eq!(*actual_sender, sender);
    assert_eq!(actual_message.sent_at, u32::try_from(index + 1).unwrap());
    assert_eq!(actual_message.data, messages[index].data);
  }
  let expected_hashed = &messages[full_count];
  let (hashed_sender, hashed_message) = budgeted_hashed
    .first()
    .expect("constructor budget leaves the derived hashed suffix");
  assert_eq!(*hashed_sender, sender);
  assert_eq!(*hashed_message, HashedMessage::from(expected_hashed));
  let budgeted_inbound = InboundMessagesData::new(budgeted_downward, budgeted_horizontal);
  // Count validity survives hashing, but fixture channel reachability (relay
  // state proof and maximum-context-basic.scale channel MQC heads) remains a
  // separate, unexercised obligation.
  assert_eq!(
    crate::apis::validate_inbound_messages_geometry(&budgeted_inbound),
    Ok(())
  );
}

#[test]
fn context_provider_and_checker_agree_at_and_above_the_dmp_bound() {
  use cumulus_primitives_parachain_inherent::{
    INHERENT_IDENTIFIER, MessageQueueChain, ParachainInherentData,
  };
  use cumulus_test_relay_sproof_builder::RelayStateSproofBuilder;
  use polkadot_sdk::{
    cumulus_primitives_core::PersistedValidationData, sp_inherents::InherentData,
  };

  seeded_test_ext().execute_with(|| {
    for (count, expected) in [
      (512, Ok(())),
      (
        513,
        Err(pallet_deos_actors::BlockResourceError::ContextGeometryExceeded),
      ),
    ] {
      let downward_messages = (0..count)
        .map(|_| InboundDownwardMessage {
          sent_at: 1,
          msg: vec![1],
        })
        .collect::<Vec<_>>();
      let mut queue = MessageQueueChain::default();
      for message in &downward_messages {
        queue.extend_downward(message);
      }
      let mut proof_builder = RelayStateSproofBuilder::default();
      proof_builder.dmq_mqc_head = Some(queue.head());
      let (relay_parent_storage_root, relay_chain_state) =
        proof_builder.into_state_root_and_proof();
      let mut data = InherentData::new();
      data
        .put_data(
          INHERENT_IDENTIFIER,
          &ParachainInherentData {
            validation_data: PersistedValidationData {
              relay_parent_number: 1,
              relay_parent_storage_root,
              max_pov_size: crate::MAXIMUM_BLOCK_WEIGHT.proof_size() as u32,
              ..Default::default()
            },
            relay_chain_state,
            downward_messages,
            horizontal_messages: Default::default(),
            relay_parent_descendants: Default::default(),
            collator_peer_id: None,
          },
        )
        .expect("bounded relay-proof fixture encodes"); // deos-bypass: panic-owner — fixed 512/513-message fixtures and upstream proof builder own deterministic encoding.
      assert_eq!(
        crate::apis::validate_context_inherent_geometry(&data),
        expected
      );
    }
  });
}

#[test]
fn context_provider_and_checker_agree_at_and_above_the_hrmp_channel_bound() {
  use cumulus_primitives_parachain_inherent::{
    INHERENT_IDENTIFIER, MessageQueueChain, ParachainInherentData,
  };
  use cumulus_test_relay_sproof_builder::RelayStateSproofBuilder;
  use polkadot_sdk::{
    cumulus_primitives_core::PersistedValidationData, sp_inherents::InherentData,
  };

  seeded_test_ext().execute_with(|| {
    for (count, max_pov_size, expected) in [
      (128, crate::MAXIMUM_BLOCK_WEIGHT.proof_size() as u32, Ok(())),
      (
        129,
        crate::MAXIMUM_BLOCK_WEIGHT.proof_size() as u32,
        Err(pallet_deos_actors::BlockResourceError::ContextGeometryExceeded),
      ),
      (128, 1, Ok(())),
      (
        129,
        1,
        Err(pallet_deos_actors::BlockResourceError::ContextGeometryExceeded),
      ),
    ] {
      let mut horizontal_messages = BTreeMap::new();
      let mut proof_builder = RelayStateSproofBuilder::default();
      for raw_sender in 1..=count {
        let sender = ParaId::from(raw_sender);
        let message = InboundHrmpMessage {
          sent_at: 1,
          data: vec![1],
        };
        horizontal_messages.insert(sender, vec![message.clone()]);
        let channel = proof_builder.upsert_inbound_channel(sender);
        channel.max_message_size = 1024;
        channel.mqc_head = Some(MessageQueueChain::default().extend_hrmp(&message).head());
      }
      let (relay_parent_storage_root, relay_chain_state) =
        proof_builder.into_state_root_and_proof();
      let mut data = InherentData::new();
      data
        .put_data(
          INHERENT_IDENTIFIER,
          &ParachainInherentData {
            validation_data: PersistedValidationData {
              relay_parent_number: 1,
              relay_parent_storage_root,
              max_pov_size,
              ..Default::default()
            },
            relay_chain_state,
            downward_messages: Default::default(),
            horizontal_messages,
            relay_parent_descendants: Default::default(),
            collator_peer_id: None,
          },
        )
        .expect("bounded HRMP relay-proof fixture encodes"); // deos-bypass: panic-owner — fixed 128/129-channel fixtures and upstream proof builder own deterministic encoding.
      assert_eq!(
        crate::apis::validate_context_inherent_geometry(&data),
        expected
      );
    }
  });
}

#[cfg(feature = "runtime-benchmarks")]
#[test]
#[ignore = "expensive maximum-context production evidence"]
fn maximum_context_static_fixture_dispatches() {
  use codec::Encode;
  use cumulus_primitives_parachain_inherent::MessageQueueChain;
  use cumulus_test_relay_sproof_builder::RelayStateSproofBuilder;
  use polkadot_sdk::{
    cumulus_pallet_parachain_system::parachain_inherent::{
      BasicParachainInherentData, InboundDownwardMessages, InboundHrmpMessages, InboundMessagesData,
    },
    cumulus_primitives_core::{
      InboundDownwardMessage, InboundHrmpMessage, ParaId, PersistedValidationData,
      relay_chain::HeadData,
    },
    frame_system::pallet_prelude::HeaderFor,
    sp_runtime::traits::Header as HeaderT,
  };

  seeded_test_ext().execute_with(|| {
    let downward_messages = (0..MaxInboundDownwardMessagesPerContext::get())
      .map(|_| InboundDownwardMessage {
        sent_at: 1,
        msg: vec![0; 65_536],
      })
      .collect::<Vec<_>>();
    let mut downward_queue = MessageQueueChain::default();
    for message in &downward_messages {
      downward_queue.extend_downward(message);
    }
    let mut horizontal_messages = BTreeMap::new();
    let mut proof_builder = RelayStateSproofBuilder::default();
    proof_builder.para_id = crate::ParachainInfo::parachain_id();
    proof_builder.dmq_mqc_head = Some(downward_queue.head());
    proof_builder.included_para_head = HeadData(
      HeaderFor::<Runtime>::new(
        0,
        Default::default(),
        Default::default(),
        Default::default(),
        Default::default(),
      )
      .encode(),
    )
    .into();
    let channels = MaxInboundHorizontalChannelsPerContext::get();
    for message_index in 0..MaxInboundHorizontalMessagesPerContext::get() {
      let sender = ParaId::from(message_index % channels + 1);
      let message = InboundHrmpMessage {
        sent_at: 1,
        data: vec![0],
      };
      horizontal_messages
        .entry(sender)
        .or_insert_with(Vec::new)
        .push(message.clone());
      let channel = proof_builder.upsert_inbound_channel(sender);
      channel.max_message_size = 65_536;
      let mut queue = MessageQueueChain::new(channel.mqc_head.unwrap_or_default());
      queue.extend_hrmp(&message);
      channel.mqc_head = Some(queue.head());
    }
    let (relay_parent_storage_root, relay_chain_state) = proof_builder.into_state_root_and_proof();
    let basic = BasicParachainInherentData {
      validation_data: PersistedValidationData {
        relay_parent_number: 1,
        relay_parent_storage_root,
        max_pov_size: 12,
        ..Default::default()
      },
      relay_chain_state,
      relay_parent_descendants: Vec::new(),
      collator_peer_id: None,
    };
    let collection_size_limit = (crate::configs::RuntimeBlockWeights::get()
      .max_block
      .proof_size()
      / 6) as usize;
    let mut size_limit = collection_size_limit;
    let downward = InboundDownwardMessages::new(downward_messages).into_abridged(&mut size_limit);
    size_limit = size_limit.saturating_add(collection_size_limit);
    let horizontal =
      InboundHrmpMessages::from_map(horizontal_messages).into_abridged(&mut size_limit);
    let inbound = InboundMessagesData::new(downward, horizontal);
    let expected_processed = inbound.downward_messages.messages().0.len() as u32;
    assert_ok!(crate::ParachainSystem::set_validation_data(
      polkadot_sdk::frame_system::RawOrigin::None.into(),
      basic.clone(),
      inbound,
    ));
    assert_eq!(
      polkadot_sdk::cumulus_pallet_parachain_system::ProcessedDownwardMessages::<Runtime>::get(),
      expected_processed
    );
  });
}

#[test]
fn context_geometry_failure_is_fatal_and_has_one_owned_identifier() {
  let result = crate::apis::context_geometry_fatal_result();
  assert!(!result.ok());
  assert!(result.fatal_error());
  assert!(matches!(
    result.get_error::<()>(&crate::apis::CONTEXT_GEOMETRY_INHERENT_IDENTIFIER),
    Ok(Some(()))
  ));
  assert_eq!(result.into_errors().count(), 1);
}

#[test]
fn declared_context_geometry_covers_dmp_and_bounded_hrmp_dimensions() {
  let limits = ContextMessageLimits::new(
    MaxInboundDownwardMessagesPerContext::get(),
    MaxInboundHorizontalMessagesPerContext::get(),
    MaxInboundHorizontalChannelsPerContext::get(),
  );
  assert_eq!(MaxInboundDownwardMessagesPerContext::get(), 512);
  assert_eq!(MaxInboundHorizontalChannelsPerContext::get(), 128);
  assert_eq!(MaxInboundHorizontalMessagesPerContext::get(), 131_072);
  assert_eq!(
    limits.validate(ContextMessageGeometry::new(256, 256, 65_536, 65_536, 128)),
    Ok(())
  );
}

#[test]
fn configured_dmp_compatibility_reserve_equals_the_measured_owner() {
  let reserve = ReservedDmpWeight::get();
  assert_eq!(MaxInboundDownwardMessagesPerContext::get(), 512);
  let declared_maximum = <polkadot_sdk::cumulus_pallet_parachain_system::weights::SubstrateWeight<Runtime> as polkadot_sdk::cumulus_pallet_parachain_system::WeightInfo>::enqueue_inbound_downward_messages(512);
  assert_eq!(DmpFixedWeight::get(), declared_maximum);
  assert_eq!(reserve, declared_maximum);
}

#[test]
fn fresh_genesis_has_no_active_xcm_lazy_migration() {
  seeded_test_ext().execute_with(|| {
    let key =
      polkadot_sdk::frame_support::storage::storage_prefix(b"PolkadotXcm", b"CurrentMigration");
    assert!(polkadot_sdk::sp_io::storage::get(&key).is_none());
  });
}

#[test]
fn configured_inbound_owners_require_complete_fixed_classification() {
  assert_eq!(
    XcmMigrationMaximumWeight::get(),
    crate::configs::RuntimeBlockWeights::get().max_block / 10
  );
  assert_eq!(
    <Runtime as polkadot_sdk::pallet_xcm::Config>::VERSION_DISCOVERY_QUEUE_SIZE,
    100
  );
  let downward = ReservedDmpWeight::get();
  let horizontal = ReservedXcmpWeight::get();
  assert_eq!(downward, DmpFixedWeight::get());
  assert_eq!(
    horizontal,
    MaximumContextMeasuredWeight::get().saturating_sub(DmpFixedWeight::get())
  );
  assert_eq!(
    XcmpRegisteredFixedWeight::get(),
    horizontal.saturating_add(
      <Runtime as polkadot_sdk::frame_system::Config>::DbWeight::get().reads_writes(2, 3)
    )
  );

  let block_weights = crate::configs::RuntimeBlockWeights::get();
  let mandatory_base = block_weights.get(DispatchClass::Mandatory).base_extrinsic;
  let three_mandatory_inherent_bases = mandatory_base
    .checked_add(&mandatory_base)
    .and_then(|weight| weight.checked_add(&mandatory_base))
    .expect("three Mandatory inherent bases must fit"); // deos-bypass: panic-owner — RuntimeBlockWeights construction and the three fixed inherents prove bounded addition.
  let frame_base = block_weights
    .base_block
    .checked_add(&three_mandatory_inherent_bases)
    .expect("configured FRAME base weights must fit"); // deos-bypass: panic-owner — RuntimeBlockWeights construction proves bounded addition.
  let timestamp = <polkadot_sdk::pallet_timestamp::weights::SubstrateWeight<Runtime> as polkadot_sdk::pallet_timestamp::WeightInfo>::set()
    .saturating_add(
      <polkadot_sdk::pallet_timestamp::weights::SubstrateWeight<Runtime> as polkadot_sdk::pallet_timestamp::WeightInfo>::on_finalize(),
    );
  let components = [
    ("FRAME-base-and-three-inherents", frame_base),
    ("timestamp", timestamp),
    ("DMP", downward),
    (
      "XCMP-context-residual-and-bookkeeping",
      XcmpRegisteredFixedWeight::get(),
    ),
    ("message-queue-service", MessageQueueServiceWeight::get()),
    ("XCMP-idle", XcmpQueue::on_idle_weight()),
    ("governance", GovernanceFixedWeight::get()),
    ("session-rotation", SessionRotationFixedWeight::get()),
    ("authorship", AuthorshipFixedWeight::get()),
    ("aura", AuraFixedWeight::get()),
    ("aura-ext", AuraExtFixedWeight::get()),
    (
      "XCM-version-discovery",
      XcmVersionDiscoveryFixedWeight::get(),
    ),
  ];
  let classified_candidate = components
    .iter()
    .try_fold(Weight::zero(), |sum, (_, weight)| sum.checked_add(weight));
  assert!(classified_candidate.is_some());
  let classified_candidate = classified_candidate.unwrap_or(Weight::MAX);
  assert_eq!(FixedBlockWeight::get(), classified_candidate);
  assert_eq!(
    FixedBlockWeightComponentsValue::get().total(),
    Ok(classified_candidate)
  );
  assert_eq!(
    BlockResourceBudgetValue::get().fixed_envelope(),
    classified_candidate
  );
  assert!(
    classified_candidate.all_lte(crate::MAXIMUM_BLOCK_WEIGHT),
    "classified fixed owners must fit before validation loops and remaining hooks are added"
  );
  assert!(
    horizontal.all_lte(classified_candidate),
    "known fixed owners cannot reduce the XCMP envelope"
  );
  let registered_context_owner = downward.saturating_add(XcmpRegisteredFixedWeight::get());
  assert!(
    MaximumContextMeasuredWeight::get().all_lte(registered_context_owner),
    "registered DMP/XCMP owners must dominate complete measured context execution without additive double accounting"
  );
  let unclassified_headroom = crate::MAXIMUM_BLOCK_WEIGHT.checked_sub(&classified_candidate);
  assert!(unclassified_headroom.is_some());
  let unclassified_headroom = unclassified_headroom.unwrap_or(Weight::zero());
  assert!(unclassified_headroom.ref_time() > 0);
  assert!(unclassified_headroom.proof_size() > 0);
  let pair = |w: Weight| [w.ref_time(), w.proof_size()];
  let limits = BlockResourceBudgetValue::get().limits();
  assert_eq!(block_weights.max_block, crate::MAXIMUM_BLOCK_WEIGHT);
  println!(
    "ACTOR_FIXED_BUDGET_OWNERS_V1 {}",
    serde_json::json!({
      "globalMaximum": pair(crate::MAXIMUM_BLOCK_WEIGHT),
      "frameMaximum": pair(block_weights.max_block),
      "contextCollectionCap": block_weights.max_block.proof_size() / 6,
      "inactiveMigrationCap": pair(XcmMigrationMaximumWeight::get()),
      "fixedEnvelope": pair(classified_candidate),
      "schedulable": pair(unclassified_headroom),
      "actorControl": pair(limits.actor_control()),
      "sharedEconomic": pair(limits.shared_economic()),
      "components": components.iter().map(|(owner, weight)| serde_json::json!({"owner": owner, "weight": pair(*weight)})).collect::<Vec<_>>(),
      "scope": "configured reservation composition, not observed block work or measured proof",
    })
  );
}

#[test]
fn configured_frame_budget_and_zero_operational_reserve_have_explicit_boundaries() {
  use polkadot_sdk::frame_support::dispatch::DispatchInfo;
  use polkadot_sdk::frame_system::CheckWeight;
  use polkadot_sdk::sp_runtime::transaction_validity::InvalidTransaction;

  let maximum = crate::MAXIMUM_BLOCK_WEIGHT;
  let nominal_idle = crate::MIN_ON_IDLE_RESERVE_RATIO * maximum;
  let frame = crate::configs::RuntimeBlockWeights::get();
  assert_eq!(maximum, Weight::from_parts(2_000_000_000_000, 10_485_760));
  assert_eq!(frame.max_block, maximum);
  assert_eq!(BlockResourceBudgetValue::get().maximum_block(), maximum);
  assert_eq!(nominal_idle, maximum / 2);
  assert_eq!(
    frame.max_block.saturating_sub(frame.max_block),
    Weight::zero()
  );
  assert!(FixedBlockWeight::get().all_lte(frame.max_block));
  assert_eq!(
    MessageQueueServiceWeight::get(),
    Weight::from_parts(350_000_000_000, 875_000),
    "aligning FRAME must not multiply the existing MQ service reservation"
  );

  for class in [DispatchClass::Normal, DispatchClass::Operational] {
    assert_eq!(frame.get(class).max_total, Some(maximum));
    assert_eq!(frame.get(class).reserved, Some(Weight::zero()));
  }
  assert_eq!(frame.get(DispatchClass::Mandatory).reserved, None);
  // Synthetic boundary ledgers: SDK admission evidence, not reachable full-runtime workloads.
  seeded_test_ext().execute_with(|| {
    for consumed in [
      Weight::zero(),
      Weight::from_parts(frame.max_block.ref_time(), 0),
      Weight::from_parts(0, frame.max_block.proof_size()),
      frame.max_block,
    ] {
      let ledger = polkadot_sdk::frame_system::ConsumedWeight::new(|class| {
        if class == DispatchClass::Mandatory {
          consumed
        } else {
          Weight::zero()
        }
      });
      for class in [
        DispatchClass::Normal,
        DispatchClass::Operational,
        DispatchClass::Mandatory,
      ] {
        polkadot_sdk::frame_system::BlockWeight::<Runtime>::put(ledger.clone());
        let info = DispatchInfo {
          call_weight: Weight::from_parts(1, 1),
          class,
          ..Default::default()
        };
        let (_, next_len) = CheckWeight::<Runtime>::do_validate(&info, 0)
          .expect("the individual call fits its class limit");
        if consumed != Weight::zero() && class != DispatchClass::Mandatory {
          assert_noop!(
            CheckWeight::<Runtime>::do_prepare(&info, 0, next_len),
            InvalidTransaction::ExhaustsResources
          );
        } else {
          assert_ok!(CheckWeight::<Runtime>::do_prepare(&info, 0, next_len));
          let admitted = System::block_weight().total();
          if consumed == Weight::zero() {
            assert!(admitted.all_lte(frame.max_block));
          } else {
            assert!(admitted.any_gt(frame.max_block));
          }
        }
      }
    }
  });
  println!(
    "global={maximum:?} frame={:?} fixed={:?} nominal_idle={nominal_idle:?}; FRAME-saturated idle remainder=0; Normal/Operational reserve=0 reject RefTime or ProofSize overrun; Mandatory remains special",
    frame.max_block,
    FixedBlockWeight::get(),
  );
}

#[test]
fn configured_on_idle_reserve_admits_every_genesis_actor_with_pure_cleanup() {
  seeded_test_ext().execute_with(|| {
    let reserve = <<Runtime as pallet_deos_actors::Config>::ActorOnIdleReserve as Get<Weight>>::get();
    assert_eq!(
      reserve,
      crate::MIN_ON_IDLE_RESERVE_RATIO * crate::MAXIMUM_BLOCK_WEIGHT
    );
    let mut actor_count = 0u32;
    let mut max_ref_time = (0u64, 0u64);
    let mut max_proof_size = (0u64, 0u64);
    for (actor_id, state) in pallet_deos_actors::ActorSemanticStates::<Runtime>::iter() {
      let pallet_deos_actors::ActorSemanticState::Active(_) = state else {
        continue;
      };
      let instance = Actors::active_actor_state(actor_id).expect("canonical active actor exists");
      let required = Actors::contract_steps_admission_weight_upper(
        instance.identity.actor_class.actor_type(),
        &instance.contract.steps,
      );
      assert!(
        required.all_lte(reserve),
        "actor_id={actor_id}, required={required:?}, reserve={reserve:?}",
      );
      if required.ref_time() > max_ref_time.1 {
        max_ref_time = (actor_id, required.ref_time());
      }
      if required.proof_size() > max_proof_size.1 {
        max_proof_size = (actor_id, required.proof_size());
      }
      actor_count = actor_count.saturating_add(1);
    }
    assert!(
      actor_count > 0,
      "reference genesis must contain System Actors"
    );
    println!(
      "Actors admission: actors={actor_count}, reserve={reserve:?}, max_ref_time={max_ref_time:?}, max_proof_size={max_proof_size:?}"
    );
  });
}

#[test]
fn configured_on_idle_reserve_admits_one_scheduler_actor_probe() {
  let required = Actors::scheduler_admission_overhead();
  let reserve = crate::MIN_ON_IDLE_RESERVE_RATIO * crate::MAXIMUM_BLOCK_WEIGHT;
  assert!(
    required.all_lte(reserve),
    "required={required:?}, reserve={reserve:?}"
  );
}

#[test]
fn mandatory_base_progress_prevents_false_idle_starvation() {
  seeded_test_ext().execute_with(|| {
    let threshold =
      <<Runtime as pallet_deos_actors::Config>::MaxIdleStarvationBlocks as Get<u32>>::get();
    System::set_block_number(1);
    let actor_id = create_system(
      ALICE,
      manual_schedule(),
      None,
      transfer_contract_steps(BOB, AssetKind::Native, 10),
    );
    fund_native(actor_id, 1_000_000_000_000);
    assert_ok!(Actors::manual_trigger(
      RuntimeOrigin::signed(ALICE),
      actor_id
    ));
    run_idle(starvation_blocked_budget(actor_id));
    assert!(!IdleStarvationState::<Runtime>::exists());
    for block in 2..=(threshold + 2) {
      System::set_block_number(block);
      run_idle(starvation_blocked_budget(actor_id));
    }
    let detections = System::events()
      .into_iter()
      .filter_map(|record| match record.event {
        RuntimeEvent::Actors(Event::IdleStarvationDetected { consecutive_blocks }) => {
          Some(consecutive_blocks)
        }
        _ => None,
      })
      .collect::<std::vec::Vec<_>>();
    assert!(detections.is_empty());
    assert!(!IdleStarvationState::<Runtime>::exists());
  });
}

#[test]
fn starvation_requires_live_fifo_work() {
  seeded_test_ext().execute_with(|| {
    let threshold =
      <<Runtime as pallet_deos_actors::Config>::MaxIdleStarvationBlocks as Get<u32>>::get();
    assert!(!IdleStarvationState::<Runtime>::exists());
    // An empty queue with an exhausted budget must never starve: no live FIFO work exists.
    for block in 1..=(threshold + 2) {
      System::set_block_number(block);
      run_idle(starvation_observation_weight());
    }
    assert!(!IdleStarvationState::<Runtime>::exists());
  });
}

#[test]
fn starvation_recovery_is_observable_and_healthy_idle_stays_sparse() {
  seeded_test_ext().execute_with(|| {
    let threshold =
      <<Runtime as pallet_deos_actors::Config>::MaxIdleStarvationBlocks as Get<u32>>::get();
    assert!(!IdleStarvationState::<Runtime>::exists());
    System::set_block_number(1);
    run_idle(Weight::MAX);
    assert!(!IdleStarvationState::<Runtime>::exists());
    let actor_id = create_system(
      ALICE,
      manual_schedule(),
      None,
      transfer_contract_steps(BOB, AssetKind::Native, 10),
    );
    fund_native(actor_id, 1_000_000_000_000);
    assert_ok!(Actors::manual_trigger(
      RuntimeOrigin::signed(ALICE),
      actor_id
    ));
    for block in 2..=(threshold + 1) {
      System::set_block_number(block);
      run_idle(starvation_blocked_budget(actor_id));
    }
    assert!(!IdleStarvationState::<Runtime>::exists());
    System::set_block_number(threshold.saturating_add(2));
    run_idle(Weight::MAX);
    assert!(!IdleStarvationState::<Runtime>::exists());
    assert!(!has_actor_event(|event| matches!(
      event,
      Event::IdleStarvationRecovered { .. }
    )));
    let recovery_count = System::events()
      .into_iter()
      .filter(|record| {
        matches!(
          record.event,
          RuntimeEvent::Actors(Event::IdleStarvationRecovered { .. })
        )
      })
      .count();
    System::set_block_number(threshold.saturating_add(3));
    run_idle(Weight::MAX);
    assert!(!IdleStarvationState::<Runtime>::exists());
    assert_eq!(
      System::events()
        .into_iter()
        .filter(|record| matches!(
          record.event,
          RuntimeEvent::Actors(Event::IdleStarvationRecovered { .. })
        ))
        .count(),
      recovery_count
    );
  });
}

// --- Actors Platform: Owner Slots ---

#[test]
fn system_actor_count_is_not_limited_by_owner_slots() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let attempts =
      <<Runtime as pallet_deos_actors::Config>::MaxOwnerSlots as Get<u8>>::get() as u64 + 2;
    let mut sovereign_accounts: Vec<crate::AccountId> = Vec::new();
    for _ in 0..attempts {
      let actor_id = create_system(
        ALICE,
        manual_schedule(),
        None,
        transfer_contract_steps(BOB, AssetKind::Native, 1),
      );
      let inst = Actors::active_actor_state(actor_id).expect("Actors exists");
      assert_eq!(
        inst.identity.actor_class,
        pallet_deos_actors::ActorClass::System {
          sovereign_id: actor_id,
        }
      );
      sovereign_accounts.push(inst.identity.sovereign_account);
    }
    assert_eq!(Actors::owner_slot_bitmap(ALICE), [0; 32]);
    for i in 0..sovereign_accounts.len() {
      for j in i + 1..sovereign_accounts.len() {
        assert_ne!(sovereign_accounts[i], sovereign_accounts[j]);
      }
    }
  });
}

#[test]
fn governance_can_update_active_actor_limit() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let max_limit = <Runtime as pallet_deos_actors::Config>::MaxActiveActors::get();
    assert_ok!(Actors::set_active_actor_limit(
      RuntimeOrigin::root(),
      max_limit - 1,
    ));
    assert_eq!(
      pallet_deos_actors::ActiveActorLimit::<Runtime>::get(),
      max_limit - 1
    );
    let actor_id = create_system(
      ALICE,
      manual_schedule(),
      None,
      transfer_contract_steps(BOB, AssetKind::Native, 1),
    );
    assert!(Actors::active_actor_state(actor_id).is_some());
    assert_noop!(
      Actors::set_active_actor_limit(RuntimeOrigin::root(), 0),
      pallet_deos_actors::Error::<Runtime>::ActiveActorLimitTooLow
    );
    assert_noop!(
      Actors::set_active_actor_limit(RuntimeOrigin::root(), u32::MAX),
      pallet_deos_actors::Error::<Runtime>::ActiveActorLimitTooHigh
    );
  });
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn owner_slot_reuses_freed_slot_after_close() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let id0 = create_user(
      ALICE,
      manual_schedule(),
      None,
      transfer_contract_steps(BOB, AssetKind::Native, 1),
    );
    let id1 = create_user(
      ALICE,
      manual_schedule(),
      None,
      transfer_contract_steps(BOB, AssetKind::Native, 1),
    );
    let slot0 = Actors::active_actor_state(id0)
      .expect("id0 exists")
      .identity
      .actor_class
      .owner_slot()
      .expect("User actor has an owner slot");
    let slot1 = Actors::active_actor_state(id1)
      .expect("id1 exists")
      .identity
      .actor_class
      .owner_slot()
      .expect("User actor has an owner slot");
    assert_eq!(slot0, 0);
    assert_eq!(slot1, 1);
    assert_ok!(Actors::close_actor(RuntimeOrigin::signed(ALICE), id0));
    let id2 = create_user(
      ALICE,
      manual_schedule(),
      None,
      transfer_contract_steps(BOB, AssetKind::Native, 1),
    );
    let slot2 = Actors::active_actor_state(id2)
      .expect("id2 exists")
      .identity
      .actor_class
      .owner_slot()
      .expect("User actor has an owner slot");
    assert_eq!(slot2, slot0);
  });
}

// --- User DCA Lifecycle ---

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn user_dca_e2e_lifecycle_with_explicit_close() {
  seeded_test_ext().execute_with(|| {
    assert_ok!(super::common::setup_deos_router_infrastructure());
    let create_fee = <Runtime as pallet_deos_actors::Config>::ActorCreationFee::get();
    let initial_alice_balance = Balances::free_balance(&ALICE);
    let schedule = Schedule {
      trigger: Trigger::cadenced(5),
      cooldown_blocks: 0,
    };
    let foreign = AssetKind::Local(ASSET_A);
    let swap_amount = primitives::ecosystem::params::PRECISION;
    let steps = BoundedVec::try_from(vec![StepOf::<Runtime> {
      precondition: None,
      task: Task::SwapIn {
        asset_in: AssetKind::Native,
        asset_out: foreign,
        amount_in: AmountResolution::Fixed(swap_amount),
        slippage_tolerance: Perbill::from_percent(5),
      },
      on_error: StepErrorPolicy::AbortCycle,
    }])
    .unwrap();
    let id = create_user(ALICE, schedule, None, steps.clone());
    assert!(has_actor_event(
      |e| matches!(e, Event::ActorCreated { actor_id, .. } if *actor_id == id)
    ));
    assert_eq!(
      Balances::free_balance(&ALICE),
      initial_alice_balance - create_fee - actor_state_hold_total(id)
    );
    let sov = Actors::sovereign_account_id(&ALICE, 0);
    let min_user_balance = <Runtime as pallet_deos_actors::Config>::MinUserBalance::get();
    let inst = Actors::active_actor_state(id).unwrap();
    let per_cycle_fee = Actors::attempt_fee_envelope(
      inst.identity.actor_class.actor_type(),
      &inst.contract.steps,
      0,
    )
    .expect("admitted plan has a checked fee envelope")
    .total;
    let native_funding = min_user_balance + (per_cycle_fee + swap_amount) * 3;
    let _ = <Balances as Currency<crate::AccountId>>::transfer(
      &ALICE,
      &sov,
      native_funding,
      polkadot_sdk::frame_support::traits::ExistenceRequirement::KeepAlive,
    );
    let mut max_nonce = 0;
    for block in 2..=20 {
      System::set_block_number(block);
      Actors::on_initialize(block);
      run_idle(Weight::MAX);
      for event in System::events() {
        if let RuntimeEvent::Actors(Event::CycleSummary {
          actor_id: ev_id,
          cycle_nonce,
          ..
        }) = event.event
          && ev_id == id
          && cycle_nonce > max_nonce
        {
          max_nonce = cycle_nonce;
        }
      }
      System::reset_events();
    }
    assert!(max_nonce >= 2, "Should have executed at least 2 cycles");
    assert_ok!(Actors::close_actor(RuntimeOrigin::signed(ALICE), id));
    assert!(Actors::active_actor_state(id).is_none());
    let id_new = create_user(
      ALICE,
      manual_schedule(),
      None,
      transfer_contract_steps(BOB, AssetKind::Native, 1),
    );
    let slot_new = Actors::active_actor_state(id_new)
      .expect("id_new exists")
      .identity
      .actor_class
      .owner_slot()
      .expect("User actor has an owner slot");
    assert_eq!(slot_new, 0);
  });
}

// --- Circular Transfer Chain Stress Tests ---

/// Creates `n` System Actors with explicit StopCycle contracts for scheduler stress testing.
fn inert_timer_contract() -> Option<pallet_deos_actors::ActorContractOf<Runtime>> {
  system_active_contract(
    Schedule {
      trigger: Trigger::cadenced(1),
      cooldown_blocks: 0,
    },
    None,
    alloc::vec![pallet_deos_actors::Step {
      precondition: None,
      task: inert_task(),
      on_error: StepErrorPolicy::AbortCycle,
    }]
    .try_into()
    .expect("fits"),
  )
}

fn inert_manual_window_contract(
  start: u32,
  end: u32,
) -> Option<pallet_deos_actors::ActorContractOf<Runtime>> {
  system_active_contract(
    manual_schedule(),
    Some(ScheduleWindow { start, end }),
    alloc::vec![pallet_deos_actors::Step {
      precondition: None,
      task: inert_task(),
      on_error: StepErrorPolicy::AbortCycle,
    }]
    .try_into()
    .expect("fits"),
  )
}

fn setup_inert_actors(n: u64, initial_balance: u128) -> alloc::vec::Vec<u64> {
  setup_inert_actors_with_id_stride(n, initial_balance, 1)
}

fn setup_inert_actors_with_id_stride(n: u64, initial_balance: u128, stride: u64) -> Vec<u64> {
  assert!(stride > 0);
  let mut actor_ids: alloc::vec::Vec<u64> = alloc::vec::Vec::new();
  for _ in 0..n {
    let actor_id = crate::Actors::next_actor_id();
    actor_ids.push(actor_id);
    assert_ok!(Actors::create_system_actor(
      RuntimeOrigin::root(),
      ALICE,
      Mutability::Mutable,
      inert_timer_contract(),
    ));
    let sov = Actors::sovereign_account_id_system(actor_id);
    let _ = <Balances as Currency<crate::AccountId>>::deposit_creating(&sov, initial_balance);
    if stride > 1 {
      // Synthetic ID gaps are fixture input, not public allocator history.
      pallet_deos_actors::NextActorId::<Runtime>::put(actor_id.checked_add(stride).unwrap());
    }
  }
  actor_ids
}

#[cfg(feature = "benchmark-authority-scaffolding")]
fn setup_mixed_inert_actors(n: u64, initial_balance: u128) -> alloc::vec::Vec<u64> {
  let mut actor_ids = alloc::vec::Vec::new();
  let inert_plan: RuntimeContractSteps = alloc::vec![pallet_deos_actors::Step {
    precondition: None,
    task: inert_task(),
    on_error: StepErrorPolicy::AbortCycle,
  }]
  .try_into()
  .expect("fits");
  for index in 0..n {
    let actor_id = crate::Actors::next_actor_id();
    if index % 2 == 0 {
      assert_ok!(Actors::create_system_actor(
        RuntimeOrigin::root(),
        ALICE,
        Mutability::Mutable,
        inert_timer_contract(),
      ));
    } else {
      let mut owner_bytes = [0u8; 32];
      owner_bytes[..8].copy_from_slice(&index.to_le_bytes());
      owner_bytes[31] = 0xA7;
      let owner = crate::AccountId::from(owner_bytes);
      let _ = <Balances as Currency<crate::AccountId>>::deposit_creating(&owner, initial_balance);
      prefund_active_user_creation(&owner, &inert_plan);
      assert_ok!(Actors::create_user_actor(
        RuntimeOrigin::signed(owner),
        Mutability::Mutable,
        inert_timer_contract(),
      ));
    }
    age_fixture_control_clock(actor_id);
    let sovereign = Actors::active_actor_state(actor_id)
      .expect("mixed stress actor exists")
      .identity
      .sovereign_account;
    let _ = <Balances as Currency<crate::AccountId>>::deposit_creating(&sovereign, initial_balance);
    actor_ids.push(actor_id);
  }
  actor_ids
}

fn setup_inert_actors_sparse(n: u64, initial_balance: u128, stride: u64) -> alloc::vec::Vec<u64> {
  let mut actor_ids: alloc::vec::Vec<u64> = alloc::vec::Vec::new();
  let effective_stride = stride.max(2);
  for _ in 0..n {
    let actor_id = crate::Actors::next_actor_id();
    actor_ids.push(actor_id);
    assert_ok!(Actors::create_system_actor(
      RuntimeOrigin::root(),
      ALICE,
      Mutability::Mutable,
      inert_timer_contract(),
    ));
    age_fixture_control_clock(actor_id);
    let sov = Actors::sovereign_account_id_system(actor_id);
    let _ = <Balances as Currency<crate::AccountId>>::deposit_creating(&sov, initial_balance);
    let bumped_next = actor_id.saturating_add(effective_stride);
    pallet_deos_actors::NextActorId::<Runtime>::put(bumped_next);
  }
  actor_ids
}

/// Helper: creates `n` System Actors in a circular transfer chain.
/// Returns (actor_ids, sovereign_accounts).
fn setup_circular_chain(
  n: u64,
  initial_balance: u128,
) -> (alloc::vec::Vec<u64>, alloc::vec::Vec<crate::AccountId>) {
  let transfer_pct = Perbill::from_percent(1);
  let mut actor_ids: alloc::vec::Vec<u64> = alloc::vec::Vec::new();
  let mut sovereign_accounts = alloc::vec::Vec::new();
  for _ in 0..n {
    let actor_id = crate::Actors::next_actor_id();
    actor_ids.push(actor_id);
    assert_ok!(Actors::create_system_actor(
      RuntimeOrigin::root(),
      ALICE,
      Mutability::Mutable,
      inert_timer_contract(),
    ));
    age_fixture_control_clock(actor_id);
    let sov = Actors::sovereign_account_id_system(actor_id);
    let _ = <Balances as Currency<crate::AccountId>>::deposit_creating(&sov, initial_balance);
    sovereign_accounts.push(sov);
  }
  for i in 0..n {
    let next_sov = sovereign_accounts[((i + 1) % n) as usize].clone();
    let steps: ContractSteps<Runtime> = alloc::vec![pallet_deos_actors::Step {
      precondition: all_preconditions(alloc::vec![pallet_deos_actors::Predicate::BalanceAbove {
        asset: primitives::AssetKind::Native,
        threshold: crate::EXISTENTIAL_DEPOSIT,
      },]),
      task: Task::Transfer {
        to: next_sov,
        asset: primitives::AssetKind::Native,
        amount: AmountResolution::Percent(transfer_pct),
      },
      on_error: StepErrorPolicy::AbortCycle,
    }]
    .try_into()
    .expect("fits");
    assert_ok!(update_actor_contract_partial!(
      RuntimeOrigin::root(),
      actor_ids[i as usize],
      (steps, None,)
    ));
  }
  (actor_ids, sovereign_accounts)
}

/// Per-block diagnostic counters collected during stress run.
struct StressDiagnostics {
  actor_cycle_counts: alloc::collections::BTreeMap<u64, u32>,
  total_failed_steps: u32,
  min_per_block: u32,
  max_per_block: u32,
}

struct SchedulerPressureDiagnostics {
  max_service_members: u32,
  max_deadline_members: u32,
  max_deadline_buckets: u32,
}

/// Runs `num_blocks` blocks with on_initialize + on_idle, collecting per-block diagnostics.
fn run_blocks_with_diagnostics(
  actor_ids: &[u64],
  num_blocks: u32,
  weight: Weight,
) -> StressDiagnostics {
  let (diag, _) = run_blocks_with_scheduler_diagnostics(actor_ids, num_blocks, weight);
  diag
}

fn run_blocks_with_scheduler_diagnostics(
  actor_ids: &[u64],
  num_blocks: u32,
  weight: Weight,
) -> (StressDiagnostics, SchedulerPressureDiagnostics) {
  observe_scheduler_blocks(actor_ids, num_blocks, weight, |_| {})
}

fn observe_scheduler_blocks(
  actor_ids: &[u64],
  num_blocks: u32,
  weight: Weight,
  mut observe: impl FnMut(u32),
) -> (StressDiagnostics, SchedulerPressureDiagnostics) {
  let mut diag = StressDiagnostics {
    actor_cycle_counts: actor_ids.iter().map(|&id| (id, 0u32)).collect(),
    total_failed_steps: 0,
    min_per_block: u32::MAX,
    max_per_block: 0,
  };
  let mut pressure = SchedulerPressureDiagnostics {
    max_service_members: 0,
    max_deadline_members: 0,
    max_deadline_buckets: 0,
  };
  for block in 2..=(num_blocks + 1) {
    System::set_block_number(block);
    System::reset_events();
    Actors::on_initialize(block);
    run_current_idle(weight);
    Actors::on_finalize(block);
    assert_eq!(
      System::block_number(),
      block,
      "one diagnostic row is one block"
    );
    let mut block_executions = 0u32;
    for evt in System::events() {
      match &evt.event {
        RuntimeEvent::Actors(Event::CycleSummary {
          actor_id, outcomes, ..
        }) => {
          if let Some(count) = diag.actor_cycle_counts.get_mut(actor_id) {
            *count += 1;
          }
          block_executions += 1;
          diag.total_failed_steps += outcomes.failed_steps;
        }
        _ => {}
      }
    }
    let mut deadline_members = 0u32;
    let mut deadline_buckets = 0u32;
    // Count primary and Trigger members under both clocks, including future deadlines;
    // these post-idle snapshots are neither distinct Actors nor a due-work backlog.
    for header in pallet_deos_actors::DeadlineHeaders::<Runtime>::iter_values() {
      deadline_members = deadline_members.saturating_add(header.count);
      deadline_buckets = deadline_buckets.saturating_add(1);
    }
    pressure.max_service_members = pressure
      .max_service_members
      .max(Actors::service_header().count);
    pressure.max_deadline_members = pressure.max_deadline_members.max(deadline_members);
    pressure.max_deadline_buckets = pressure.max_deadline_buckets.max(deadline_buckets);
    if block > 2 {
      diag.min_per_block = diag.min_per_block.min(block_executions);
    }
    diag.max_per_block = diag.max_per_block.max(block_executions);
    observe(block);
  }
  (diag, pressure)
}

/// Asserts stability invariants that apply regardless of capacity scenario.
fn assert_core_stability(actor_ids: &[u64], diag: &StressDiagnostics) {
  assert_eq!(
    diag.total_failed_steps, 0,
    "All transfer steps must succeed (got {} failures)",
    diag.total_failed_steps,
  );
  for &id in actor_ids {
    let inst = Actors::active_actor_state(id).expect("actor must still exist");
    assert_eq!(
      inst.hot.unsuccessful_attempt_streak, 0,
      "Actor {} has unsuccessful-attempt streak {}",
      id, inst.hot.unsuccessful_attempt_streak,
    );
  }
}

/// Under-capacity: 45 chain actors plus active genesis work remain inside the
/// configurable execution ceiling and receive recurring service through the measured reserve.
/// Dormant genesis identities, including sealed immutable Anchors, never compete for scheduler capacity.
///
/// Asserts exact balance conservation, complete traversal, bounded fairness,
/// zero failures, and zero unsuccessful-attempt streak.
#[test]
fn circular_chain_under_capacity_preserves_progress_and_fairness() {
  use super::common::new_test_ext;
  new_test_ext().execute_with(|| {
    System::set_block_number(1);
    let chain_len = 45u64;
    let num_blocks = 50u32;
    let initial_balance: u128 = 1_000_000 * crate::EXISTENTIAL_DEPOSIT;
    let (actor_ids, sovereign_accounts) = setup_circular_chain(chain_len, initial_balance);
    let total_before: u128 = sovereign_accounts
      .iter()
      .map(|s| Balances::free_balance(s))
      .sum();
    let diag = run_blocks_with_diagnostics(
      &actor_ids,
      num_blocks,
      Weight::from_parts(u64::MAX, u64::MAX),
    );
    // Balance conservation (exact: System Actors pay no fees)
    let total_after: u128 = sovereign_accounts
      .iter()
      .map(|s| Balances::free_balance(s))
      .sum();
    assert_eq!(
      total_before,
      total_after,
      "Balance must be exactly conserved: drift={}",
      total_after.abs_diff(total_before),
    );
    // Every chain actor must receive service within the bounded run.
    for &id in &actor_ids {
      let count = diag.actor_cycle_counts[&id];
      assert!(count > 0, "Actor {id} never received service");
    }
    let total_executions: u32 = diag.actor_cycle_counts.values().sum();
    assert!(
      u64::from(total_executions) >= chain_len,
      "The run must complete at least one full traversal",
    );
    // Independent cadence detection remains bounded but may phase-shift Actors when due
    // materialization spans blocks; FIFO still orders every readiness that reaches service.
    let nonces: alloc::vec::Vec<u64> = actor_ids
      .iter()
      .filter_map(|&id| Actors::active_actor_state(id).map(|state| state.identity.cycle_nonce))
      .collect();
    let (min_n, max_n) = (*nonces.iter().min().unwrap(), *nonces.iter().max().unwrap());
    assert!(
      max_n.saturating_sub(min_n) <= 10,
      "Cadenced detection/service spread exceeds 10 (min={min_n}, max={max_n})",
    );
    assert!(min_n > 0, "Every actor must complete at least one cycle");
    assert_core_stability(&actor_ids, &diag);
  });
}

/// Diagnostic test: trace first 5 blocks in detail (execute_cycle only, no emergency)
#[test]
fn diagnose_over_capacity_first_blocks() {
  use super::common::new_test_ext;
  new_test_ext().execute_with(|| {
    System::set_block_number(1);
    let chain_len = 100u64;
    let initial_balance: u128 = 1_000_000 * crate::EXISTENTIAL_DEPOSIT;
    let (_actor_ids, _sovereign_accounts) = setup_circular_chain(chain_len, initial_balance);
    println!("\n=== Initial state ===");
    let active_count = pallet_deos_actors::ActorControlLocators::<Runtime>::iter_keys().count();
    println!("Active instances len: {}", active_count);
    for block in 2..=6 {
      System::set_block_number(block);
      System::reset_events();
      run_idle(Weight::from_parts(u64::MAX, u64::MAX));
      let executions: alloc::vec::Vec<u64> = System::events()
        .iter()
        .filter_map(|evt| {
          if let RuntimeEvent::Actors(Event::CycleSummary { actor_id, .. }) = &evt.event {
            Some(*actor_id)
          } else {
            None
          }
        })
        .collect();
      let min_id = executions.iter().min().copied();
      let max_id = executions.iter().max().copied();
      println!("\n=== Block {} ===", block);
      println!(
        "Executions: {} (IDs: {:?}..{:?})",
        executions.len(),
        min_id,
        max_id
      );
      // Check zero actors (2006-2020)
      let zero_actors: alloc::vec::Vec<u64> = (2006..=2020).collect();
      let zero_executed: alloc::vec::Vec<u64> = executions
        .iter()
        .filter(|id| zero_actors.contains(id))
        .cloned()
        .collect();
      println!(
        "Zero actors (2006-2020) executed: {} {:?}",
        zero_executed.len(),
        zero_executed
      );
    }
    // After 5 blocks, check nonce of zero actors
    println!("\n=== After 5 blocks ===");
    for id in 2006..=2010 {
      if let Some(inst) = Actors::active_actor_state(id) {
        println!(
          "Actors {}: cycle_nonce={}, last_cycle_block={}",
          id,
          inst.identity.cycle_nonce,
          inst
            .hot
            .last_cycle_block
            .map(|b| b.to_string())
            .unwrap_or_else(|| String::from("None"))
        );
      }
    }
    for id in 2006..=2010 {
      println!(
        "Actors {} present: {}",
        id,
        pallet_deos_actors::ActorControlLocators::<Runtime>::contains_key(id)
      );
    }
  });
}

/// A 100-actor chain remains fair while the configurable count ceiling and
/// WeightMeter independently bound per-block execution.
#[test]
fn circular_chain_respects_execution_ceiling_and_remains_fair() {
  use super::common::new_test_ext;
  new_test_ext().execute_with(|| {
    System::set_block_number(1);
    let chain_len = 100u64;
    let initial_balance: u128 = 1_000_000 * crate::EXISTENTIAL_DEPOSIT;
    let (actor_ids, sovereign_accounts) = setup_circular_chain(chain_len, initial_balance);
    // Bound both due-population traversal and a separate Service-ring traversal, then B+1.
    // Empty retained members also consume Control; this is not a fixed-horizon release profile.
    let num_blocks =
      u32::try_from(pallet_deos_actors::TriggerDeadlineHandles::<Runtime>::iter().count()).unwrap()
        + Actors::active_actor_count()
        + 1;
    let total_before: u128 = sovereign_accounts
      .iter()
      .map(|s| Balances::free_balance(s))
      .sum();
    let diag = run_blocks_with_diagnostics(
      &actor_ids,
      num_blocks,
      Weight::from_parts(u64::MAX, u64::MAX),
    );
    // Balance conservation (exact)
    let total_after: u128 = sovereign_accounts
      .iter()
      .map(|s| Balances::free_balance(s))
      .sum();
    assert_eq!(
      total_before,
      total_after,
      "Balance must be exactly conserved: drift={}",
      total_after.abs_diff(total_before),
    );
    // Per-block execution cap respected
    let execution_ceiling = <Runtime as pallet_deos_actors::Config>::MaxExecutionsPerBlock::get();
    assert!(
      diag.max_per_block <= execution_ceiling,
      "Per-block throughput must not exceed MaxExecutionsPerBlock={execution_ceiling} (got {})",
      diag.max_per_block,
    );
    // The finite due population must complete one traversal.
    let min_count = *diag.actor_cycle_counts.values().min().unwrap();
    let zero_actors: alloc::vec::Vec<u64> = diag
      .actor_cycle_counts
      .iter()
      .filter(|(_id, count)| **count == 0)
      .map(|(id, _)| *id)
      .collect();
    assert!(
      min_count > 0,
      "No starvation: every actor must execute at least once (min_count={}, \
       zero_actors={:?}, active_actors_len={})",
      min_count,
      &zero_actors[..zero_actors.len().min(10)],
      Actors::active_actor_count(),
    );
    // Fairness: examine cycle_nonce spread across chain actors.
    // With identical periodic actors, the queue scheduler should keep nonce spread minimal (≤ 2).
    let nonces: alloc::vec::Vec<u64> = actor_ids
      .iter()
      .filter_map(|&id| Actors::active_actor_state(id).map(|state| state.identity.cycle_nonce))
      .collect();
    let min_nonce = *nonces.iter().min().unwrap();
    let max_nonce = *nonces.iter().max().unwrap();
    let nonce_spread = max_nonce - min_nonce;
    assert!(
      nonce_spread <= 2,
      "Fairness: nonce spread {} exceeds 2 (min={}, max={})",
      nonce_spread,
      min_nonce,
      max_nonce,
    );
    // Complete traversal is the liveness floor; count ceilings do not promise throughput.
    let total_executions: u32 = diag.actor_cycle_counts.values().sum();
    assert!(
      total_executions >= actor_ids.len() as u32,
      "Total executions {total_executions} must cover all {} actors",
      actor_ids.len(),
    );
    assert_core_stability(&actor_ids, &diag);
  });
}

fn assert_synthetic_actor_genesis() {
  assert_eq!(Actors::active_actor_count(), 0);
  assert_eq!(Actors::actor_identity_count(), 0);
  assert_eq!(Actors::queue_occupancy(), 0);
  assert!(
    pallet_deos_actors::ActorControlLocators::<Runtime>::iter_keys()
      .next()
      .is_none()
  );
  assert!(
    pallet_deos_actors::ActorWaitingOccupancies::<Runtime>::iter()
      .next()
      .is_none()
  );
}

fn run_fairness_matrix_case(total_actors: u64, num_blocks: u32) -> StressDiagnostics {
  System::set_block_number(1);
  assert_synthetic_actor_genesis();
  assert_eq!(
    pallet_deos_actors::ActorControlLocators::<Runtime>::iter_keys().count(),
    0,
    "Synthetic genesis must contain no active actors before the fairness matrix",
  );
  let initial_balance = 10_000u128;
  let actor_ids = setup_inert_actors(total_actors, initial_balance);
  // Count through the pallet's public identity API rather than one residence storage map: inert
  // actors need not hold a control locator, so the locator count is not the population.
  let active_count = actor_ids
    .iter()
    .filter(|id| Actors::actor_identity(**id).is_some())
    .count() as u64;
  assert_eq!(
    active_count, total_actors,
    "Scenario must start with exact actor count (expected={}, got={})",
    total_actors, active_count,
  );
  let diag = run_blocks_with_diagnostics(&actor_ids, num_blocks, Weight::MAX);
  let budget = <Runtime as pallet_deos_actors::Config>::MaxExecutionsPerBlock::get() as u64;
  assert!(
    diag.max_per_block as u64 <= budget,
    "Per-block throughput must not exceed MaxExecutionsPerBlock={} (got {})",
    budget,
    diag.max_per_block,
  );
  let min_count = *diag.actor_cycle_counts.values().min().unwrap() as u64;
  let max_count = *diag.actor_cycle_counts.values().max().unwrap() as u64;
  let spread = max_count.saturating_sub(min_count);
  assert!(
    spread <= 4,
    "Fairness: nonce spread {} exceeds 4 (min={}, max={}, actors={}, blocks={})",
    spread,
    min_count,
    max_count,
    total_actors,
    num_blocks,
  );
  // Actual measured throughput, rather than the configured count ceiling, must still
  // cover every actor. The bounded spread assertion above owns relative fairness.
  let total_served: u64 = diag
    .actor_cycle_counts
    .values()
    .map(|&c| u64::from(c))
    .sum();
  assert!(
    total_served >= total_actors,
    "Scenario must serve every actor at least once (actors={}, served={})",
    total_actors,
    total_served,
  );
  let full_rotation_blocks = total_actors.div_ceil(budget);
  assert!(
    num_blocks as u64 >= full_rotation_blocks,
    "Scenario blocks {} must cover at least one full rotation {}",
    num_blocks,
    full_rotation_blocks,
  );
  assert_core_stability(&actor_ids, &diag);
  diag
}

// --- Scheduler Fast FIFO Stress (CI) ---

#[test]
fn scheduler_fast_fifo_dense_vs_sparse_topology_smoke() {
  let scenarios: [(u64, u32, u64); 2] = [(64, 96, 8), (256, 128, 16)];
  for (actors, blocks, stride) in scenarios {
    let dense_diag = synthetic_actor_test_ext().execute_with(|| {
      System::set_block_number(1);
      assert_synthetic_actor_genesis();
      let actor_ids = setup_inert_actors(actors, 10_000u128);
      run_blocks_with_diagnostics(&actor_ids, blocks, Weight::MAX)
    });
    let sparse_diag = synthetic_actor_test_ext().execute_with(|| {
      System::set_block_number(1);
      assert_synthetic_actor_genesis();
      let actor_ids = setup_inert_actors_sparse(actors, 10_000u128, stride);
      run_blocks_with_diagnostics(&actor_ids, blocks, Weight::MAX)
    });
    let dense_total: u32 = dense_diag.actor_cycle_counts.values().sum();
    let sparse_total: u32 = sparse_diag.actor_cycle_counts.values().sum();
    assert!(
      dense_total.abs_diff(sparse_total) <= 1,
      "Finite-horizon topology throughput may differ by at most one tail admission (actors={}, blocks={}, stride={}, dense={}, sparse={})",
      actors,
      blocks,
      stride,
      dense_total,
      sparse_total,
    );
    let dense_min = *dense_diag.actor_cycle_counts.values().min().unwrap_or(&0);
    let sparse_min = *sparse_diag.actor_cycle_counts.values().min().unwrap_or(&0);
    let dense_max = *dense_diag.actor_cycle_counts.values().max().unwrap_or(&0);
    let sparse_max = *sparse_diag.actor_cycle_counts.values().max().unwrap_or(&0);
    let dense_served = dense_diag
      .actor_cycle_counts
      .values()
      .filter(|&&count| count > 0)
      .count();
    let sparse_served = sparse_diag
      .actor_cycle_counts
      .values()
      .filter(|&&count| count > 0)
      .count();
    assert!(
      dense_served > 0 && dense_served.abs_diff(sparse_served) <= 1,
      "Finite-horizon topology may differ by at most one served tail Actor (actors={}, blocks={}, dense_served={}, sparse_served={})",
      actors,
      blocks,
      dense_served,
      sparse_served,
    );
    assert!(
      dense_max.saturating_sub(dense_min) <= 8,
      "Dense cadence/service spread exceeded bound=8 (actors={}, blocks={}, min={}, max={})",
      actors,
      blocks,
      dense_min,
      dense_max,
    );
    assert!(
      sparse_max.saturating_sub(sparse_min) <= 8,
      "Sparse cadence/service spread exceeded bound=8 (actors={}, blocks={}, min={}, max={})",
      actors,
      blocks,
      sparse_min,
      sparse_max,
    );
  }
}

#[test]
fn scheduler_fast_fifo_sparse_topology_liveness_smoke() {
  synthetic_actor_test_ext().execute_with(|| {
    System::set_block_number(1);
    assert_synthetic_actor_genesis();
    let actors = 256u64;
    let blocks = 192u32;
    let stride = 32u64;
    let actor_ids = setup_inert_actors_sparse(actors, 10_000u128, stride);
    let diag = run_blocks_with_diagnostics(&actor_ids, blocks, Weight::MAX);
    let served = actor_ids
      .iter()
      .filter(|actor_id| diag.actor_cycle_counts[actor_id] > 0)
      .count();
    assert!(
      served > 0 && served < actors as usize,
      "Finite sparse horizon must serve a nonempty strict prefix (actors={}, blocks={}, stride={}, served={})",
      actors,
      blocks,
      stride,
      served,
    );
    assert!(
      actor_ids[..served]
        .iter()
        .all(|actor_id| diag.actor_cycle_counts[actor_id] > 0)
        && actor_ids[served..]
          .iter()
          .all(|actor_id| diag.actor_cycle_counts[actor_id] == 0),
      "Sparse topology must preserve FIFO prefix liveness within a finite horizon (actors={}, blocks={}, stride={}, served={})",
      actors,
      blocks,
      stride,
      served,
    );
    let served_min = actor_ids[..served]
      .iter()
      .map(|actor_id| diag.actor_cycle_counts[actor_id])
      .min()
      .unwrap_or(0);
    let served_max = actor_ids[..served]
      .iter()
      .map(|actor_id| diag.actor_cycle_counts[actor_id])
      .max()
      .unwrap_or(0);
    assert!(
      served_max.saturating_sub(served_min) <= 3,
      "Sparse served-prefix fairness spread must stay bounded by 3 (min={}, max={})",
      served_min,
      served_max,
    );
  });
}

#[test]
fn reference_idle_budget_admits_mixed_tasks_without_starvation() {
  synthetic_actor_test_ext().execute_with(|| {
    System::set_block_number(1);
    assert_synthetic_actor_genesis();
    let mut actor_ids = setup_inert_actors(32, 10_000u128);
    let transfer_prefunding = 1_000 * crate::EXISTENTIAL_DEPOSIT;
    let (transfer_ids, transfer_accounts) = setup_circular_chain(32, transfer_prefunding);
    actor_ids.extend(transfer_ids.iter().copied());
    let mut expected_balances = transfer_accounts.iter().map(Balances::free_balance).collect::<Vec<_>>();
    let initial_total: u128 = expected_balances.iter().sum();
    let initial_issuance = Balances::total_issuance();
    let mut invoked = alloc::collections::BTreeSet::new();
    let budget =
      <<Runtime as pallet_deos_actors::Config>::ActorOnIdleReserve as Get<Weight>>::get();
    let (diag, _) = observe_scheduler_blocks(&actor_ids, 40, budget, |block| {
      let mut transfers_this_block = 0u32;
      for record in System::events() {
        match record.event {
          RuntimeEvent::Actors(Event::TransferExecuted { actor_id, cycle_nonce, step_index, asset, amount, to }) => {
            let index = transfer_ids.iter().position(|id| *id == actor_id).expect("only authored Transfer Actors execute");
            let next = (index + 1) % transfer_ids.len();
            assert_eq!(asset, AssetKind::Native);
            assert_eq!(to, transfer_accounts[next]);
            assert_eq!((cycle_nonce, step_index), (1, 0));
            assert!(amount > 0);
            assert!(invoked.insert(actor_id), "first-traversal Task executes once");
            expected_balances[index] = expected_balances[index].checked_sub(amount).unwrap();
            expected_balances[next] = expected_balances[next].checked_add(amount).unwrap();
            transfers_this_block += 1;
          }
          RuntimeEvent::Actors(Event::CycleSummary { actor_id, outcomes, .. }) if transfer_ids.contains(&actor_id) => {
            assert_eq!(outcomes, pallet_deos_actors::OutcomeTotals {
              executed_steps: 1,
              committed_effectful_tasks: 1,
              ..Default::default()
            }, "mixed Transfer must invoke the economic Task, not skip its predicate");
          }
          _ => {}
        }
      }
      let snapshot = Actors::finalized_block_resource_telemetry().unwrap();
      assert_eq!(snapshot.block_number(), block);
      assert!(!snapshot.optional_actor_work_halted());
      if transfers_this_block > 0 {
        assert!(snapshot.usage().actor_effect_used() != Weight::zero(), "real Transfers retain their economic resource owner");
      }
    });
    let counts: alloc::vec::Vec<u32> = actor_ids
      .iter()
      .map(|id| diag.actor_cycle_counts[id])
      .collect();
    let served = counts.iter().take_while(|&&count| count > 0).count();
    assert!(
      served > 32,
      "finite-horizon service must reach both inert and transfer tasks: {counts:?}"
    );
    assert!(
      counts[served..].iter().all(|&count| count == 0),
      "finite-horizon service must remain a strict FIFO prefix: {counts:?}"
    );
    let served_min = *counts[..served].iter().min().expect("served actors exist");
    let served_max = *counts[..served].iter().max().expect("served actors exist");
    assert!(
      served_max.saturating_sub(served_min) <= 1,
      "FIFO carry-over must keep served mixed-task nonce spread <= 1: {counts:?}"
    );
    assert_eq!(diag.total_failed_steps, 0);
    assert!(!invoked.is_empty(), "mixed workload must execute economic Tasks");
    for (&id, &count) in transfer_ids.iter().zip(&counts[32..]) {
      assert_eq!(invoked.contains(&id), count > 0);
    }
    for (&id, &count) in actor_ids.iter().zip(&counts) {
      assert_cadenced_pressure_actor(id, count);
    }
    let actual_balances = transfer_accounts.iter().map(Balances::free_balance).collect::<Vec<_>>();
    assert_eq!(actual_balances, expected_balances, "committed events reconstruct exact custody");
    assert_eq!(actual_balances.iter().sum::<u128>(), initial_total);
    assert_eq!(Balances::total_issuance(), initial_issuance);
    println!("MIXED_TASK_EFFECTS actors={} blocks=40 served={served} unserved={} actual_transfer_actors={} custody_conserved=true", actor_ids.len(), actor_ids.len() - served, invoked.len());
  });
}

#[test]
fn reference_idle_budget_converges_paged_wakeup_and_pure_close_pressure() {
  synthetic_actor_test_ext().execute_with(|| {
    System::set_block_number(1);
    assert_synthetic_actor_genesis();
    let retry_ids = setup_inert_actors(
      u64::from(<Runtime as pallet_deos_actors::Config>::MaxSweepBatch::get()),
      10_000u128,
    );
    let expired_count = <Runtime as pallet_deos_actors::Config>::MaxSweepBatch::get();
    let mut expired_ids = alloc::vec::Vec::new();
    for _ in 0..expired_count {
      expired_ids.push(create_system(
        ALICE,
        manual_schedule(),
        Some(ScheduleWindow { start: 1, end: 101 }),
        BoundedVec::try_from(vec![make_step(inert_task())]).expect("steps fits"),
      ));
    }
    let asset_id = 90u32;
    assert_ok!(create_test_asset(asset_id, &ALICE));
    assert_ok!(Assets::set_team(
      RuntimeOrigin::signed(ALICE),
      asset_id,
      ALICE.into(),
      ALICE.into(),
      ALICE.into(),
    ));
    let close_id = expired_ids[0];
    let close_account = actor_account(close_id);
    assert_ok!(mint_tokens(asset_id, &ALICE, &close_account, 500));
    let budget =
      <<Runtime as pallet_deos_actors::Config>::ActorOnIdleReserve as Get<Weight>>::get();
    let bounded_work = retry_ids.len().saturating_add(expired_ids.len()) as u32;
    let convergence_horizon = bounded_work.saturating_mul(8).saturating_add(32);
    let convergence_timestamp = 102u64.saturating_mul(6_000);
    for offset in 0..convergence_horizon {
      let block = 102u32.saturating_add(offset);
      System::set_block_number(block);
      set_consensus_timestamp(convergence_timestamp);
      Actors::on_initialize(block);
      run_idle(budget);
      let retries_done = retry_ids.iter().all(|id| {
        Actors::actor_hot(*id)
          .is_some_and(|hot| hot.wakeup_pointer.is_none() && hot.trigger_wakeup_pointer.is_some())
      });
      let closes_done = expired_ids
        .iter()
        .all(|id| Actors::active_actor_state(*id).is_none());
      let live_progress = retry_ids.iter().all(|id| {
        Actors::active_actor_state(*id).is_some_and(|state| state.identity.cycle_nonce > 0)
      });
      if retries_done && closes_done && live_progress {
        break;
      }
    }

    let pending_retries = retry_ids
      .iter()
      .filter(|id| {
        Actors::actor_hot(**id)
          .is_none_or(|hot| hot.wakeup_pointer.is_some() || hot.trigger_wakeup_pointer.is_none())
      })
      .copied()
      .collect::<Vec<_>>();
    assert!(
      pending_retries.is_empty(),
      "overdue block wakeups must converge back to cadence ownership: pending={:?}, first_hot={:?}, queue={:?}, resource={:?}",
      &pending_retries[..pending_retries.len().min(8)],
      pending_retries.first().and_then(|id| Actors::actor_hot(*id)),
      (Actors::queue_head(), Actors::queue_tail()),
      Actors::block_resource_state(),
    );
    assert!(
      retry_ids.iter().all(|id| {
        Actors::active_actor_state(*id).is_some_and(|state| state.identity.cycle_nonce > 0)
      }),
      "live actors must progress while cleanup converges"
    );
    let repair_batch = BoundedVec::try_from(expired_ids.clone()).expect("repair batch fits");
    assert_ok!(Actors::permissionless_sweep_many(
      RuntimeOrigin::signed(ALICE),
      repair_batch,
    ));
    assert!(
      expired_ids
        .iter()
        .all(|id| Actors::active_actor_state(*id).is_none()),
      "explicit bounded repair must close externally stranded actors"
    );
    assert_eq!(
      Assets::balance(asset_id, close_account),
      500,
      "pure terminal cleanup must preserve sovereign balances"
    );
  });
}

// --- Scheduler Stress FIFO (manual release-mode opt-in) ---

#[test]
#[ignore] // Heavy: manual release-mode run only; no workflow selects ignored tests
fn scheduler_stress_fifo_over_capacity_fairness_matrix() {
  let scenarios: [(u64, u32); 4] = [(48, 96), (100, 150), (1000, 252), (10_000, 2_500)];
  for (actors, blocks) in scenarios {
    synthetic_actor_test_ext().execute_with(|| {
      let _ = run_fairness_matrix_case(actors, blocks);
    });
  }
}

#[test]
#[ignore] // Heavy topology matrix: manual release-mode run only; no workflow selects ignored tests
fn scheduler_stress_fifo_dense_vs_sparse_topology_matrix() {
  let scenarios: [(u64, u32, u64); 3] = [(100, 200, 8), (1000, 300, 16), (5000, 1_500, 32)];
  for (actors, blocks, stride) in scenarios {
    let dense_diag = synthetic_actor_test_ext().execute_with(|| {
      System::set_block_number(1);
      assert_synthetic_actor_genesis();
      let actor_ids = setup_inert_actors(actors, 10_000u128);
      run_blocks_with_diagnostics(&actor_ids, blocks, Weight::MAX)
    });
    let sparse_diag = synthetic_actor_test_ext().execute_with(|| {
      System::set_block_number(1);
      assert_synthetic_actor_genesis();
      let actor_ids = setup_inert_actors_sparse(actors, 10_000u128, stride);
      run_blocks_with_diagnostics(&actor_ids, blocks, Weight::MAX)
    });
    let dense_total: u32 = dense_diag.actor_cycle_counts.values().sum();
    let sparse_total: u32 = sparse_diag.actor_cycle_counts.values().sum();
    assert_eq!(
      dense_total, sparse_total,
      "Topology must not change total execution throughput (actors={}, blocks={}, stride={})",
      actors, blocks, stride,
    );
    let dense_min = *dense_diag.actor_cycle_counts.values().min().unwrap_or(&0);
    let sparse_min = *sparse_diag.actor_cycle_counts.values().min().unwrap_or(&0);
    let dense_max = *dense_diag.actor_cycle_counts.values().max().unwrap_or(&0);
    let sparse_max = *sparse_diag.actor_cycle_counts.values().max().unwrap_or(&0);
    assert!(
      dense_min > 0 && sparse_min > 0,
      "No starvation allowed for dense or sparse topology (actors={}, blocks={})",
      actors,
      blocks,
    );
    assert!(
      dense_max.saturating_sub(dense_min) <= 8,
      "Dense cadence/service spread exceeded bound=8 (actors={}, blocks={}, min={}, max={})",
      actors,
      blocks,
      dense_min,
      dense_max,
    );
    assert!(
      sparse_max.saturating_sub(sparse_min) <= 8,
      "Sparse cadence/service spread exceeded bound=8 (actors={}, blocks={}, min={}, max={})",
      actors,
      blocks,
      sparse_min,
      sparse_max,
    );
  }
}

#[test]
#[ignore] // Heavy long-run sparse-liveness check: manual release-mode run only; no workflow selects ignored tests
fn scheduler_stress_fifo_sparse_topology_long_run_liveness() {
  synthetic_actor_test_ext().execute_with(|| {
    System::set_block_number(1);
    assert_synthetic_actor_genesis();
    let actors = 2000u64;
    let blocks = 1024u32;
    let stride = 32u64;
    let actor_ids = setup_inert_actors_sparse(actors, 10_000u128, stride);
    let diag = run_blocks_with_diagnostics(&actor_ids, blocks, Weight::MAX);
    let min_count = *diag.actor_cycle_counts.values().min().unwrap_or(&0);
    let max_count = *diag.actor_cycle_counts.values().max().unwrap_or(&0);
    assert!(
      min_count > 0,
      "Long-run sparse topology must remain starvation-free (actors={}, blocks={}, stride={})",
      actors,
      blocks,
      stride,
    );
    assert!(
      max_count.saturating_sub(min_count) <= 3,
      "Long-run sparse fairness spread must stay bounded by 3 (min={}, max={})",
      min_count,
      max_count,
    );
  });
}

#[test]
fn scheduler_512_mixed_clocks_survives_delayed_timestamp() {
  synthetic_actor_test_ext().execute_with(|| {
    System::set_block_number(1);
    assert_synthetic_actor_genesis();
    let tick_millis = primitives::ecosystem::params::ACTOR_CADENCE_TICK_MILLIS;
    set_consensus_timestamp(tick_millis);

    let tick_ids = setup_inert_actors(256, 10_000u128);
    let mut block_ids = alloc::vec::Vec::new();
    for _ in 0..256 {
      let actor_id = Actors::next_actor_id();
      assert_ok!(Actors::create_system_actor(
        RuntimeOrigin::root(),
        ALICE,
        Mutability::Mutable,
        inert_manual_window_contract(10, 1_000),
      ));
      block_ids.push(actor_id);
    }
    assert!(tick_ids.iter().all(|actor_id| {
      Actors::actor_hot(*actor_id).is_some_and(|hot| {
        hot
          .trigger_wakeup_pointer
          .is_some_and(|pointer| pointer.tick == 2)
      })
    }));

    // Pay at B=9 so the window starts at B+1. Earlier readiness would own a future
    // primary Deadline, not the existing Service prefix this FIFO witness requires.
    System::set_block_number(9);
    for actor_id in &block_ids {
      assert_ok!(Actors::manual_trigger(RuntimeOrigin::signed(ALICE), *actor_id));
      let hot = Actors::actor_hot(*actor_id).expect("manual Actor is active");
      assert!(hot.pending_signal);
      assert!(hot.wakeup_pointer.is_none());
      assert!(hot.queue_ticket.is_none());
      assert_eq!(Actors::service_nodes(*actor_id).unwrap().eligible_from, 10);
      assert!(Actors::deadline_handles(*actor_id).is_none());
    }
    System::set_block_number(10);
    set_consensus_timestamp(tick_millis.saturating_mul(100));
    let mut counts = tick_ids
      .iter()
      .chain(block_ids.iter())
      .map(|actor_id| (*actor_id, 0u32))
      .collect::<alloc::collections::BTreeMap<_, _>>();
    let ordered = block_ids
      .iter()
      .chain(tick_ids.iter())
      .copied()
      .collect::<Vec<_>>();
    let mut actual_order = Vec::new();

    for block in 10..=160 {
      System::set_block_number(block);
      System::reset_events();
      Actors::on_initialize(block);
      ensure_current_resource_state();
      Actors::on_idle(block, Weight::MAX);
      Actors::on_finalize(block);
      assert_eq!(System::block_number(), block);
      assert_eq!(crate::Timestamp::get(), tick_millis.saturating_mul(100));
      let mut served_this_block = alloc::collections::BTreeSet::new();
      for record in System::events() {
        let RuntimeEvent::Actors(Event::CycleSummary { actor_id, .. }) = record.event else {
          continue;
        };
        let Some(count) = counts.get_mut(&actor_id) else {
          continue;
        };
        assert!(
          served_this_block.insert(actor_id),
          "actor {actor_id} executed twice in block {block}",
        );
        *count = count.saturating_add(1);
        assert_eq!(*count, 1, "delayed cadence must not catch up in a burst");
        actual_order.push(actor_id);
        assert_eq!(
          actual_order,
          ordered[..actual_order.len()],
          "existing Service residents precede later Tick publications"
        );
      }
      if counts.values().all(|count| *count == 1) {
        break;
      }
    }

    let served = ordered
      .iter()
      .copied()
      .filter(|actor_id| counts.get(actor_id) == Some(&1))
      .collect::<alloc::vec::Vec<_>>();
    assert!(
      !served.is_empty(),
      "delayed mixed-clock service must make progress"
    );
    assert!(
      served.len() < ordered.len(),
      "the bounded horizon is intentionally shorter than full 512-Actor convergence",
    );
    assert_eq!(
      served,
      ordered[..served.len()],
      "the bounded horizon must preserve one strict canonical FIFO prefix",
    );
    for actor_id in &ordered {
      let hot = Actors::actor_hot(*actor_id).expect("mixed-clock stress actor remains active");
      assert!(hot.queue_ticket.is_none());
      if counts.get(actor_id) == Some(&1) {
        let state = Actors::active_actor_state(*actor_id).unwrap();
        assert_eq!(state.identity.cycle_nonce, 1);
        assert_eq!(state.hot.cycle_state, pallet_deos_actors::CycleState::Idle);
        assert!(!state.hot.pending_signal);
        assert!(state.run_state.is_none());
        assert!(Actors::service_nodes(*actor_id).is_none());
        assert!(hot.wakeup_pointer.is_none());
        let process = Actors::actor_processes(*actor_id).unwrap();
        assert_eq!(process.last_attempted, hot.last_cycle_block);
        if tick_ids.contains(actor_id) {
          assert!(hot.trigger_wakeup_pointer.is_some());
          assert!(Actors::deadline_handles(*actor_id).is_none());
          assert_eq!(process.residence, None);
          assert!(matches!(
            process.status,
            pallet_deos_actors::ProcessStatus::Disabled(disablement)
              if disablement.cause == pallet_deos_actors::ProcessDisableCause::Protocol
                && disablement.revival_authority == pallet_deos_actors::ProcessRevivalAuthority::Protocol
                && disablement.basis == pallet_deos_actors::SuspendedProcessBasis::Idle
          ));
        } else {
          assert!(hot.trigger_wakeup_pointer.is_none());
          let handle = Actors::deadline_handles(*actor_id).unwrap();
          assert_eq!(handle.key, WakeupKey::Block(1_001));
          assert_eq!(handle.actor.generation, process.generation);
          assert_eq!(process.status, pallet_deos_actors::ProcessStatus::Serving);
          assert_eq!(process.residence, Some(ProcessResidence::Deadline {
            key: handle.key, page: handle.page, slot: handle.slot,
          }));
        }
      } else {
        assert!(
          Actors::service_nodes(*actor_id).is_some() || hot.trigger_wakeup_pointer.is_some(),
          "unserved delayed-tick work retains canonical Service or trigger-wakeup residence",
        );
      }
    }
  });
}

#[test]
fn scheduler_small_cadenced_profile_retains_progress_and_current_residences() {
  synthetic_actor_test_ext().execute_with(|| {
    System::set_block_number(1);
    assert_synthetic_actor_genesis();
    let actor_ids = setup_inert_actors(8, 10_000u128);
    let (diag, pressure) = run_blocks_with_scheduler_diagnostics(&actor_ids, 32, Weight::MAX);
    assert!(pressure.max_service_members > 0, "observer must see Pending Service");
    assert!(pressure.max_deadline_members > 0, "observer must see temporal detector members");
    assert!(pressure.max_deadline_buckets > 0);
    assert_eq!(diag.total_failed_steps, 0);
    assert_eq!(Actors::service_header().count as usize, pallet_deos_actors::ServiceNodes::<Runtime>::iter_keys().count());
    assert_eq!(System::block_number(), 33);
    assert_eq!(crate::Timestamp::get(), 33 * primitives::ecosystem::params::ACTOR_CADENCE_TICK_MILLIS);
    for &actor_id in &actor_ids {
      let completed = diag.actor_cycle_counts[&actor_id];
      assert!(completed > 0, "small Cadenced/StopCycle group must complete for Actor {actor_id}");
      assert_cadenced_pressure_actor(actor_id, completed);
    }
    println!("Small cadence: completed={:?}, max_service_members={}, max_deadline_members={}, max_deadline_buckets={}",
      diag.actor_cycle_counts, pressure.max_service_members, pressure.max_deadline_members, pressure.max_deadline_buckets);
    #[cfg(feature = "try-runtime")]
    assert_ok!(Actors::try_state(System::block_number()));
  });
}

fn assert_cadenced_pressure_actor(actor_id: ActorId, completed: u32) -> Option<WakeupKey<u32>> {
  let state = Actors::active_actor_state(actor_id).expect("stress Actor remains active");
  assert_eq!(state.identity.cycle_nonce, u64::from(completed));
  assert_eq!(state.hot.cycle_state, pallet_deos_actors::CycleState::Idle);
  assert!(state.run_state.is_none());
  assert!(Actors::deadline_handles(actor_id).is_none());
  let process = Actors::actor_processes(actor_id).unwrap();
  let Some(pallet_deos_actors::ActorSemanticState::Active(record)) =
    pallet_deos_actors::ActorSemanticStates::<Runtime>::get(actor_id)
  else {
    panic!("stress Actor semantic authority remains active");
  };
  assert_eq!(process.generation, record.generation);
  if let Some(node) = Actors::service_nodes(actor_id) {
    assert!(state.hot.pending_signal);
    assert_eq!(node.generation, process.generation);
    assert_eq!(node.kind, pallet_deos_actors::ServiceResidenceKind::Pending);
    assert!(node.eligible_from > System::block_number());
    assert_eq!(process.status, pallet_deos_actors::ProcessStatus::Serving);
    assert_eq!(
      process.residence,
      Some(ProcessResidence::Service(node.kind))
    );
    assert!(pallet_deos_actors::TriggerDeadlineHandles::<Runtime>::get(actor_id).is_none());
    None
  } else {
    assert!(!state.hot.pending_signal);
    assert_eq!(process.residence, None);
    assert!(
      matches!(process.status, pallet_deos_actors::ProcessStatus::Disabled(disablement)
      if disablement.cause == pallet_deos_actors::ProcessDisableCause::Protocol
        && disablement.revival_authority == pallet_deos_actors::ProcessRevivalAuthority::Protocol
        && disablement.basis == pallet_deos_actors::SuspendedProcessBasis::Idle)
    );
    let handle = pallet_deos_actors::TriggerDeadlineHandles::<Runtime>::get(actor_id)
      .expect("Idle temporal Actor retains its Trigger deadline");
    assert_eq!(
      handle.actor,
      pallet_deos_actors::ActorRef {
        actor_id,
        generation: process.generation
      }
    );
    assert!(matches!(handle.key, WakeupKey::Tick(_)));
    let page = pallet_deos_actors::DeadlinePages::<Runtime>::get(handle.key, handle.page).unwrap();
    assert_eq!(
      page.entries.get(usize::from(handle.slot)),
      Some(&Some(handle.actor)),
      "Trigger handle must point to its deadline member"
    );
    Some(handle.key)
  }
}

// One same-clock first traversal: finite-window shortfall is censored, never discarded.
fn run_cadenced_pressure_contract(actors: u64, blocks: u32) -> (Vec<u64>, Vec<(u64, u32)>) {
  run_cadenced_pressure_contract_with_id_stride(actors, blocks, 1)
}

fn assert_matched_cadenced_setup(actor_ids: &[u64]) {
  let expected = inert_timer_contract().unwrap();
  let balance = Balances::free_balance(Actors::sovereign_account_id_system(actor_ids[0]));
  for &id in actor_ids {
    let state = Actors::active_actor_state(id).unwrap();
    assert_eq!(
      state.identity.last_control_mutation_block,
      System::block_number(),
      "matched control mutation clock"
    );
    assert_eq!(state.identity.owner, ALICE);
    assert_eq!(state.identity.mutability, Mutability::Mutable);
    assert!(matches!(
      state.identity.actor_class,
      pallet_deos_actors::ActorClass::System { .. }
    ));
    assert_eq!(state.identity.cycle_nonce, 0);
    assert_eq!(state.contract, expected);
    assert_eq!(state.hot.cycle_state, pallet_deos_actors::CycleState::Idle);
    assert!(!state.hot.pending_signal);
    assert!(state.run_state.is_none());
    assert_eq!(Actors::actor_processes(id).unwrap().generation, 1);
    assert_eq!(
      Balances::free_balance(Actors::sovereign_account_id_system(id)),
      balance
    );
  }
}

fn run_cadenced_pressure_contract_with_id_stride(
  actors: u64,
  blocks: u32,
  stride: u64,
) -> (Vec<u64>, Vec<(u64, u32)>) {
  let full_sweep_blocks = u32::try_from(actors).unwrap().checked_add(1).unwrap();
  let full_sweep = blocks == full_sweep_blocks;
  assert!(
    actors > 1 && blocks > 1 && (u64::from(blocks) < actors || full_sweep),
    "select a censored window or exactly N+1 blocks, never an adaptive extension"
  );
  System::set_block_number(1);
  assert_synthetic_actor_genesis();
  let actor_ids = setup_inert_actors_with_id_stride(actors, 10_000u128, stride);
  assert_matched_cadenced_setup(&actor_ids);
  println!("CADENCED_PRESSURE_CASE actors={actors} blocks={blocks} stride={stride}");
  let custody = actor_ids
    .iter()
    .map(|id| {
      let account = Actors::sovereign_account_id_system(*id);
      Balances::free_balance(account)
    })
    .collect::<Vec<_>>();
  let issuance = Balances::total_issuance();
  let owner_balance = Balances::free_balance(ALICE);
  let initial_tick = pallet_deos_actors::TriggerDeadlineHandles::<Runtime>::get(actor_ids[0])
    .unwrap()
    .key;
  for &id in &actor_ids {
    assert_eq!(
      pallet_deos_actors::TriggerDeadlineHandles::<Runtime>::get(id)
        .unwrap()
        .key,
      initial_tick
    );
  }
  let mut completions = Vec::<(u64, u32)>::new();
  let mut publications = alloc::collections::BTreeMap::new();
  let (diag, pressure) = observe_scheduler_blocks(&actor_ids, blocks, Weight::MAX, |block| {
    let mut distinct = alloc::collections::BTreeSet::new();
    let mut steps = 0u32;
    for record in System::events() {
      if let RuntimeEvent::Actors(Event::CycleSummary {
        actor_id,
        cycle_nonce,
        outcomes,
        ..
      }) = record.event
      {
        assert_eq!(
          outcomes,
          pallet_deos_actors::OutcomeTotals {
            executed_steps: 1,
            ..Default::default()
          }
        );
        assert!(
          distinct.insert(actor_id),
          "Q1 forbids a repeated Actor in one block"
        );
        assert_eq!(
          cycle_nonce, 1,
          "the first Tick sweep must not replay a Cycle"
        );
        assert_eq!(
          Some(&actor_id),
          actor_ids.get(completions.len()),
          "strict first-traversal FIFO"
        );
        assert!(
          publications.get(&actor_id).is_some_and(|at| *at < block),
          "B+1 must follow observed readiness publication"
        );
        completions.push((actor_id, block));
        steps += outcomes.executed_steps;
      }
    }
    for (id, node) in pallet_deos_actors::ServiceNodes::<Runtime>::iter() {
      assert_eq!(node.kind, pallet_deos_actors::ServiceResidenceKind::Pending);
      assert_eq!(node.eligible_from, block + 1);
      publications.entry(id).or_insert(block);
    }
    // on_finalize has checked phase/outstanding reservations and consumed the live ledger.
    let state = Actors::finalized_block_resource_telemetry().expect("finalized resource snapshot");
    assert_eq!(state.block_number(), block);
    assert!(Actors::block_resource_state().is_none());
    assert!(
      !state.optional_actor_work_halted(),
      "unresolved resource fault is not censoring"
    );
    let budget = state.budget();
    let usage = state.usage();
    assert!(
      usage
        .actor_control_used()
        .all_lte(budget.limits().actor_control())
    );
    assert_eq!(usage.actor_effect_used(), Weight::zero());
    assert_eq!(usage.user_dispatch_used(), Weight::zero());
    assert!(
      budget
        .fixed_envelope()
        .checked_add(&usage.actor_control_used())
        .unwrap()
        .all_lte(budget.maximum_block())
    );
    println!(
      "CADENCED_PRESSURE_BLOCK block={block} S={steps} A={}",
      distinct.len()
    );
  });
  assert_eq!(diag.total_failed_steps, 0);
  assert!(
    !completions.is_empty(),
    "conforming capacity must produce useful progress"
  );
  let completed_count = completions.len();
  let mut pending = 0usize;
  let mut detectors = 0usize;
  for (index, &id) in actor_ids.iter().enumerate() {
    let completed = u32::from(index < completed_count);
    assert_eq!(diag.actor_cycle_counts[&id], completed);
    let key = assert_cadenced_pressure_actor(id, completed);
    assert_eq!(
      Balances::free_balance(Actors::sovereign_account_id_system(id)),
      custody[index]
    );
    let disposition = match key {
      None => {
        if full_sweep {
          assert_eq!(
            (index, completed),
            (0, 1),
            "only the first Actor has published recurrence at full-sweep end"
          );
        } else {
          assert_eq!(completed, 0);
        }
        pending += 1;
        "pending_service"
      }
      Some(key) => {
        if completed == 0 {
          assert_eq!(key, initial_tick);
        } else {
          assert!(key > initial_tick);
        }
        detectors += 1;
        "temporal_detector"
      }
    };
    println!(
      "CADENCED_PRESSURE_ACTOR actor={id} first_completion={:?} disposition={disposition} trigger_deadline={key:?}",
      completions.get(index).map(|(_, block)| *block)
    );
  }
  assert_eq!(Balances::total_issuance(), issuance);
  assert_eq!(Balances::free_balance(ALICE), owner_balance);
  assert_eq!(Actors::service_header().count as usize, pending);
  assert_eq!(
    pallet_deos_actors::ServiceNodes::<Runtime>::iter_keys().count(),
    pending
  );
  assert_eq!(
    pallet_deos_actors::TriggerDeadlineHandles::<Runtime>::iter_keys().count(),
    detectors
  );
  let header_members: u64 = pallet_deos_actors::DeadlineHeaders::<Runtime>::iter_values()
    .map(|header| u64::from(header.count))
    .sum();
  let page_members = pallet_deos_actors::DeadlinePages::<Runtime>::iter_values()
    .map(|page| page.entries.iter().filter(|entry| entry.is_some()).count())
    .sum::<usize>();
  assert_eq!(header_members, detectors as u64, "no orphan deadline count");
  assert_eq!(page_members, detectors, "no orphan deadline membership");
  if full_sweep {
    assert_eq!(
      completed_count,
      actor_ids.len(),
      "every Actor completes in the source-derived first sweep"
    );
    assert_eq!(
      pending, 1,
      "next-round recurrence stays owed, not executed twice"
    );
    for (index, (_, block)) in completions.iter().enumerate() {
      assert_eq!(*block, u32::try_from(index).unwrap() + 3);
    }
  }
  let historical_target_met = actors == 10_000
    && completions
      .iter()
      .filter(|(_, block)| *block <= 2_501)
      .count()
      == 10_000;
  println!(
    "CADENCED_PRESSURE_SUMMARY actors={actors} blocks={blocks} stride={stride} completed={completed_count} unserved={} pending_service={pending} temporal_detectors={detectors} full_first_coverage={} historical_target_met={historical_target_met} max_service={} max_deadline_members={} max_deadline_buckets={}",
    actor_ids.len() - completed_count,
    completed_count == actor_ids.len(),
    pressure.max_service_members,
    pressure.max_deadline_members,
    pressure.max_deadline_buckets
  );
  #[cfg(feature = "try-runtime")]
  assert_ok!(Actors::try_state(System::block_number()));
  (actor_ids, completions)
}

#[test]
fn current_cadenced_pressure_contract_retains_censored_work() {
  synthetic_actor_test_ext().execute_with(|| {
    run_cadenced_pressure_contract(8, 4);
  });
}

#[test]
#[should_panic(expected = "Idle temporal Actor retains its Trigger deadline")]
fn current_cadenced_pressure_contract_rejects_lost_signal() {
  synthetic_actor_test_ext().execute_with(|| {
    let (ids, _) = run_cadenced_pressure_contract(8, 4);
    pallet_deos_actors::TriggerDeadlineHandles::<Runtime>::remove(ids[7]);
    assert_cadenced_pressure_actor(ids[7], 0);
  });
}

#[test]
#[should_panic(expected = "Trigger handle must point to its deadline member")]
fn current_cadenced_pressure_contract_rejects_unbacked_handle() {
  synthetic_actor_test_ext().execute_with(|| {
    let (ids, _) = run_cadenced_pressure_contract(8, 4);
    let handle = pallet_deos_actors::TriggerDeadlineHandles::<Runtime>::get(ids[7]).unwrap();
    pallet_deos_actors::DeadlinePages::<Runtime>::mutate(handle.key, handle.page, |page| {
      page.as_mut().unwrap().entries[usize::from(handle.slot)] = None;
    });
    assert_cadenced_pressure_actor(ids[7], 0);
  });
}

#[test]
fn current_cadenced_pressure_contract_completes_full_sweep() {
  synthetic_actor_test_ext().execute_with(|| {
    run_cadenced_pressure_contract(8, 9);
  });
}

fn assert_cadenced_topology_equivalence(actors: u64, stride: u64) {
  assert!(stride > 1);
  let blocks = u32::try_from(actors).unwrap().checked_add(1).unwrap();
  let (dense_ids, dense) = synthetic_actor_test_ext()
    .execute_with(|| run_cadenced_pressure_contract_with_id_stride(actors, blocks, 1));
  let (sparse_ids, sparse) = synthetic_actor_test_ext()
    .execute_with(|| run_cadenced_pressure_contract_with_id_stride(actors, blocks, stride));
  assert_eq!(dense.len(), sparse.len());
  for (index, ((dense_id, dense_block), (sparse_id, sparse_block))) in
    dense.iter().zip(&sparse).enumerate()
  {
    let offset = u64::try_from(index).unwrap();
    assert_eq!(*dense_id, dense_ids[0].checked_add(offset).unwrap());
    assert_eq!(
      *sparse_id,
      sparse_ids[0]
        .checked_add(offset.checked_mul(stride).unwrap())
        .unwrap()
    );
    assert_eq!(
      dense_block, sparse_block,
      "ID gaps must not alter normalized first-completion order or block"
    );
  }
  // Every completion is one StopCycle Step, so equal completion rows also determine per-block S/A.
  println!(
    "CADENCED_TOPOLOGY_SUMMARY actors={actors} blocks={blocks} sparse_stride={stride} normalized_first_completions_equal=true per_block_S_A_equal=true"
  );
}

#[test]
fn current_cadenced_topology_contract_crosses_page_boundary() {
  assert_cadenced_topology_equivalence(33, 32);
}

#[test]
#[should_panic(expected = "matched control mutation clock")]
fn current_cadenced_topology_contract_rejects_legacy_clock_asymmetry() {
  synthetic_actor_test_ext().execute_with(|| {
    System::set_block_number(1);
    let ids = setup_inert_actors_sparse(33, 10_000u128, 32);
    assert_matched_cadenced_setup(&ids);
  });
}

#[test]
#[ignore] // Explicit matched native dense/sparse safety, no physical-cost comparison.
fn current_cadenced_sparse_topology_first_sweep() {
  assert_cadenced_topology_equivalence(5_000, 32);
}

#[test]
#[ignore] // Explicit all-Actor progress question, not a fixed-window safety replay.
fn current_cadenced_scheduler_first_sweep_10k() {
  synthetic_actor_test_ext().execute_with(|| {
    run_cadenced_pressure_contract(10_000, 10_001);
  });
}

#[test]
#[ignore] // Current native safety/censoring; no historical throughput target gate.
fn current_cadenced_scheduler_occupancy_10k() {
  synthetic_actor_test_ext().execute_with(|| {
    run_cadenced_pressure_contract(10_000, 2_500);
  });
}

#[test]
#[ignore] // Historical throughput target: exact-only, not current acceptance.
fn profile_scheduler_queue_wakeup_occupancy_10k() {
  synthetic_actor_test_ext().execute_with(|| {
    System::set_block_number(1);
    assert_synthetic_actor_genesis();
    let actors = 10_000u64;
    let blocks = 2_500u32;
    let actor_ids = setup_inert_actors(actors, 10_000u128);
    let (diag, pressure) = run_blocks_with_scheduler_diagnostics(&actor_ids, blocks, Weight::MAX);
    let min_count = *diag.actor_cycle_counts.values().min().unwrap_or(&0);
    let max_count = *diag.actor_cycle_counts.values().max().unwrap_or(&0);
    let spread = max_count.saturating_sub(min_count);
    println!(
      "Actors scheduler profile: actors={}, blocks={}, min_completed_cycles={}, max_completed_cycles={}, spread={}, max_service_members={}, max_deadline_members={}, max_deadline_buckets={}",
      actors,
      blocks,
      min_count,
      max_count,
      spread,
      pressure.max_service_members,
      pressure.max_deadline_members,
      pressure.max_deadline_buckets,
    );
    assert!(min_count > 0, "10k stress profile must remain starvation-free");
    assert!(
      spread <= 4,
      "10k stress profile nonce spread {} exceeds release bound 4 (min={}, max={})",
      spread,
      min_count,
      max_count,
    );
  });
}

// Profiling utility: run manually in release mode for wall-clock matrix
#[test]
#[ignore]
fn profile_scheduler_wallclock_matrix() {
  use std::time::Instant;
  let scenarios: [(u64, u32); 4] = [(48, 96), (100, 150), (1000, 252), (10_000, 2_500)];
  for (actors, blocks) in scenarios {
    synthetic_actor_test_ext().execute_with(|| {
      let started = Instant::now();
      let diag = run_fairness_matrix_case(actors, blocks);
      let elapsed = started.elapsed();
      let total_executions: u32 = diag.actor_cycle_counts.values().sum();
      let ms_per_block = (elapsed.as_secs_f64() * 1_000.0) / (blocks as f64);
      println!(
        "Actors scheduler profile: actors={}, blocks={}, elapsed_ms={:.3}, ms_per_block={:.4}, total_executions={}",
        actors,
        blocks,
        elapsed.as_secs_f64() * 1_000.0,
        ms_per_block,
        total_executions,
      );
    });
  }
}

#[test]
fn genesis_sparse_id_space_executes_only_active_actors() {
  use super::common::new_test_ext;
  new_test_ext().execute_with(|| {
    System::set_block_number(1);
    let initial_balance: u128 = 1_000_000 * crate::EXISTENTIAL_DEPOSIT;
    // Genesis reserves IDs 0-14 as three active actors and twelve dormant identities,
    // including two sealed immutable Anchors. The gap after ID 14 stays empty until a
    // new actor is created.
    //
    // The canonical Ready FIFO addresses live control cells by ticket,
    // so service never scans the unused Actor-id space.
    //
    // Direct test funding bypasses ingress notification. The three genesis
    // contracts must therefore remain idle while the explicit timer fixture runs.
    assert_eq!(Actors::active_actor_count(), 3);
    assert_eq!(Actors::actor_identity_count(), 15);
    let genesis_ids_all: alloc::vec::Vec<u64> =
      alloc::vec![0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14,];
    for &id in &genesis_ids_all {
      let sov = Actors::sovereign_account_id_system(id);
      let _ = <Balances as Currency<crate::AccountId>>::deposit_creating(&sov, initial_balance);
    }
    // Dormant identities own no executable contract.
    for id in [2, 4, 5, 6, 7, 8, 9, 11, 13, 14] {
      let identity = Actors::actor_identity(id).expect("Mutable dormant identity exists");
      assert_eq!(identity.mutability, Mutability::Mutable);
      assert!(Actors::active_actor_state(id).is_none());
    }
    for id in [3, 12] {
      let identity = Actors::actor_identity(id).expect("Immutable Anchor identity exists");
      assert_eq!(identity.mutability, Mutability::Immutable);
      assert!(Actors::active_actor_state(id).is_none());
    }
    // Create a fresh actor at the current high end to extend the sparse space.
    let fresh_id = crate::Actors::next_actor_id();
    assert_eq!(fresh_id, 15);
    assert_ok!(Actors::create_system_actor(
      RuntimeOrigin::root(),
      ALICE,
      Mutability::Mutable,
      inert_timer_contract(),
    ));
    let sov_fresh = Actors::sovereign_account_id_system(fresh_id);
    let _ = <Balances as Currency<crate::AccountId>>::deposit_creating(&sov_fresh, initial_balance);
    let all_ids: alloc::vec::Vec<u64> = alloc::vec![fresh_id];
    // Block 2: only the explicit timer fixture fires.
    let block = 2u32;
    System::set_block_number(block);
    System::reset_events();
    Actors::on_initialize(block);
    run_idle(Weight::from_parts(u64::MAX, u64::MAX));
    System::set_block_number(3);
    System::reset_events();
    Actors::on_initialize(3);
    run_idle(Weight::from_parts(u64::MAX, u64::MAX));
    let mut executed_block_2: alloc::vec::Vec<_> = System::events()
      .iter()
      .filter_map(|evt| {
        if let RuntimeEvent::Actors(Event::CycleSummary { actor_id, .. }) = &evt.event {
          Some(*actor_id)
        } else {
          None
        }
      })
      .collect();
    executed_block_2.dedup();
    for &id in &all_ids {
      assert!(
        executed_block_2.contains(&id),
        "Actors {} must execute in the first eligible block despite sparse ID gaps \
         (total_actors={}, id_space=0..{}, executed={:?})",
        id,
        all_ids.len(),
        crate::Actors::next_actor_id(),
        executed_block_2,
      );
    }
    for id in [0, 1, 10] {
      assert!(!executed_block_2.contains(&id));
    }
    // The fresh timer actor continues without causing work for ingress-driven
    // genesis contracts. Advance to block 13 to verify sparse-ID stability.
    let block = 13u32;
    System::set_block_number(block);
    System::reset_events();
    Actors::on_initialize(block);
    run_idle(Weight::from_parts(u64::MAX, u64::MAX));
    run_next_idle(Weight::from_parts(u64::MAX, u64::MAX));
    let mut executed_block_13: alloc::vec::Vec<_> = System::events()
      .iter()
      .filter_map(|evt| {
        if let RuntimeEvent::Actors(Event::CycleSummary { actor_id, .. }) = &evt.event {
          Some(*actor_id)
        } else {
          None
        }
      })
      .collect();
    executed_block_13.dedup();
    assert_eq!(executed_block_13, all_ids);
  });
}

#[test]
fn execution_order_lower_id_executes_before_higher_id() {
  use super::common::new_test_ext;
  new_test_ext().execute_with(|| {
    System::set_block_number(1);
    let initial_balance: u128 = 1_000_000 * crate::EXISTENTIAL_DEPOSIT;
    // Actors-A (lower ID): transfers 10% of current NTVE to Actors-B sovereign
    let actor_a_id = crate::Actors::next_actor_id();
    assert_ok!(Actors::create_system_actor(
      RuntimeOrigin::root(),
      ALICE,
      Mutability::Mutable,
      inert_timer_contract(),
    ));
    age_fixture_control_clock(actor_a_id);
    let sov_a = Actors::sovereign_account_id_system(actor_a_id);
    let _ = <Balances as Currency<crate::AccountId>>::deposit_creating(&sov_a, initial_balance);
    // Actors-B (higher ID): transfers 10% of current NTVE to CHARLIE
    let actor_b_id = crate::Actors::next_actor_id();
    assert!(actor_b_id > actor_a_id, "B must have higher ID than A");
    assert_ok!(Actors::create_system_actor(
      RuntimeOrigin::root(),
      ALICE,
      Mutability::Mutable,
      inert_timer_contract(),
    ));
    age_fixture_control_clock(actor_b_id);
    let sov_b = Actors::sovereign_account_id_system(actor_b_id);
    let _ = <Balances as Currency<crate::AccountId>>::deposit_creating(&sov_b, initial_balance);
    // Update Actors-A steps: Transfer 10% NTVE → Actors-B sovereign
    let pct = Perbill::from_percent(10);
    let contract_steps_a: ContractSteps<Runtime> = alloc::vec![pallet_deos_actors::Step {
      precondition: None,
      task: Task::Transfer {
        asset: AssetKind::Native.into(),
        amount: AmountResolution::Percent(pct),
        to: sov_b.clone(),
      },
      on_error: StepErrorPolicy::AbortCycle,
    }]
    .try_into()
    .expect("fits");
    assert_ok!(update_actor_contract_partial!(
      RuntimeOrigin::root(),
      actor_a_id,
      (contract_steps_a, None,)
    ));
    // Update Actors-B steps: Transfer 10% NTVE → CHARLIE
    let contract_steps_b: ContractSteps<Runtime> = alloc::vec![pallet_deos_actors::Step {
      precondition: None,
      task: Task::Transfer {
        asset: AssetKind::Native.into(),
        amount: AmountResolution::Percent(pct),
        to: CHARLIE,
      },
      on_error: StepErrorPolicy::AbortCycle,
    }]
    .try_into()
    .expect("fits");
    assert_ok!(update_actor_contract_partial!(
      RuntimeOrigin::root(),
      actor_b_id,
      (contract_steps_b, None,)
    ));
    let charlie_before = Balances::free_balance(CHARLIE);
    // Materialize in block 2 and execute in the first eligible block.
    let block = 2u32;
    System::set_block_number(block);
    System::reset_events();
    Actors::on_initialize(block);
    run_idle(Weight::from_parts(u64::MAX, u64::MAX));
    System::set_block_number(3);
    System::reset_events();
    Actors::on_initialize(3);
    run_idle(Weight::from_parts(u64::MAX, u64::MAX));
    // Percent resolution and Actor fees both use current attempt-time balances. Compare the first
    // effect of each recurring Actor instead of treating the aggregate balance delta as one cycle.
    let first_transfers: alloc::vec::Vec<_> = actor_events()
      .into_iter()
      .filter_map(|event| match event {
        Event::TransferExecuted {
          actor_id,
          amount,
          to,
          ..
        } if actor_id == actor_a_id || actor_id == actor_b_id => Some((actor_id, amount, to)),
        _ => None,
      })
      .take(2)
      .collect();
    assert_eq!(first_transfers.len(), 2);
    assert_eq!(first_transfers[0].0, actor_a_id);
    assert_eq!(first_transfers[0].2, sov_b);
    assert_eq!(first_transfers[1].0, actor_b_id);
    assert_eq!(first_transfers[1].2, CHARLIE);
    assert!(
      first_transfers[1].1
        > pct.mul_floor(initial_balance.saturating_sub(crate::EXISTENTIAL_DEPOSIT)),
      "B's first attempt must resolve after receiving A's transfer"
    );
    assert!(Balances::free_balance(CHARLIE) > charlie_before);
    for actor_id in [actor_a_id, actor_b_id] {
      let hot = Actors::actor_hot(actor_id).expect("persistent timer Actor remains active");
      assert!(hot.queue_ticket.is_none());
      assert!(hot.wakeup_pointer.is_none());
    }
  });
}

// --- 10K Actors Stress Test ---

/// Validates the queue scheduler at production scale (10,000 active actors).
///
/// Runtime starts with genesis System Actors already occupying part of the active set.
/// This test fills the remaining capacity so ActiveActors reaches exactly 10,000,
/// then verifies starvation-freedom and fairness for newly added stress actors.
///
/// The configured execution ceiling and FIFO size determine the count-limited
/// rotation horizon; WeightMeter remains an independent limiter under finite budgets.
/// Nonce spread (max - min) must remain ≤ 3 for near-perfect fairness.
///
/// Acceptance criteria:
/// - ActiveActors reaches exactly 10,000
/// - Every stress actor executes at least once
/// - Nonce spread ≤ 2
/// - Zero deferrals (System Actors, Weight::MAX budget)
/// - Zero failed steps
#[test]
fn runtime_simulation_core_rolls_back_deos_adapter_effects() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let steps = transfer_contract_steps(BOB, AssetKind::Native, crate::EXISTENTIAL_DEPOSIT);
    let expected_contract = system_active_contract(manual_schedule(), None, steps.clone())
      .expect("system actor contract exists");
    let actor_id = create_system(ALICE, manual_schedule(), None, steps);
    fund_native(actor_id, 1_000 * crate::EXISTENTIAL_DEPOSIT);
    assert_ok!(Actors::manual_trigger(RuntimeOrigin::root(), actor_id));
    assert_eq!(
      Actors::service_nodes(actor_id)
        .expect("manual trigger publishes canonical Service work")
        .eligible_from,
      2
    );
    assert!(
      Actors::actor_hot(actor_id)
        .expect("simulation actor remains hot before service")
        .queue_ticket
        .is_none()
    );
    assert!(
      Actors::actor_hot(actor_id)
        .expect("simulation actor remains hot before service")
        .wakeup_pointer
        .is_none()
    );

    advance_idle_block();
    let actor_before = Actors::active_actor_state(actor_id)
      .expect("actor exists")
      .encode();
    let actor_balance_before = Balances::free_balance(&actor_account(actor_id));
    let bob_before = Balances::free_balance(BOB);
    let events_before = System::event_count();

    let result = Actors::simulate_current_contract(
      actor_id,
      pallet_deos_actors::ActorType::System,
      Mutability::Mutable,
      expected_contract,
      SimulationMode::FreshCurrentPlan,
      pallet_deos_actors::SimulationBudget {
        actor_control: Weight::from_parts(u64::MAX / 2, u64::MAX / 2),
        shared_economic: Weight::from_parts(u64::MAX / 2, u64::MAX / 2),
      },
    )
    .expect("ready DEOS actor simulates");

    assert_eq!(result.status, AttemptDisposition::Completed);
    assert_eq!(result.cycle_nonce, 1);
    assert_eq!(result.steps.len(), 1);
    assert_eq!(result.steps[0].outcome, StepOutcome::Executed);
    assert_eq!(
      Actors::active_actor_state(actor_id).map(|state| state.encode()),
      Some(actor_before)
    );
    assert_eq!(Balances::free_balance(BOB), bob_before);
    assert_eq!(
      Balances::free_balance(&actor_account(actor_id)),
      actor_balance_before
    );
    assert_eq!(System::event_count(), events_before);
  });
}

#[derive(Clone, Copy, Debug)]
struct UserDispatchSaturation {
  calls: u32,
  next_weight: Weight,
}

fn saturate_user_base_with_remarks(
  signer: &sr25519::Pair,
  nonce: &mut u32,
  marker: u32,
) -> UserDispatchSaturation {
  let user_base = BlockResourceBudgetValue::get().limits().user_base_turn();
  let mut calls = 0u32;
  loop {
    assert!(calls < 10_000, "remark saturation must remain bounded");
    let call = RuntimeCall::System(polkadot_sdk::frame_system::Call::remark {
      remark: marker.to_le_bytes().to_vec(),
    });
    let extrinsic = signed_extrinsic(signer, crate::Nonce::from(*nonce), call);
    let next_weight = polkadot_sdk::frame_system::calculate_consumed_extrinsic_weight::<RuntimeCall>(
      &crate::configs::RuntimeBlockWeights::get(),
      &extrinsic.get_dispatch_info(),
      extrinsic.encoded_size(),
    );
    let state = Actors::block_resource_state().expect("prepass resource state exists");
    let remaining = user_base
      .checked_sub(&state.usage().user_dispatch_used())
      .unwrap_or_else(Weight::zero);
    if !next_weight.all_lte(remaining) {
      assert!(calls > 0, "user base must admit at least one remark");
      return UserDispatchSaturation { calls, next_weight };
    }
    let outcome = Executive::apply_extrinsic(extrinsic)
      .unwrap_or_else(|error| panic!("valid user remark rejected: {error:?}"));
    assert!(outcome.is_ok(), "user remark dispatch failed: {outcome:?}");
    *nonce = nonce.saturating_add(1);
    calls = calls.saturating_add(1);
  }
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum ProductionStopReason {
  QueueEmpty,
  CausalCutoff,
  ActorControl,
  SharedEconomic,
  SameBlockOrTopology,
  AccountingHalt,
}

#[derive(Debug)]
struct ProductionBlockSample {
  block: u32,
  base_committed_steps: u32,
  drain_committed_steps: u32,
  progressed_actor_ids: Vec<ActorId>,
  failed_steps: u32,
  openings: u32,
  completions: u32,
  closures: u32,
  cadenced_occurrences: u32,
  actor_control_used: Weight,
  actor_effect_used: Weight,
  user_dispatch_used: Weight,
  user_dispatch_calls: u32,
  next_user_dispatch_weight: Option<Weight>,
  budget: pallet_deos_actors::BlockResourceBudget,
  service_count: u32,
  optional_actor_work_halted: bool,
  stop_reason: ProductionStopReason,
}

impl ProductionBlockSample {
  fn user_remaining(&self) -> Weight {
    self
      .budget
      .limits()
      .user_base_turn()
      .checked_sub(&self.user_dispatch_used)
      .unwrap_or_else(Weight::zero)
  }
}

#[derive(Debug, Default)]
struct ProductionThroughputDiagnostics {
  samples: Vec<ProductionBlockSample>,
  progressed_actor_ids: BTreeSet<ActorId>,
  last_progress_block: BTreeMap<ActorId, u32>,
  maximum_service_gap_blocks: u32,
}

#[derive(Debug, Default)]
struct ProductionPhaseSummary {
  committed_steps: u32,
  failed_steps: u32,
  openings: u32,
  completions: u32,
  closures: u32,
  cadenced_occurrences: u32,
  actor_ids: Vec<ActorId>,
}

fn one_step_phase_summary(event_start: usize, event_end: usize) -> ProductionPhaseSummary {
  let events = System::events();
  assert!(event_start <= event_end && event_end <= events.len());
  let mut summary = ProductionPhaseSummary::default();
  for record in events.iter().take(event_end).skip(event_start) {
    match &record.event {
      RuntimeEvent::Actors(Event::CycleStarted { .. }) => {
        summary.openings = summary.openings.saturating_add(1);
      }
      RuntimeEvent::Actors(Event::CycleSummary {
        actor_id, outcomes, ..
      }) => {
        let dispositions = outcomes
          .executed_steps
          .saturating_add(outcomes.precondition_skips)
          .saturating_add(outcomes.skipped_resolution)
          .saturating_add(outcomes.skipped_funding_unavailable)
          .saturating_add(outcomes.failed_steps);
        assert_eq!(
          dispositions, 1,
          "One-Step production profile emitted a non-unit cumulative disposition for Actor {actor_id}"
        );
        summary.committed_steps = summary.committed_steps.saturating_add(dispositions);
        summary.failed_steps = summary.failed_steps.saturating_add(outcomes.failed_steps);
        summary.completions = summary.completions.saturating_add(1);
        summary.actor_ids.push(*actor_id);
      }
      RuntimeEvent::Actors(Event::ActorClosed { .. }) => {
        summary.closures = summary.closures.saturating_add(1);
      }
      RuntimeEvent::Actors(Event::TriggerOccurrenceProcessed {
        trigger_family: pallet_deos_actors::TriggerFamily::Cadenced,
        ..
      }) => {
        summary.cadenced_occurrences = summary.cadenced_occurrences.saturating_add(1);
      }
      _ => {}
    }
  }
  summary
}

fn nearest_rank_percentile(values: &[u32], percentile: usize) -> u32 {
  if values.is_empty() {
    return 0;
  }
  let mut sorted = values.to_vec();
  sorted.sort_unstable();
  let rank = percentile
    .saturating_mul(sorted.len())
    .div_ceil(100)
    .saturating_sub(1)
    .min(sorted.len().saturating_sub(1));
  sorted[rank]
}

#[test]
fn one_step_diagnostics_distinguish_pending_service_from_empty() {
  super::common::synthetic_actor_test_ext().execute_with(|| {
    System::set_block_number(1);
    let steps = vec![make_step(Task::StopCycle)]
      .try_into()
      .expect("one Step fits");
    let actor_id = create_system(ALICE, manual_schedule(), None, steps);
    assert_ok!(Actors::manual_trigger(RuntimeOrigin::root(), actor_id));
    let node = Actors::service_nodes(actor_id).expect("Manual signal publishes Service membership");
    assert_eq!(node.eligible_from, 2);
    assert_eq!(pallet_deos_actors::ServiceHeader::<Runtime>::get().count, 1);
    assert_eq!((Actors::queue_head(), Actors::queue_tail()), (0, 0));
    set_consensus_timestamp(primitives::ecosystem::params::ACTOR_CADENCE_TICK_MILLIS);
    ensure_current_resource_state();
    let base_event_end = System::events().len();
    Actors::on_idle(1, Weight::MAX);
    let mut diagnostics = ProductionThroughputDiagnostics::default();
    diagnostics.record_one_step_block(1, base_event_end, Weight::zero(), Weight::zero(), None);
    assert_eq!(diagnostics.samples[0].completions, 0);
    assert_eq!(pallet_deos_actors::ServiceHeader::<Runtime>::get().count, 1);
    assert_eq!(
      diagnostics.samples[0].stop_reason,
      ProductionStopReason::CausalCutoff
    );
    assert_eq!(diagnostics.samples[0].service_count, 1);
    let valid_node = Actors::service_nodes(actor_id).unwrap();
    let mut invalid_node = valid_node;
    invalid_node.generation += 1;
    pallet_deos_actors::ServiceNodes::<Runtime>::insert(actor_id, invalid_node);
    assert!(
      std::panic::catch_unwind(|| {
        ProductionThroughputDiagnostics::default().record_one_step_block(
          1,
          base_event_end,
          Weight::zero(),
          Weight::zero(),
          None,
        );
      })
      .is_err()
    );
    pallet_deos_actors::ServiceNodes::<Runtime>::insert(actor_id, valid_node);
    Actors::on_finalize(1);

    System::set_block_number(2);
    System::reset_events();
    System::set_block_consumed_resources(Weight::zero(), 0);
    set_consensus_timestamp(2 * primitives::ecosystem::params::ACTOR_CADENCE_TICK_MILLIS);
    ensure_current_resource_state();
    let base_event_end = System::events().len();
    Actors::on_idle(2, Weight::MAX);
    diagnostics.record_one_step_block(2, base_event_end, Weight::zero(), Weight::zero(), None);
    assert_eq!(diagnostics.samples[1].completions, 1);
    assert_eq!(diagnostics.samples[1].service_count, 0);
    assert_eq!(
      diagnostics.samples[1].stop_reason,
      ProductionStopReason::QueueEmpty
    );
    Actors::on_finalize(2);
  });
}

#[test]
fn one_step_diagnostics_use_the_frozen_budget_not_host_configuration() {
  super::common::synthetic_actor_test_ext().execute_with(|| {
    super::actors_design_comparison::with_isolated_block(1, || {
      System::set_block_number(1);
      set_consensus_timestamp(primitives::ecosystem::params::ACTOR_CADENCE_TICK_MILLIS);
      ensure_current_resource_state();
      let base_event_end = System::events().len();
      Actors::on_idle(1, Weight::MAX);
      let telemetry = Actors::finalized_block_resource_telemetry().unwrap();
      let mut diagnostics = ProductionThroughputDiagnostics::default();
      diagnostics.record_one_step_block(1, base_event_end, Weight::zero(), Weight::zero(), None);
      let sample = &diagnostics.samples[0];
      let configured = BlockResourceBudgetValue::get();
      assert_ne!(
        telemetry.budget(),
        configured,
        "existing isolated test policy differs"
      );
      assert_eq!(sample.budget, telemetry.budget());
      assert_eq!(
        sample.user_remaining(),
        telemetry
          .budget()
          .limits()
          .user_base_turn()
          .checked_sub(&telemetry.usage().user_dispatch_used())
          .unwrap()
      );
      assert_ne!(
        sample.user_remaining(),
        configured
          .limits()
          .user_base_turn()
          .checked_sub(&telemetry.usage().user_dispatch_used())
          .unwrap()
      );
      diagnostics.print_summary("ONE_STEP_OBSERVER_FROZEN_BUDGET");
      Actors::on_finalize(1);
    });
  });
}

impl ProductionThroughputDiagnostics {
  fn record_one_step_block(
    &mut self,
    block: u32,
    base_event_end: usize,
    next_control_maximum: Weight,
    next_effect_maximum: Weight,
    user_saturation: Option<UserDispatchSaturation>,
  ) {
    let event_end = System::events().len();
    let mut base = one_step_phase_summary(0, base_event_end);
    let drain = one_step_phase_summary(base_event_end, event_end);
    base.actor_ids.extend(drain.actor_ids.iter().copied());
    let distinct_actor_ids = base.actor_ids.iter().copied().collect::<BTreeSet<_>>();
    let committed_steps = base.committed_steps.saturating_add(drain.committed_steps);
    assert_eq!(
      committed_steps,
      distinct_actor_ids.len() as u32,
      "Q1 requires committed Steps to equal distinct progressed Actors in block {block}"
    );
    self
      .progressed_actor_ids
      .extend(base.actor_ids.iter().copied());
    for actor_id in &base.actor_ids {
      if let Some(previous) = self.last_progress_block.insert(*actor_id, block) {
        self.maximum_service_gap_blocks = self
          .maximum_service_gap_blocks
          .max(block.saturating_sub(previous));
      }
    }
    let telemetry = Actors::finalized_block_resource_telemetry()
      .filter(|telemetry| telemetry.block_number() == block)
      .expect("saturated production block must finalize current resource telemetry");
    let usage = telemetry.usage();
    let optional_actor_work_halted = telemetry.optional_actor_work_halted();
    let budget = telemetry.budget();
    let limits = budget.limits();
    let control_remaining = limits
      .actor_control()
      .checked_sub(&usage.actor_control_used())
      .unwrap_or_else(Weight::zero);
    let shared_remaining = limits
      .shared_economic()
      .checked_sub(&usage.shared_used().expect("resource usage addition fits"))
      .unwrap_or_else(Weight::zero);
    let header = pallet_deos_actors::ServiceHeader::<Runtime>::get();
    assert_eq!(
      header.cursor.is_none(),
      header.count == 0,
      "Service header occupancy/cursor agree"
    );
    let frontier = header.cursor.map(|member| {
      let node =
        Actors::service_nodes(member.actor_id).expect("Service cursor has backing membership");
      assert_eq!(
        node.generation, member.generation,
        "Service cursor generation agrees"
      );
      node
    });
    // These are frontier/capacity hints, not scheduler-certified terminal reasons.
    let stop_reason = if optional_actor_work_halted {
      ProductionStopReason::AccountingHalt
    } else if header.count == 0 {
      ProductionStopReason::QueueEmpty
    } else if frontier.is_some_and(|node| node.eligible_from > block) {
      ProductionStopReason::CausalCutoff
    } else if frontier.is_some_and(|node| node.last_considered == block) {
      ProductionStopReason::SameBlockOrTopology
    } else if !next_control_maximum.all_lte(control_remaining) {
      ProductionStopReason::ActorControl
    } else if !next_effect_maximum.all_lte(shared_remaining) {
      ProductionStopReason::SharedEconomic
    } else {
      ProductionStopReason::SameBlockOrTopology
    };
    self.samples.push(ProductionBlockSample {
      block,
      base_committed_steps: base.committed_steps,
      drain_committed_steps: drain.committed_steps,
      progressed_actor_ids: base.actor_ids,
      failed_steps: base.failed_steps.saturating_add(drain.failed_steps),
      openings: base.openings.saturating_add(drain.openings),
      completions: base.completions.saturating_add(drain.completions),
      closures: base.closures.saturating_add(drain.closures),
      cadenced_occurrences: base
        .cadenced_occurrences
        .saturating_add(drain.cadenced_occurrences),
      actor_control_used: usage.actor_control_used(),
      actor_effect_used: usage.actor_effect_used(),
      user_dispatch_used: usage.user_dispatch_used(),
      user_dispatch_calls: user_saturation
        .map(|saturation| saturation.calls)
        .unwrap_or(0),
      next_user_dispatch_weight: user_saturation.map(|saturation| saturation.next_weight),
      budget,
      service_count: header.count,
      optional_actor_work_halted,
      stop_reason,
    });
  }

  fn assert_complete_first_traversal(&self, actor_ids: &[ActorId]) {
    assert_eq!(self.progressed_actor_ids.len(), actor_ids.len());
    assert!(
      actor_ids
        .iter()
        .all(|actor_id| self.progressed_actor_ids.contains(actor_id))
    );
    assert_eq!(
      self
        .samples
        .iter()
        .map(|sample| sample.failed_steps)
        .sum::<u32>(),
      0
    );
    assert!(
      self
        .samples
        .iter()
        .all(|sample| !sample.optional_actor_work_halted)
    );
  }

  fn cadenced_occurrences(&self) -> u32 {
    self
      .samples
      .iter()
      .map(|sample| sample.cadenced_occurrences)
      .sum()
  }

  fn print_summary(&self, label: &str) {
    let base_steps = self
      .samples
      .iter()
      .map(|sample| sample.base_committed_steps)
      .sum::<u32>();
    let drain_steps = self
      .samples
      .iter()
      .map(|sample| sample.drain_committed_steps)
      .sum::<u32>();
    let total_steps = base_steps.saturating_add(drain_steps);
    let per_block_steps = self
      .samples
      .iter()
      .map(|sample| sample.progressed_actor_ids.len() as u32)
      .collect::<Vec<_>>();
    let min_steps = per_block_steps.iter().copied().min().unwrap_or(0);
    let max_steps = per_block_steps.iter().copied().max().unwrap_or(0);
    let p50_steps = nearest_rank_percentile(&per_block_steps, 50);
    let p95_steps = nearest_rank_percentile(&per_block_steps, 95);
    let p99_steps = nearest_rank_percentile(&per_block_steps, 99);
    let step_histogram =
      per_block_steps
        .iter()
        .fold(BTreeMap::<u32, u32>::new(), |mut histogram, steps| {
          histogram
            .entry(*steps)
            .and_modify(|count| *count = count.saturating_add(1))
            .or_insert(1);
          histogram
        });
    let step_histogram_json = step_histogram
      .iter()
      .map(|(steps, blocks)| format!("\"{steps}\":{blocks}"))
      .collect::<Vec<_>>()
      .join(",");
    let failed_steps = self
      .samples
      .iter()
      .map(|sample| sample.failed_steps)
      .sum::<u32>();
    let openings = self
      .samples
      .iter()
      .map(|sample| sample.openings)
      .sum::<u32>();
    let completions = self
      .samples
      .iter()
      .map(|sample| sample.completions)
      .sum::<u32>();
    let closures = self
      .samples
      .iter()
      .map(|sample| sample.closures)
      .sum::<u32>();
    let halted_blocks = self
      .samples
      .iter()
      .filter(|sample| sample.optional_actor_work_halted)
      .count();
    let user_dispatch_calls = self
      .samples
      .iter()
      .map(|sample| sample.user_dispatch_calls)
      .sum::<u32>();
    let user_saturated_blocks = self
      .samples
      .iter()
      .filter(|sample| {
        sample
          .next_user_dispatch_weight
          .is_some_and(|next| !next.all_lte(sample.user_remaining()))
      })
      .count();
    let stop_counts = self.samples.iter().fold(
      BTreeMap::<ProductionStopReason, u32>::new(),
      |mut counts, sample| {
        counts
          .entry(sample.stop_reason)
          .and_modify(|count| *count = count.saturating_add(1))
          .or_insert(1);
        counts
      },
    );
    let stop_count = |reason| stop_counts.get(&reason).copied().unwrap_or(0);
    let cadenced_occurrences = self.cadenced_occurrences();
    let last = self.samples.last();
    let last_control = last
      .map(|sample| sample.actor_control_used)
      .unwrap_or_else(Weight::zero);
    let last_effect = last
      .map(|sample| sample.actor_effect_used)
      .unwrap_or_else(Weight::zero);
    let last_user = last
      .map(|sample| sample.user_dispatch_used)
      .unwrap_or_else(Weight::zero);
    let last_user_remaining = last
      .map(ProductionBlockSample::user_remaining)
      .unwrap_or_else(Weight::zero);
    println!(
      "ACTOR_THROUGHPUT_REPORT_V2 {{\"profile\":\"{label}\",\"blocks\":{},\"totalSteps\":{total_steps},\"baseSteps\":{base_steps},\"drainSteps\":{drain_steps},\"failedSteps\":{failed_steps},\"openings\":{openings},\"completions\":{completions},\"closures\":{closures},\"meanSteps\":{:.4},\"p50Steps\":{p50_steps},\"p95Steps\":{p95_steps},\"p99Steps\":{p99_steps},\"minSteps\":{min_steps},\"maxSteps\":{max_steps},\"stepHistogram\":{{{step_histogram_json}}},\"maximumServiceGapBlocks\":{},\"haltedBlocks\":{halted_blocks},\"userDispatchCalls\":{user_dispatch_calls},\"userSaturatedBlocks\":{user_saturated_blocks},\"stopQueueEmpty\":{},\"stopCausalCutoff\":{},\"stopActorControl\":{},\"stopSharedEconomic\":{},\"stopSameBlockOrTopology\":{},\"stopAccountingHalt\":{},\"lastBlock\":{},\"lastControlRefTime\":{},\"lastControlProofSize\":{},\"lastEffectRefTime\":{},\"lastEffectProofSize\":{},\"lastUserRefTime\":{},\"lastUserProofSize\":{},\"lastUserRemainingRefTime\":{},\"lastUserRemainingProofSize\":{},\"lastServiceCount\":{}}}",
      self.samples.len(),
      total_steps as f64 / self.samples.len().max(1) as f64,
      self.maximum_service_gap_blocks,
      stop_count(ProductionStopReason::QueueEmpty),
      stop_count(ProductionStopReason::CausalCutoff),
      stop_count(ProductionStopReason::ActorControl),
      stop_count(ProductionStopReason::SharedEconomic),
      stop_count(ProductionStopReason::SameBlockOrTopology),
      stop_count(ProductionStopReason::AccountingHalt),
      last.map(|sample| sample.block).unwrap_or(0),
      last_control.ref_time(),
      last_control.proof_size(),
      last_effect.ref_time(),
      last_effect.proof_size(),
      last_user.ref_time(),
      last_user.proof_size(),
      last_user_remaining.ref_time(),
      last_user_remaining.proof_size(),
      last.map(|sample| sample.service_count).unwrap_or(0),
    );
    println!(
      "ACTOR_FREQUENCY_REPORT_V1 {{\"profile\":\"{label}\",\"committedSteps\":{total_steps},\"openings\":{openings},\"completions\":{completions},\"cadencedOccurrences\":{cadenced_occurrences}}}"
    );
  }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum TransferMatrixPhase {
  FreshOpening,
  Running,
}

fn unpredicated_passive_opening_block_control() -> Weight {
  type W = crate::weights::pallet_deos_actors::SubstrateWeight<Runtime>;
  let selector =
    W::service_round_begin_populated().saturating_add(W::service_round_probe_eligible());
  // This synthetic hook fixture has empty Deadline/dependency probes and one discovery per pass.
  let baseline = [
    W::scheduler_on_initialize_cutoff(),
    W::classify_due_block_deadline(),
    W::classify_due_tick_deadline(),
    W::dependency_scan_source_probe(),
    W::scheduler_on_idle_base(),
    W::block_resource_finalize(),
    selector.saturating_mul(2),
  ]
  .into_iter()
  .fold(Weight::zero(), |total, owner| {
    total
      .checked_add(&owner)
      .expect("fixed synthetic Control sum fits")
  });
  // Echo of the owner sum above, pinned so a regenerated owner cannot move it silently.
  assert_eq!(baseline, Weight::from_parts(1_771_689_000, 24_590));
  let suffix = W::service_round_admit_eligible()
    .max(W::service_member_retire_interior())
    .max(W::service_member_retire_pair_cursor())
    .max(W::service_member_retire_singleton());
  // Opening/Completed/None with zero predicates selects the complete header owner for either class.
  [
    baseline,
    selector,
    W::scheduler_actor_state_probe(),
    W::scheduler_inner_opening_user_complete_header_max(),
    W::action_invocation_receipt(),
    suffix,
  ]
  .into_iter()
  .fold(Weight::zero(), |total, owner| {
    total
      .checked_add(&owner)
      .expect("complete synthetic Opening sum fits")
  })
}

fn transfer_matrix_predicates(
  count: u32,
) -> Vec<pallet_deos_actors::Predicate<AssetKind, u128, u32, primitives::OracleFeedId>> {
  (0..count)
    .map(|offset| pallet_deos_actors::Predicate::BalanceNotEquals {
      asset: AssetKind::Native,
      threshold: 10_000u128
        .saturating_mul(crate::EXISTENTIAL_DEPOSIT)
        .saturating_add(u128::from(offset))
        .saturating_add(1),
    })
    .collect()
}

fn measure_transfer_matrix_cell(
  phase: TransferMatrixPhase,
  predicate_count: u32,
) -> (Weight, Weight) {
  super::common::synthetic_actor_test_ext().execute_with(|| {
    System::set_block_number(1);
    assert_synthetic_actor_genesis();
    let initial_balance = 1_000u128.saturating_mul(crate::EXISTENTIAL_DEPOSIT);
    let measured_step = RuntimeStep {
      precondition: all_preconditions(transfer_matrix_predicates(predicate_count)),
      task: Task::Transfer {
        to: BOB,
        asset: AssetKind::Native,
        amount: AmountResolution::Fixed(1),
      },
      on_error: StepErrorPolicy::AbortCycle,
    };
    let steps = match phase {
      TransferMatrixPhase::FreshOpening => vec![measured_step],
      TransferMatrixPhase::Running => vec![
        make_step(Task::Transfer {
          to: BOB,
          asset: AssetKind::Native,
          amount: AmountResolution::Fixed(1),
        }),
        measured_step,
      ],
    };
    let actor_id = create_system(
      ALICE,
      manual_schedule(),
      None,
      BoundedVec::try_from(steps).expect("matrix Contract fits"),
    );
    fund_native(actor_id, initial_balance);
    assert_ok!(Actors::manual_trigger(RuntimeOrigin::root(), actor_id));

    let final_block = match phase {
      TransferMatrixPhase::FreshOpening => 2,
      TransferMatrixPhase::Running => 3,
    };
    let mut measured = None;
    for block in 2..=final_block {
      System::set_block_number(block);
      System::reset_events();
      System::set_block_consumed_resources(Weight::zero(), 0);
      set_consensus_timestamp(
        u64::from(block).saturating_mul(primitives::ecosystem::params::ACTOR_CADENCE_TICK_MILLIS),
      );
      assert_eq!(Actors::on_initialize(block), Weight::zero());
      ensure_current_resource_state();
      Actors::on_idle(block, Weight::MAX);
      let telemetry = Actors::finalized_block_resource_telemetry()
        .filter(|snapshot| snapshot.block_number() == block)
        .expect("matrix block finalizes resource telemetry");
      assert!(!telemetry.optional_actor_work_halted());
      let summaries = System::events()
        .iter()
        .filter(|record| {
          matches!(
            record.event,
            RuntimeEvent::Actors(Event::CycleSummary { actor_id: id, .. }) if id == actor_id
          )
        })
        .count();
      if block == final_block {
        assert_eq!(summaries, 1, "measured Step completes one Cycle");
        let usage = telemetry.usage();
        measured = Some((usage.actor_control_used(), usage.actor_effect_used()));
      } else {
        assert_eq!(
          Actors::actor_hot(actor_id)
            .expect("matrix Actor stays active")
            .cycle_state,
          pallet_deos_actors::CycleState::Running,
          "first Step preserves Running continuation"
        );
      }
      Actors::on_finalize(block);
    }
    measured.expect("matrix measured block exists")
  })
}

#[test]
fn cadenced_complete_path_isolates_reactive_control_delta() {
  super::common::synthetic_actor_test_ext().execute_with(|| {
    System::set_block_number(1);
    assert_synthetic_actor_genesis();
    let contract_steps = transfer_contract_steps(BOB, AssetKind::Native, 1);
    let actor_id = create_system(
      ALICE,
      RuntimeSchedule {
        trigger: Trigger::cadenced(1),
        cooldown_blocks: 0,
      },
      None,
      contract_steps,
    );
    fund_native(
      actor_id,
      1_000u128.saturating_mul(crate::EXISTENTIAL_DEPOSIT),
    );
    let mut measured = Vec::new();
    let mut block_usage = Vec::new();
    for block in 2..=100 {
      System::set_block_number(block);
      System::reset_events();
      System::set_block_consumed_resources(Weight::zero(), 0);
      set_consensus_timestamp(
        u64::from(block).saturating_mul(primitives::ecosystem::params::ACTOR_CADENCE_TICK_MILLIS),
      );
      assert_eq!(Actors::on_initialize(block), Weight::zero());
      ensure_current_resource_state();
      Actors::on_idle(block, Weight::MAX);
      let telemetry = Actors::finalized_block_resource_telemetry()
        .filter(|snapshot| snapshot.block_number() == block)
        .expect("Cadenced matrix block finalizes resource telemetry");
      assert!(!telemetry.optional_actor_work_halted());
      let summary = actor_events().into_iter().find_map(|event| match event {
        Event::CycleSummary {
          actor_id: id,
          outcomes,
          ..
        } if id == actor_id => Some(outcomes),
        _ => None,
      });
      let usage = telemetry.usage();
      let completed = summary.is_some();
      if let Some(summary) = summary {
        assert_eq!(summary.executed_steps, 1);
        assert_eq!(summary.failed_steps, 0);
        measured.push((block, usage.actor_control_used(), usage.actor_effect_used()));
      }
      block_usage.push((
        block,
        completed,
        usage.actor_control_used(),
        usage.actor_effect_used(),
      ));
      Actors::on_finalize(block);
      if measured.len() == 2 {
        break;
      }
    }
    assert_eq!(measured.len(), 2, "two Cadenced Cycles must materialize");
    assert_ok!(Actors::pause_actor(RuntimeOrigin::root(), actor_id));
    let mut paused_controls = Vec::new();
    for empty_block in 6..=12 {
      System::set_block_number(empty_block);
      System::reset_events();
      System::set_block_consumed_resources(Weight::zero(), 0);
      set_consensus_timestamp(
        u64::from(empty_block)
          .saturating_mul(primitives::ecosystem::params::ACTOR_CADENCE_TICK_MILLIS),
      );
      assert_eq!(Actors::on_initialize(empty_block), Weight::zero());
      ensure_current_resource_state();
      Actors::on_idle(empty_block, Weight::MAX);
      let empty_telemetry = Actors::finalized_block_resource_telemetry()
        .filter(|snapshot| snapshot.block_number() == empty_block)
        .expect("paused block finalizes resource telemetry");
      let empty_usage = empty_telemetry.usage();
      assert_eq!(empty_usage.actor_effect_used(), Weight::zero());
      paused_controls.push((empty_block, empty_usage.actor_control_used()));
      Actors::on_finalize(empty_block);
    }
    let empty_control = paused_controls
      .last()
      .map(|(_, control)| *control)
      .expect("paused baseline exists");
    let completion_control = unpredicated_passive_opening_block_control();
    assert_eq!(
      block_usage,
      vec![
        (2, false, Weight::from_parts(8_749_205_000, 132_295), Weight::zero()),
        (
          3,
          true,
          completion_control,
          Weight::from_parts(1_463_533_000, 6_196),
        ),
        (4, false, Weight::from_parts(8_749_205_000, 132_295), Weight::zero()),
        (
          5,
          true,
          completion_control,
          Weight::from_parts(1_463_533_000, 6_196),
        ),
      ]
    );
    assert_eq!(empty_control, Weight::from_parts(1_771_689_000, 24_590));
    type W = crate::weights::pallet_deos_actors::SubstrateWeight<Runtime>;
    let at_time = <W as WeightInfo>::at_time_trigger_occurrence();
    let cadenced = <W as WeightInfo>::cadenced_trigger_occurrence();
    let occurrence = Weight::from_parts(
      at_time.ref_time().max(cadenced.ref_time()),
      at_time.proof_size().max(cadenced.proof_size()),
    );
    let first_materialization_increment = block_usage[0].2.saturating_sub(empty_control);
    assert_eq!(occurrence, Weight::from_parts(6_977_516_000, 107_705));
    assert_eq!(
      first_materialization_increment, occurrence,
      "first due Cadenced occurrence adds only its canonical temporal owner above the stable baseline"
    );
    let recurring_materialization_increment = block_usage[2].2.saturating_sub(empty_control);
    let recurring_baseline_delta = recurring_materialization_increment
      .checked_sub(&occurrence)
      .expect("recurring materialization contains the Cadenced occurrence owner");
    assert_eq!(recurring_baseline_delta, Weight::zero(), "Prepass detection precedes Service; the previous ring member adds no recurring discovery delta");
    assert_eq!(
      paused_controls[paused_controls.len() - 2].1,
      empty_control,
      "paused cleanup must converge to a stable empty baseline"
    );
    for (block, completed, control, effect) in &block_usage {
      println!(
        "ACTOR_CADENCED_BLOCK_V1 block={block} completed={completed} control_ref_time={} control_proof_size={} incremental_control_ref_time={} incremental_control_proof_size={} effect_ref_time={} effect_proof_size={}",
        control.ref_time(),
        control.proof_size(),
        control.saturating_sub(empty_control).ref_time(),
        control.saturating_sub(empty_control).proof_size(),
        effect.ref_time(),
        effect.proof_size(),
      );
    }
    println!(
      "ACTOR_CADENCED_OWNER_V1 occurrence_ref_time={} occurrence_proof_size={} first_increment_ref_time={} first_increment_proof_size={} recurring_baseline_delta_ref_time={} recurring_baseline_delta_proof_size={}",
      occurrence.ref_time(),
      occurrence.proof_size(),
      first_materialization_increment.ref_time(),
      first_materialization_increment.proof_size(),
      recurring_baseline_delta.ref_time(),
      recurring_baseline_delta.proof_size(),
    );
    for (block, control) in paused_controls {
      println!(
        "ACTOR_CADENCED_EMPTY_V1 block={block} control_ref_time={} control_proof_size={}",
        control.ref_time(),
        control.proof_size(),
      );
    }
    let (manual_control, transfer_effect) =
      measure_transfer_matrix_cell(TransferMatrixPhase::FreshOpening, 0);
    for (index, (block, control, effect)) in measured.into_iter().enumerate() {
      assert_eq!(effect, transfer_effect);
      assert!(manual_control.all_lte(control));
      let delta = control
        .checked_sub(&manual_control)
        .expect("Cadenced control contains Manual complete-path control");
      println!(
        "ACTOR_CADENCED_DELTA_V1 cycle={} block={block} control_ref_time={} control_proof_size={} delta_ref_time={} delta_proof_size={}",
        index + 1,
        control.ref_time(),
        control.proof_size(),
        delta.ref_time(),
        delta.proof_size(),
      );
    }
  });
}

fn measure_manual_control_branch(close_after_productive_cycle: bool) -> (Weight, Weight) {
  super::common::synthetic_actor_test_ext().execute_with(|| {
    System::set_block_number(1);
    assert_synthetic_actor_genesis();
    let steps = if close_after_productive_cycle {
      transfer_contract_steps(BOB, AssetKind::Native, 1)
    } else {
      RuntimeContractSteps::default()
    };
    let actor_id = Actors::next_actor_id();
    let schedule = manual_schedule();
    let contract = ActorContract {
      trigger: schedule.trigger,
      cooldown_blocks: schedule.cooldown_blocks,
      window: None,
      steps,
      on_unfunded: pallet_deos_actors::OnUnfunded::Close,
      close_when: if close_after_productive_cycle {
        Some(crate::tests::common::close_when_action_and_normal_cycle())
      } else {
        None
      },
      parked_balance_activation: None,
      funding: FundingSourcePolicy::RuntimePolicy,
      auto_close_at_cycle_nonce: None,
    };
    assert_ok!(Actors::create_system_actor(
      RuntimeOrigin::root(),
      ALICE,
      Mutability::Mutable,
      Some(contract),
    ));
    age_fixture_control_clock(actor_id);
    if close_after_productive_cycle {
      fund_native(
        actor_id,
        1_000u128.saturating_mul(crate::EXISTENTIAL_DEPOSIT),
      );
    }
    assert_ok!(Actors::manual_trigger(RuntimeOrigin::root(), actor_id));
    let block = 2;
    System::set_block_number(block);
    System::reset_events();
    System::set_block_consumed_resources(Weight::zero(), 0);
    set_consensus_timestamp(
      u64::from(block).saturating_mul(primitives::ecosystem::params::ACTOR_CADENCE_TICK_MILLIS),
    );
    assert_eq!(Actors::on_initialize(block), Weight::zero());
    ensure_current_resource_state();
    Actors::on_idle(block, Weight::MAX);
    let telemetry = Actors::finalized_block_resource_telemetry()
      .filter(|snapshot| snapshot.block_number() == block)
      .expect("control branch finalizes resource telemetry");
    assert!(!telemetry.optional_actor_work_halted());
    if close_after_productive_cycle {
      assert!(Actors::active_actor_state(actor_id).is_none());
      assert!(has_actor_event(|event| matches!(
        event,
        Event::ActorClosed {
          actor_id: id,
          reason: CloseReason::BehaviorPolicySatisfied,
        } if *id == actor_id
      )));
    } else {
      assert!(Actors::active_actor_state(actor_id).is_some());
    }
    let usage = telemetry.usage();
    let measured = (usage.actor_control_used(), usage.actor_effect_used());
    Actors::on_finalize(block);
    measured
  })
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn signed_user_policy_contract_runs_a_committed_cycle() {
  // The public signed admission path for a policy-bearing User Contract: creation through the
  // extrinsic, then one cycle whose committed transfer is metered by the policy-aware owners.
  super::common::synthetic_actor_test_ext().execute_with(|| {
    System::set_block_number(1);
    assert_synthetic_actor_genesis();
    assert_ok!(Actors::set_user_creation_enabled(
      RuntimeOrigin::root(),
      true
    ));
    let steps = transfer_contract_steps(BOB, AssetKind::Native, 1);
    prefund_active_user_creation(&ALICE, &steps);
    let actor_id = Actors::next_actor_id();
    let schedule = manual_schedule();
    let mut contract = user_active_contract(schedule, None, steps).expect("active User Contract");
    contract.close_when = Some(crate::tests::common::close_when_action_and_normal_cycle());
    assert_ok!(Actors::create_user_actor(
      RuntimeOrigin::signed(ALICE),
      Mutability::Mutable,
      Some(contract),
    ));
    age_fixture_control_clock(actor_id);
    fund_native(
      actor_id,
      1_000u128.saturating_mul(crate::EXISTENTIAL_DEPOSIT),
    );
    assert_ok!(Actors::manual_trigger(
      RuntimeOrigin::signed(ALICE),
      actor_id
    ));
    let block = 2;
    System::set_block_number(block);
    System::reset_events();
    System::set_block_consumed_resources(Weight::zero(), 0);
    set_consensus_timestamp(
      u64::from(block).saturating_mul(primitives::ecosystem::params::ACTOR_CADENCE_TICK_MILLIS),
    );
    assert_eq!(Actors::on_initialize(block), Weight::zero());
    ensure_current_resource_state();
    Actors::on_idle(block, Weight::MAX);
    let telemetry = Actors::finalized_block_resource_telemetry()
      .filter(|snapshot| snapshot.block_number() == block)
      .expect("signed User policy branch finalizes resource telemetry");
    let usage = telemetry.usage();
    assert!(
      usage.actor_effect_used().ref_time() > 0,
      "the committed transfer is metered"
    );
    // One committed Action plus one clean Cycle satisfies the authored conjunction, so the same
    // block closes the Actor through the policy rather than leaving it active.
    assert!(Actors::active_actor_state(actor_id).is_none());
    assert!(has_actor_event(|event| matches!(
      event,
      Event::ActorClosed { actor_id: id, reason }
        if *id == actor_id && *reason == pallet_deos_actors::CloseReason::BehaviorPolicySatisfied
    )));
    Actors::on_finalize(block);
  });
}

#[test]
fn policy_zero_step_cycle_runs_with_measured_zero_step_owners() {
  // A policy-bearing Contract with no authored Step is the case the measured zero-Step owners
  // exist for: without them the runtime refused this cycle before any control work.
  super::common::synthetic_actor_test_ext().execute_with(|| {
    System::set_block_number(1);
    assert_synthetic_actor_genesis();
    let actor_id = Actors::next_actor_id();
    let schedule = manual_schedule();
    let contract = ActorContract {
      trigger: schedule.trigger,
      cooldown_blocks: schedule.cooldown_blocks,
      window: None,
      steps: RuntimeContractSteps::default(),
      on_unfunded: pallet_deos_actors::OnUnfunded::Close,
      close_when: Some(crate::tests::common::close_when_action_and_normal_cycle()),
      parked_balance_activation: None,
      funding: FundingSourcePolicy::RuntimePolicy,
      auto_close_at_cycle_nonce: None,
    };
    assert_ok!(Actors::create_system_actor(
      RuntimeOrigin::root(),
      ALICE,
      Mutability::Mutable,
      Some(contract),
    ));
    age_fixture_control_clock(actor_id);
    assert_ok!(Actors::manual_trigger(RuntimeOrigin::root(), actor_id));
    let block = 2;
    System::set_block_number(block);
    System::reset_events();
    System::set_block_consumed_resources(Weight::zero(), 0);
    set_consensus_timestamp(
      u64::from(block).saturating_mul(primitives::ecosystem::params::ACTOR_CADENCE_TICK_MILLIS),
    );
    assert_eq!(Actors::on_initialize(block), Weight::zero());
    ensure_current_resource_state();
    Actors::on_idle(block, Weight::MAX);
    let telemetry = Actors::finalized_block_resource_telemetry()
      .filter(|snapshot| snapshot.block_number() == block)
      .expect("policy zero-Step branch finalizes resource telemetry");
    let usage = telemetry.usage();
    assert!(usage.actor_control_used().ref_time() > 0);
    assert_eq!(usage.actor_effect_used(), Weight::zero());
    assert!(Actors::active_actor_state(actor_id).is_some());
    Actors::on_finalize(block);
  });
}

#[test]
fn zero_step_and_productive_cleanup_complete_path_matrix_is_exact() {
  let zero_step = measure_manual_control_branch(false);
  let productive_cleanup = measure_manual_control_branch(true);
  // Measured zero-Step control for the manual schedule on this runtime: the complete
  // Opening/completion control cycle with no authored Step and no policy state.
  assert_eq!(
    zero_step,
    (Weight::from_parts(3_811_182_000, 50_963), Weight::zero())
  );
  // Close retains the admitted Step maximum (including one current invocation receipt) plus
  // lifecycle cleanup. This charge is not physical evidence of measured destruction.
  assert_eq!(
    productive_cleanup,
    (
      Weight::from_parts(13_401_696_000, 152_988),
      Weight::from_parts(1_463_533_000, 6_196),
    )
  );
  println!(
    "ACTOR_CONTROL_BRANCH_V1 branch=ZeroStep control_ref_time={} control_proof_size={} effect_ref_time={} effect_proof_size={}",
    zero_step.0.ref_time(),
    zero_step.0.proof_size(),
    zero_step.1.ref_time(),
    zero_step.1.proof_size(),
  );
  println!(
    "ACTOR_CONTROL_BRANCH_V1 branch=ProductiveCleanup control_ref_time={} control_proof_size={} effect_ref_time={} effect_proof_size={}",
    productive_cleanup.0.ref_time(),
    productive_cleanup.0.proof_size(),
    productive_cleanup.1.ref_time(),
    productive_cleanup.1.proof_size(),
  );
}

#[test]
fn cleanup_reservation_reduces_canonical_proof_capacity() {
  let steps = transfer_contract_steps(BOB, AssetKind::Native, 1);
  let (attempt_control, _) = one_step_fifo_attempt_maxima(&steps);
  let cleanup = Actors::close_dispatch_weight_upper();
  let without_cleanup = attempt_control
    .checked_sub(&cleanup)
    .expect("cleanup is part of canonical attempt reservation");
  assert!(cleanup.all_lte(attempt_control));

  let available_proof = BlockResourceBudgetValue::get()
    .limits()
    .actor_control()
    .proof_size();
  let with_cleanup_capacity = available_proof / attempt_control.proof_size();
  let without_cleanup_capacity = available_proof / without_cleanup.proof_size();
  assert!(with_cleanup_capacity > 0);
  assert!(without_cleanup_capacity > with_cleanup_capacity);
}

#[test]
fn one_step_admission_envelope_identifies_control_fragmentation_owner() {
  let receipt =
    crate::weights::pallet_deos_actors::SubstrateWeight::<Runtime>::action_invocation_receipt();
  let collection = crate::weights::pallet_deos_actors::SubstrateWeight::<Runtime>::fee_collection();
  let transfer_steps = transfer_contract_steps(BOB, AssetKind::Native, 1);
  let stop_steps =
    BoundedVec::try_from(vec![make_step(Task::StopCycle)]).expect("one control Step fits");
  let (fifo_attempt_control, transfer_effect) = one_step_fifo_attempt_maxima(&transfer_steps);
  let (stop_fifo_attempt_control, stop_effect) = one_step_fifo_attempt_maxima(&stop_steps);
  assert_eq!(
    fifo_attempt_control,
    stop_fifo_attempt_control
      .saturating_add(collection)
      .saturating_add(receipt)
  );
  let lifecycle_control =
    Actors::contract_steps_admission_weight_upper(ActorType::System, &transfer_steps)
      .checked_sub(&transfer_effect)
      .expect("lifecycle envelope contains the effect envelope");
  assert_ne!(transfer_effect, Weight::zero());
  assert_eq!(stop_effect, Weight::zero());
  let control_limit = BlockResourceBudgetValue::get().limits().actor_control();
  let admitted_per_block = (control_limit.ref_time() / fifo_attempt_control.ref_time())
    .min(control_limit.proof_size() / fifo_attempt_control.proof_size());
  assert_eq!(fifo_attempt_control, lifecycle_control);
  assert!(Actors::scheduler_complete_outer_weight_upper().all_lte(lifecycle_control));
  assert!(admitted_per_block > 0);
  assert!(
    fifo_attempt_control
      .saturating_mul(admitted_per_block)
      .all_lte(control_limit)
  );
  assert!(
    fifo_attempt_control
      .saturating_mul(admitted_per_block + 1)
      .any_gt(control_limit)
  );
  println!(
    "ACTOR_ADMISSION_ENVELOPE_V1 fifo_attempt_control_ref_time={} fifo_attempt_control_proof_size={} lifecycle_control_ref_time={} lifecycle_control_proof_size={} transfer_effect_ref_time={} transfer_effect_proof_size={} admitted_per_block={admitted_per_block}",
    fifo_attempt_control.ref_time(),
    fifo_attempt_control.proof_size(),
    lifecycle_control.ref_time(),
    lifecycle_control.proof_size(),
    transfer_effect.ref_time(),
    transfer_effect.proof_size(),
  );
}

#[test]
fn transfer_complete_path_matrix_uses_canonical_service_envelope() {
  let mut cells = Vec::new();
  for phase in [
    TransferMatrixPhase::FreshOpening,
    TransferMatrixPhase::Running,
  ] {
    for predicate_count in [0, 2, 4] {
      let (control, effect) = measure_transfer_matrix_cell(phase, predicate_count);
      assert_ne!(control, Weight::zero());
      assert!(control.all_lte(BlockResourceBudgetValue::get().limits().actor_control()));
      assert!(effect.all_lte(BlockResourceBudgetValue::get().limits().actor_base_turn()));
      cells.push((phase, predicate_count, control, effect));
    }
  }
  for (phase, predicates, control, effect) in &cells {
    assert_eq!(*effect, Weight::from_parts(1_463_533_000, 6_196));
    println!(
      "ACTOR_TRANSFER_MATRIX_V1 phase={phase:?} predicates={predicates} control_ref_time={} control_proof_size={} effect_ref_time={} effect_proof_size={}",
      control.ref_time(),
      control.proof_size(),
      effect.ref_time(),
      effect.proof_size(),
    );
  }
  let canonical_control = cells[0].2;
  assert_eq!(
    canonical_control,
    unpredicated_passive_opening_block_control()
  );
  for phase_cells in cells.chunks_exact(3) {
    assert_eq!(
      phase_cells.iter().map(|cell| cell.1).collect::<Vec<_>>(),
      vec![0, 2, 4]
    );
    // Predicate-bearing Opening uses composed owners; the zero-predicate header profile is distinct.
    let comparable = match phase_cells[0].0 {
      TransferMatrixPhase::FreshOpening => &phase_cells[1..],
      TransferMatrixPhase::Running => phase_cells,
    };
    assert!(
      comparable
        .windows(2)
        .all(|pair| pair[0].2.all_lte(pair[1].2) && pair[0].2 != pair[1].2),
      "current predicate work must remain visible within the same actual Control owner"
    );
  }
}

#[test]
fn running_middle_complete_path_is_exact() {
  super::common::synthetic_actor_test_ext().execute_with(|| {
    System::set_block_number(1);
    assert_synthetic_actor_genesis();
    let step = make_step(Task::Transfer {
      to: BOB,
      asset: AssetKind::Native,
      amount: AmountResolution::Fixed(1),
    });
    let actor_id = create_system(
      ALICE,
      manual_schedule(),
      None,
      BoundedVec::try_from(vec![step.clone(), step.clone(), step])
        .expect("three-Step Contract fits"),
    );
    fund_native(
      actor_id,
      1_000u128.saturating_mul(crate::EXISTENTIAL_DEPOSIT),
    );
    assert_ok!(Actors::manual_trigger(RuntimeOrigin::root(), actor_id));

    let mut middle = None;
    for block in 2..=4 {
      System::set_block_number(block);
      System::reset_events();
      System::set_block_consumed_resources(Weight::zero(), 0);
      set_consensus_timestamp(
        u64::from(block).saturating_mul(primitives::ecosystem::params::ACTOR_CADENCE_TICK_MILLIS),
      );
      assert_eq!(Actors::on_initialize(block), Weight::zero());
      ensure_current_resource_state();
      Actors::on_idle(block, Weight::MAX);
      let telemetry = Actors::finalized_block_resource_telemetry()
        .filter(|snapshot| snapshot.block_number() == block)
        .expect("middle-Running block finalizes telemetry");
      assert!(!telemetry.optional_actor_work_halted());
      if block == 3 {
        let run = Actors::actor_run_state(actor_id).expect("middle Step preserves RunState");
        assert_eq!(run.cursor, 2);
        assert!(!has_actor_event(|event| matches!(
          event,
          Event::CycleSummary { actor_id: id, .. } if *id == actor_id
        )));
        let usage = telemetry.usage();
        middle = Some((usage.actor_control_used(), usage.actor_effect_used()));
      }
      Actors::on_finalize(block);
    }
    let measured = middle.expect("middle Running measurement exists");
    // The exact Control charge includes one current invocation receipt for the transfer.
    assert_eq!(
      measured,
      (
        Weight::from_parts(4_752_304_832, 56_402),
        Weight::from_parts(1_463_533_000, 6_196),
      )
    );
    println!(
      "ACTOR_RUNNING_MIDDLE_V1 control_ref_time={} control_proof_size={} effect_ref_time={} effect_proof_size={}",
      measured.0.ref_time(),
      measured.0.proof_size(),
      measured.1.ref_time(),
      measured.1.proof_size(),
    );
  });
}

fn measure_swapout_success_cell(predicate_count: u32) -> (Weight, Weight) {
  seeded_synthetic_actor_test_ext().execute_with(|| {
    System::set_block_number(1);
    assert_synthetic_actor_genesis();
    assert_ok!(super::common::setup_deos_router_infrastructure());
    System::set_block_number(2);
    System::reset_events();
    System::set_block_consumed_resources(Weight::zero(), 0);
    set_consensus_timestamp(
      2u64.saturating_mul(primitives::ecosystem::params::ACTOR_CADENCE_TICK_MILLIS),
    );
    assert_eq!(Actors::on_initialize(2), Weight::zero());
    ensure_current_resource_state();
    Actors::on_idle(2, Weight::MAX);
    Actors::on_finalize(2);
    let initial_balance = 100_000_000_000_000u128;
    let step = RuntimeStep {
      precondition: all_preconditions(transfer_matrix_predicates(predicate_count)),
      task: Task::SwapOut {
        asset_out: AssetKind::Local(ASSET_A),
        amount_out: AmountResolution::Fixed(crate::EXISTENTIAL_DEPOSIT),
        asset_in: AssetKind::Native,
        input_limit: InputLimit::Absolute(initial_balance),
        slippage_tolerance: Perbill::zero(),
      },
      on_error: StepErrorPolicy::AbortCycle,
    };
    let actor_id = create_system(
      ALICE,
      manual_schedule(),
      None,
      BoundedVec::try_from(vec![step]).expect("one SwapOut Step fits"),
    );
    fund_native(actor_id, initial_balance);
    assert_ok!(Actors::manual_trigger(RuntimeOrigin::root(), actor_id));

    let block = 3;
    System::set_block_number(block);
    System::reset_events();
    System::set_block_consumed_resources(Weight::zero(), 0);
    set_consensus_timestamp(
      u64::from(block).saturating_mul(primitives::ecosystem::params::ACTOR_CADENCE_TICK_MILLIS),
    );
    assert_eq!(Actors::on_initialize(block), Weight::zero());
    ensure_current_resource_state();
    Actors::on_idle(block, Weight::MAX);
    let telemetry = Actors::finalized_block_resource_telemetry()
      .filter(|snapshot| snapshot.block_number() == block)
      .expect("SwapOut matrix block finalizes resource telemetry");
    assert!(!telemetry.optional_actor_work_halted());
    assert!(has_actor_event(|event| matches!(
      event,
      Event::SwapExecuted { actor_id: id, .. } if *id == actor_id
    )));
    let summary = actor_events()
      .into_iter()
      .find_map(|event| match event {
        Event::CycleSummary {
          actor_id: id,
          outcomes,
          ..
        } if id == actor_id => Some(outcomes),
        _ => None,
      })
      .expect("SwapOut Cycle summary exists");
    assert_eq!(summary.executed_steps, 1);
    assert_eq!(summary.failed_steps, 0);
    let usage = telemetry.usage();
    let measured = (usage.actor_control_used(), usage.actor_effect_used());
    Actors::on_finalize(block);
    measured
  })
}

#[test]
fn swapout_success_complete_path_matrix_uses_canonical_service_envelope() {
  let mut cells = Vec::new();
  for predicate_count in [0, 2, 4] {
    let (control, effect) = measure_swapout_success_cell(predicate_count);
    assert_ne!(control, Weight::zero());
    assert_ne!(effect, Weight::zero());
    assert!(control.all_lte(BlockResourceBudgetValue::get().limits().actor_control()));
    assert!(effect.all_lte(BlockResourceBudgetValue::get().limits().actor_base_turn()));
    cells.push((predicate_count, control, effect));
  }
  assert_eq!(cells[0].1, unpredicated_passive_opening_block_control());
  // Zero predicates select a complete header profile, not the composed predicate-bearing owner.
  assert!(
    cells[1..]
      .windows(2)
      .all(|pair| pair[0].1.all_lte(pair[1].1) && pair[0].1 != pair[1].1)
  );
  for (predicates, control, effect) in cells {
    // Echo of the generated swap-out effect owner, pinned against silent regeneration.
    assert_eq!(effect, Weight::from_parts(3_423_784_000, 19_253));
    println!(
      "ACTOR_SWAPOUT_MATRIX_V1 outcome=Success predicates={predicates} control_ref_time={} control_proof_size={} effect_ref_time={} effect_proof_size={}",
      control.ref_time(),
      control.proof_size(),
      effect.ref_time(),
      effect.proof_size(),
    );
  }
}

#[cfg(feature = "benchmark-authority-scaffolding")]
fn measure_swapout_retry_cell(
  predicate_count: u32,
  withdraw_before_retry: bool,
  actor_type: ActorType,
) -> ([(Weight, Weight); 2], BTreeSet<Vec<u8>>, usize) {
  let mut ext = seeded_synthetic_actor_test_ext();
  let actor_id = ext.execute_with(|| {
    System::set_block_number(1);
    assert_synthetic_actor_genesis();
    assert_ok!(super::common::setup_deos_router_infrastructure());
    System::set_block_number(2);
    System::reset_events();
    System::set_block_consumed_resources(Weight::zero(), 0);
    set_consensus_timestamp(
      2u64.saturating_mul(primitives::ecosystem::params::ACTOR_CADENCE_TICK_MILLIS),
    );
    assert_eq!(Actors::on_initialize(2), Weight::zero());
    ensure_current_resource_state();
    Actors::on_idle(2, Weight::MAX);
    Actors::on_finalize(2);

    let step = RuntimeStep {
      precondition: all_preconditions(transfer_matrix_predicates(predicate_count)),
      task: Task::SwapOut {
        asset_out: AssetKind::Local(ASSET_A),
        amount_out: AmountResolution::Fixed(crate::EXISTENTIAL_DEPOSIT),
        asset_in: AssetKind::Native,
        input_limit: InputLimit::Absolute(1),
        slippage_tolerance: Perbill::zero(),
      },
      on_error: StepErrorPolicy::RetryLater { max_attempts: 3 },
    };
    let actor_id = Actors::next_actor_id();
    let steps = BoundedVec::try_from(vec![step]).expect("one retrying SwapOut Step fits");
    match actor_type {
      ActorType::System => {
        assert_ok!(Actors::create_system_actor(
          RuntimeOrigin::root(),
          ALICE,
          Mutability::Mutable,
          system_active_contract(manual_schedule(), None, steps),
        ));
      }
      ActorType::User => {
        prefund_active_user_creation(&ALICE, &steps);
        assert_ok!(Actors::create_user_actor(
          RuntimeOrigin::signed(ALICE),
          Mutability::Mutable,
          user_active_contract(manual_schedule(), None, steps),
        ));
      }
    }
    fund_native(actor_id, 100_000_000_000_000);
    let origin = match actor_type {
      ActorType::System => RuntimeOrigin::root(),
      ActorType::User => RuntimeOrigin::signed(ALICE),
    };
    assert_ok!(Actors::manual_trigger(origin, actor_id));
    actor_id
  });
  let mut measured = [(Weight::zero(), Weight::zero()); 2];
  let mut retry_keys = BTreeSet::new();
  let mut retry_proof_bytes = 0;
  for block in 3..=4 {
    let funding_unavailable = block == 4 && withdraw_before_retry;
    let fee_sink = <Runtime as pallet_deos_actors::Config>::FeeSink::get();
    let (prior_run, custody_before, sink_before) = ext.execute_with(|| {
      let prior_run = Actors::actor_run_state(actor_id);
      if funding_unavailable {
        let sovereign = actor_account(actor_id);
        let retained = match actor_type {
          ActorType::System => crate::EXISTENTIAL_DEPOSIT,
          ActorType::User => {
            <Runtime as pallet_deos_actors::Config>::MinUserBalance::get()
              + Actors::actor_cost_quote(actor_id)
                .expect("active retry quote")
                .maximum_next_action_fee
                .maximum_effect_fee
          }
        };
        let amount = TmctolAssetOps::balance(&sovereign, AssetKind::Native) - retained;
        assert_ok!(<Balances as Currency<AccountId>>::transfer(
          &sovereign,
          &BOB,
          amount,
          ExistenceRequirement::KeepAlive,
        ));
        assert_eq!(
          TmctolAssetOps::balance(&sovereign, AssetKind::Native),
          retained
        );
      }
      let custody_before =
        <Balances as Currency<AccountId>>::total_balance(&actor_account(actor_id));
      let sink_before = <Balances as Currency<AccountId>>::total_balance(&fee_sink);
      System::set_block_number(block);
      System::reset_events();
      System::set_block_consumed_resources(Weight::zero(), 0);
      set_consensus_timestamp(
        u64::from(block).saturating_mul(primitives::ecosystem::params::ACTOR_CADENCE_TICK_MILLIS),
      );
      (prior_run, custody_before, sink_before)
    });
    ext
      .commit_all()
      .expect("commit prepared block before recording Actor hooks");
    let recorder =
      polkadot_sdk::sp_trie::recorder::Recorder::<polkadot_sdk::sp_core::Blake2Hasher>::default();
    ext.execute_with_recorder(recorder.clone(), || {
      assert_eq!(Actors::on_initialize(block), Weight::zero());
      ensure_current_resource_state();
      Actors::on_idle(block, Weight::MAX);
    });
    if block == 4 {
      retry_keys = recorder
        .recorded_keys()
        .values()
        .flat_map(|keys| keys.keys().map(|key| key.as_ref().to_vec()))
        .collect();
      retry_proof_bytes = recorder.drain_storage_proof().encoded_size();
      assert!(
        retry_keys
          .contains(&pallet_deos_actors::ActorContractHeads::<Runtime>::hashed_key_for(actor_id))
      );
      assert!(
        retry_keys
          .contains(&pallet_deos_actors::ActorRunStateStore::<Runtime>::hashed_key_for(actor_id))
      );
    }
    ext.execute_with(|| {
      let telemetry = Actors::finalized_block_resource_telemetry()
        .filter(|snapshot| snapshot.block_number() == block)
        .expect("retry matrix block finalizes resource telemetry");
      assert!(!telemetry.optional_actor_work_halted());
      let continuation = Actors::actor_run_state(actor_id).expect("Temporary failure suspends");
      assert_eq!(continuation.cursor, 0);
      assert_eq!(continuation.unsuccessful_attempts_at_cursor, block - 2);
      if let Some(prior) = prior_run {
        assert_eq!(continuation.cycle_nonce, prior.cycle_nonce);
        assert_eq!(continuation.contract_authority, prior.contract_authority);
      }
      if actor_type == ActorType::System || block == 4 {
        let fee = if actor_type == ActorType::User && !funding_unavailable {
          <Runtime as pallet_deos_actors::Config>::WeightToFee::weight_to_fee(
            &telemetry.usage().actor_effect_used(),
          )
        } else {
          0
        };
        if actor_type == ActorType::User && !funding_unavailable {
          assert!(fee > 0);
          assert!(has_actor_event(|event| matches!(event,
            Event::ActionFeeCharged { actor_id: id, fee: charged, .. }
              if *id == actor_id && *charged == fee
          )));
        }
        assert_eq!(
          <Balances as Currency<AccountId>>::total_balance(&actor_account(actor_id)),
          custody_before - fee
        );
        assert_eq!(
          <Balances as Currency<AccountId>>::total_balance(&fee_sink),
          sink_before + fee
        );
      }
      let reason = if funding_unavailable {
        pallet_deos_actors::SuspensionReason::FundingUnavailable
      } else {
        pallet_deos_actors::SuspensionReason::Temporary
      };
      assert!(has_actor_event(|event| matches!(
        event,
        Event::CycleSuspended {
          actor_id: id,
          reason: actual_reason,
          ..
        } if *id == actor_id && *actual_reason == reason
      )));
      assert_eq!(
        has_actor_event(|event| matches!(
          event, Event::StepFailed { actor_id: id, .. } if *id == actor_id
        )),
        !funding_unavailable
      );
      assert_eq!(
        has_actor_event(|event| matches!(
          event, Event::ActionFeeCharged { actor_id: id, .. } if *id == actor_id
        )),
        !funding_unavailable
      );
      let usage = telemetry.usage();
      measured[(block - 3) as usize] = (usage.actor_control_used(), usage.actor_effect_used());
      Actors::on_finalize(block);
    });
  }
  (measured, retry_keys, retry_proof_bytes)
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn swapout_temporary_failure_and_retry_matrix_uses_canonical_service_envelope() {
  use polkadot_sdk::pallet_asset_conversion::PoolLocator;
  let pool_id = <Runtime as polkadot_sdk::pallet_asset_conversion::Config>::PoolLocator::pool_id(
    &AssetKind::Native,
    &AssetKind::Local(ASSET_A),
  )
  .expect("reference pool has a deterministic identity");
  let pool_account =
    <Runtime as polkadot_sdk::pallet_asset_conversion::Config>::PoolLocator::pool_address(
      &AssetKind::Native,
      &AssetKind::Local(ASSET_A),
    )
    .expect("reference pool has a deterministic account");
  let feed = crate::configs::oracle_config::deos_router_pool_feed(
    AssetKind::Native,
    AssetKind::Local(ASSET_A),
  );
  let quote_keys = BTreeSet::from([
    polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&pool_account),
    polkadot_sdk::pallet_assets::Account::<Runtime>::hashed_key_for(ASSET_A, &pool_account),
    polkadot_sdk::pallet_asset_conversion::PoolFees::<Runtime>::hashed_key_for(pool_id),
    pallet_deos_router::RouterFee::<Runtime>::hashed_key().to_vec(),
    pallet_oracle::Feeds::<Runtime>::hashed_key_for(feed),
    pallet_oracle::Observations::<Runtime>::hashed_key_for(feed),
  ]);
  let mut fee_quote_keys = quote_keys.clone();
  fee_quote_keys.extend([
    polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(
      <Runtime as pallet_deos_actors::Config>::FeeSink::get(),
    ),
    polkadot_sdk::pallet_balances::TotalIssuance::<Runtime>::hashed_key().to_vec(),
  ]);
  let mut cells = Vec::new();
  for predicate_count in [0, 2, 4] {
    let ([first, resumed], invoked_keys, invoked_proof) =
      measure_swapout_retry_cell(predicate_count, false, ActorType::System);
    let ([unfunded_first, unfunded_retry], unfunded_keys, unfunded_proof) =
      measure_swapout_retry_cell(predicate_count, true, ActorType::System);
    assert_eq!(first, unfunded_first);
    assert_eq!(
      resumed.0, unfunded_retry.0,
      "the coupled Suspended-head envelope conservatively withholds a receipt refund"
    );
    assert_eq!(unfunded_retry.1, Weight::zero());
    assert_eq!(
      invoked_keys
        .difference(&unfunded_keys)
        .cloned()
        .collect::<BTreeSet<_>>(),
      quote_keys
    );
    assert!(unfunded_keys.difference(&invoked_keys).next().is_none());
    let ([user_first, user_retry], user_keys, user_proof) =
      measure_swapout_retry_cell(predicate_count, false, ActorType::User);
    let ([user_unfunded_first, user_unfunded_retry], user_unfunded_keys, user_unfunded_proof) =
      measure_swapout_retry_cell(predicate_count, true, ActorType::User);
    assert_eq!(user_first, user_unfunded_first);
    assert_eq!(
      user_retry.0,
      user_unfunded_retry
        .0
        .saturating_add(<Runtime as pallet_deos_actors::Config>::WeightInfo::fee_collection()),
      "actual User Control charges collection only when the Action is invoked"
    );
    assert_eq!(user_unfunded_retry.1, Weight::zero());
    assert_ne!(user_retry.1, Weight::zero());
    assert_eq!(
      user_keys
        .difference(&user_unfunded_keys)
        .cloned()
        .collect::<BTreeSet<_>>(),
      fee_quote_keys
    );
    assert!(user_unfunded_keys.difference(&user_keys).next().is_none());
    println!(
      "ACTOR_USER_RETRY_STORAGE_V1 predicates={predicate_count} invoked_keys={} unfunded_keys={} invoked_only={} unfunded_only={} invoked_proof_bytes={user_proof} unfunded_proof_bytes={user_unfunded_proof}",
      user_keys.len(),
      user_unfunded_keys.len(),
      user_keys.difference(&user_unfunded_keys).count(),
      user_unfunded_keys.difference(&user_keys).count()
    );
    println!(
      "ACTOR_RETRY_STORAGE_V1 predicates={predicate_count} invoked_keys={} unfunded_keys={} invoked_only={} unfunded_only={} invoked_proof_bytes={invoked_proof} unfunded_proof_bytes={unfunded_proof}",
      invoked_keys.len(),
      unfunded_keys.len(),
      invoked_keys.difference(&unfunded_keys).count(),
      unfunded_keys.difference(&invoked_keys).count()
    );
    for (outcome, (control, effect)) in [("Temporary", first), ("Retry", resumed)] {
      assert_ne!(control, Weight::zero());
      assert_ne!(effect, Weight::zero());
      assert!(control.all_lte(BlockResourceBudgetValue::get().limits().actor_control()));
      assert!(effect.all_lte(BlockResourceBudgetValue::get().limits().actor_base_turn()));
      cells.push((outcome, predicate_count, control, effect));
    }
  }
  for outcome in ["Temporary", "Retry"] {
    let controls = cells
      .iter()
      .filter(|cell| cell.0 == outcome)
      .map(|cell| cell.2)
      .collect::<Vec<_>>();
    assert!(
      controls
        .windows(2)
        .all(|pair| pair[0].all_lte(pair[1]) && pair[0] != pair[1]),
      "actual {outcome} Control includes the current predicate geometry"
    );
  }
  for (outcome, predicates, control, effect) in cells {
    // Echo of the generated swap-out effect owner, pinned against silent regeneration.
    assert_eq!(effect, Weight::from_parts(3_423_784_000, 19_253));
    println!(
      "ACTOR_SWAPOUT_MATRIX_V1 outcome={outcome} predicates={predicates} control_ref_time={} control_proof_size={} effect_ref_time={} effect_proof_size={}",
      control.ref_time(),
      control.proof_size(),
      effect.ref_time(),
      effect.proof_size(),
    );
  }
}

#[test]
fn asset_ops_exposes_total_owned_native_and_non_native_balances() {
  seeded_test_ext().execute_with(|| {
    const OWNED_ASSET: u32 = 901_004;
    let native_amount = crate::EXISTENTIAL_DEPOSIT.saturating_mul(1_000);
    let _ = <Balances as Currency<AccountId>>::deposit_creating(&CHARLIE, native_amount);
    let native_total = TmctolAssetOps::total_balance(&CHARLIE, AssetKind::Native);
    let native_available = TmctolAssetOps::balance(&CHARLIE, AssetKind::Native);
    assert_ok!(<Balances as ReservableCurrency<AccountId>>::reserve(
      &CHARLIE,
      crate::EXISTENTIAL_DEPOSIT,
    ));
    assert_eq!(
      TmctolAssetOps::total_balance(&CHARLIE, AssetKind::Native),
      native_total,
      "reserved native custody remains total-owned"
    );
    assert!(
      TmctolAssetOps::balance(&CHARLIE, AssetKind::Native) < native_available,
      "task-spendable native balance remains a separate surface"
    );

    assert_ok!(create_test_asset(OWNED_ASSET, &ALICE));
    assert_ok!(mint_tokens(OWNED_ASSET, &ALICE, &CHARLIE, 10_000));
    assert_eq!(
      TmctolAssetOps::total_balance(&CHARLIE, AssetKind::Local(OWNED_ASSET)),
      10_000,
      "the supported non-native host uses fungibles total ownership"
    );

    let local = AssetKind::Local(OWNED_ASSET);
    let local_minimum = TmctolAssetOps::minimum_balance(local);
    let local_threshold = local_minimum.checked_mul(100).expect("test floor fits");
    let watches = [
      certify_parked_balance_watch(
        AssetKind::Native,
        native_amount,
        TmctolAssetOps::minimum_balance(AssetKind::Native),
        native_total,
        0,
      )
      .expect("native watch certifies"),
      certify_parked_balance_watch(local, 1, local_minimum, 10_000, 0)
        .expect("non-native watch certifies"),
    ];
    assert_ok!(mint_tokens(OWNED_ASSET, &ALICE, &CHARLIE, local_threshold));
    assert_eq!(
      classify_parked_balance_plan(&watches, |asset| (
        TmctolAssetOps::minimum_balance(asset),
        TmctolAssetOps::total_balance(&CHARLIE, asset),
      )),
      Ok(ParkedBalanceQualification::Qualified),
      "one bounded snapshot composes native and non-native total-owned classification"
    );

    let native_source = 999_001;
    let local_source = 999_002;
    pallet_deos_actors::BalanceDependencySources::<Runtime>::insert(
      AssetKind::Native,
      native_source,
    );
    pallet_deos_actors::DependencySourceBalances::<Runtime>::insert(
      native_source,
      AssetKind::Native,
    );
    pallet_deos_actors::BalanceDependencySources::<Runtime>::insert(local, local_source);
    pallet_deos_actors::DependencySourceBalances::<Runtime>::insert(local_source, local);
    assert_ok!(TmctolAssetOps::mint(
      &CHARLIE,
      AssetKind::Native,
      crate::EXISTENTIAL_DEPOSIT,
    ));
    assert_ok!(TmctolAssetOps::mint(&CHARLIE, local, local_minimum));
    assert_eq!(
      pallet_deos_actors::DependencyRevisions::<Runtime>::get(native_source).revision,
      1,
      "native host mutation emits one causal revision"
    );
    assert_eq!(
      pallet_deos_actors::DependencyRevisions::<Runtime>::get(local_source).revision,
      1,
      "supported non-native host mutation emits one causal revision"
    );

    const SATURATED_ASSET: u32 = 901_005;
    let saturated = AssetKind::Local(SATURATED_ASSET);
    let saturated_source = 999_003;
    assert_ok!(create_test_asset(SATURATED_ASSET, &ALICE));
    pallet_deos_actors::BalanceDependencySources::<Runtime>::insert(saturated, saturated_source);
    pallet_deos_actors::DependencySourceBalances::<Runtime>::insert(saturated_source, saturated);
    pallet_deos_actors::DependencyScanSourceListState::<Runtime>::mutate(|list| {
      list.count = <<Runtime as pallet_deos_actors::Config>::MaxActiveActors as Get<u32>>::get()
        .saturating_mul(
          <<Runtime as pallet_deos_actors::Config>::MaxContractSteps as Get<u32>>::get(),
        );
    });
    let before_saturation = TmctolAssetOps::total_balance(&CHARLIE, saturated);
    let failure = TmctolAssetOps::mint(&CHARLIE, saturated, 1_000)
      .expect_err("full causal selector rejects the host mutation atomically");
    assert_eq!(
      failure.error,
      DispatchError::Other("dependency scan source capacity reached")
    );
    assert_eq!(
      TmctolAssetOps::total_balance(&CHARLIE, saturated),
      before_saturation,
      "failed causal publication rolls back the supported fungibles mutation"
    );
    assert_eq!(
      pallet_deos_actors::DependencyRevisions::<Runtime>::get(saturated_source).revision,
      0,
      "failed causal publication rolls back its tentative revision"
    );
  });
}

fn measure_funding_unavailable_retry(funding_tail: Option<u128>) -> [(Weight, Weight); 2] {
  super::common::synthetic_actor_test_ext().execute_with(|| {
    System::set_block_number(1);
    assert_synthetic_actor_genesis();
    let step = RuntimeStep {
      precondition: None,
      task: Task::Transfer {
        asset: AssetKind::Native,
        to: BOB,
        amount: AmountResolution::Fixed(100u128.saturating_mul(crate::EXISTENTIAL_DEPOSIT)),
      },
      on_error: StepErrorPolicy::RetryLater { max_attempts: 3 },
    };
    let mut steps = vec![step];
    if funding_tail.is_some() {
      steps.push(make_step(Task::Transfer {
        asset: AssetKind::Native,
        to: BOB,
        amount: AmountResolution::Percent(Perbill::one()),
      }));
    }
    let actor_id = Actors::next_actor_id();
    let mut contract = system_active_contract(
      manual_schedule(),
      None,
      BoundedVec::try_from(steps).expect("retry head and optional funding tail fit"),
    )
    .expect("active retry Contract exists");
    contract.funding = pallet_deos_actors::FundingSourcePolicy::OwnerOnly;
    assert_ok!(Actors::create_system_actor(
      RuntimeOrigin::root(),
      ALICE,
      Mutability::Mutable,
      Some(contract),
    ));
    let custody = 10u128.saturating_mul(crate::EXISTENTIAL_DEPOSIT);
    let ingress = funding_tail.unwrap_or_default();
    assert!(ingress <= custody);
    fund_native(actor_id, custody - ingress);
    if ingress > 0 {
      fund_native_via_call(ALICE, actor_id, ingress);
    }
    let sovereign = actor_account(actor_id);
    let before = (
      Balances::free_balance(&sovereign),
      Balances::free_balance(BOB),
    );
    assert_ok!(Actors::manual_trigger(RuntimeOrigin::root(), actor_id));

    let mut measured = [(Weight::zero(), Weight::zero()); 2];
    for block in 2..=3 {
      System::set_block_number(block);
      System::reset_events();
      System::set_block_consumed_resources(Weight::zero(), 0);
      set_consensus_timestamp(
        u64::from(block).saturating_mul(primitives::ecosystem::params::ACTOR_CADENCE_TICK_MILLIS),
      );
      assert_eq!(Actors::on_initialize(block), Weight::zero());
      ensure_current_resource_state();
      Actors::on_idle(block, Weight::MAX);
      let telemetry = Actors::finalized_block_resource_telemetry()
        .filter(|snapshot| snapshot.block_number() == block)
        .expect("FundingUnavailable block finalizes telemetry");
      assert!(!telemetry.optional_actor_work_halted());
      let continuation = Actors::actor_run_state(actor_id).expect("funding failure suspends");
      assert_eq!(continuation.cursor, 0);
      assert_eq!(Balances::free_balance(&sovereign), before.0);
      assert_eq!(
        (
          Balances::free_balance(&sovereign),
          Balances::free_balance(BOB)
        ),
        before
      );
      assert_eq!(continuation.unsuccessful_attempts_at_cursor, block - 1);
      assert!(has_actor_event(|event| matches!(
        event,
        Event::CycleSuspended {
          actor_id: id,
          reason: pallet_deos_actors::SuspensionReason::FundingUnavailable,
          ..
        } if *id == actor_id
      )));
      let usage = telemetry.usage();
      measured[(block - 2) as usize] = (usage.actor_control_used(), usage.actor_effect_used());
      Actors::on_finalize(block);
    }
    measured
  })
}

#[test]
fn funding_unavailable_and_retry_use_canonical_service_envelope() {
  let [first, retry] = measure_funding_unavailable_retry(None);
  // Echo of the measured Service-envelope control, pinned against silent regeneration.
  assert_eq!(
    first,
    (Weight::from_parts(4_163_145_000, 60_337), Weight::zero())
  );
  assert_eq!(retry.1, Weight::zero());
  assert!(
    first.0.all_lte(retry.0),
    "the coupled Suspended-head bound contains the narrow Opening owner"
  );
  println!(
    "ACTOR_FUNDING_RETRY_V1 phase=Opening control_ref_time={} control_proof_size={} effect_ref_time={} effect_proof_size={}",
    first.0.ref_time(),
    first.0.proof_size(),
    first.1.ref_time(),
    first.1.proof_size(),
  );
  println!(
    "ACTOR_FUNDING_RETRY_V1 phase=Suspended control_ref_time={} control_proof_size={} effect_ref_time={} effect_proof_size={}",
    retry.0.ref_time(),
    retry.0.proof_size(),
    retry.1.ref_time(),
    retry.1.proof_size(),
  );
  let empty = measure_funding_unavailable_retry(Some(0));
  let funded = measure_funding_unavailable_retry(Some(crate::EXISTENTIAL_DEPOSIT));
  assert_eq!(empty[0], funded[0], "Opening retains its admission bound");
  assert_eq!(empty[1].1, Weight::zero());
  assert_eq!(funded[1].1, Weight::zero());
  assert_eq!(
    funded[1].0, empty[1].0,
    "coupled Suspended-head profiles do not expose an independent funding-entry refund",
  );
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn minimal_pipeline_admission_apoptosis_complete_path_is_exact() {
  super::common::synthetic_actor_test_ext().execute_with(|| {
    System::set_block_number(1);
    assert_synthetic_actor_genesis();
    let steps = transfer_contract_steps(BOB, AssetKind::Native, 10);
    let prefunded = user_prefunding_requirement(&steps);
    let envelope = Actors::attempt_fee_envelope(ActorType::User, &steps, 0)
      .expect("User attempt fee is bounded");
    let min_balance = <Runtime as pallet_deos_actors::Config>::MinUserBalance::get();
    let actor_id = create_user(ALICE, manual_schedule(), None, steps);
    deplete_user_sovereign(actor_id, prefunded);
    let raw_balance = envelope.total.max(min_balance);
    let trigger_fee = <Runtime as pallet_deos_actors::Config>::WeightToFee::weight_to_fee(
      &<<Runtime as pallet_deos_actors::Config>::WeightInfo as WeightInfo>::manual_trigger(),
    );
    fund_native(actor_id, raw_balance.saturating_add(trigger_fee));
    assert!(raw_balance >= envelope.total);
    assert!(raw_balance.saturating_sub(min_balance) < envelope.total);
    assert_ok!(Actors::manual_trigger(
      RuntimeOrigin::signed(ALICE),
      actor_id
    ));
    let sovereign = actor_account(actor_id);
    let fee_sink = <Runtime as pallet_deos_actors::Config>::FeeSink::get();
    let balances_before = (
      Balances::free_balance(&sovereign),
      Balances::free_balance(BOB),
      Balances::free_balance(&fee_sink),
    );
    assert_eq!(
      Actors::service_nodes(actor_id)
        .expect("paid readiness publishes canonical Service work")
        .eligible_from,
      2
    );
    assert!(Actors::actor_hot(actor_id)
      .expect("apoptosis candidate remains hot before Service")
      .queue_ticket
      .is_none());

    let block = 2;
    System::set_block_number(block);
    System::reset_events();
    System::set_block_consumed_resources(Weight::zero(), 0);
    set_consensus_timestamp(
      u64::from(block).saturating_mul(primitives::ecosystem::params::ACTOR_CADENCE_TICK_MILLIS),
    );
    assert_eq!(Actors::on_initialize(block), Weight::zero());
    ensure_current_resource_state();
    Actors::on_idle(block, Weight::MAX);
    let telemetry = Actors::finalized_block_resource_telemetry()
      .filter(|snapshot| snapshot.block_number() == block)
      .expect("apoptosis block finalizes telemetry");
    assert!(!telemetry.optional_actor_work_halted());
    assert!(Actors::active_actor_state(actor_id).is_none());
    assert!(Actors::service_nodes(actor_id).is_none());
    assert!(Actors::deadline_handles(actor_id).is_none());
    assert!(Actors::actor_run_state(actor_id).is_none());
    assert!(pallet_deos_actors::ActorStateHolds::<Runtime>::get(actor_id).is_none());
    assert_eq!(
      (
        Balances::free_balance(&sovereign),
        Balances::free_balance(BOB),
        Balances::free_balance(&fee_sink),
      ),
      balances_before,
      "minimal apoptosis preserves custody and charges neither Pipeline nor Action effects"
    );
    assert!(has_actor_event(|event| matches!(
      event,
      Event::ActorClosed {
        actor_id: id,
        reason: CloseReason::CycleAdmissionInsufficient,
      } if *id == actor_id
    )));
    assert!(!has_actor_event(|event| matches!(
      event,
      Event::PipelineFeeCharged { actor_id: id, .. }
        | Event::ActionFeeCharged { actor_id: id, .. }
        if *id == actor_id
    )));
    let usage = telemetry.usage();
    let measured = (usage.actor_control_used(), usage.actor_effect_used());
    // The cleanup envelope is one measured Close owner (policy state included) rather than a
    // plain owner plus a policy supplement, so the echo carries the single-owner measurement.
    assert_eq!(
      measured,
      (Weight::from_parts(5_609_658_000, 48_093), Weight::zero()),
      "canonical Service owns the complete bounded minimal-apoptosis cleanup envelope"
    );
    println!(
      "ACTOR_MINIMAL_APOPTOSIS_V1 control_ref_time={} control_proof_size={} effect_ref_time={} effect_proof_size={}",
      measured.0.ref_time(),
      measured.0.proof_size(),
      measured.1.ref_time(),
      measured.1.proof_size(),
    );
    Actors::on_finalize(block);
  });
}

fn saturate_user_base_with_router_swaps(
  signer: &sr25519::Pair,
  nonce: &mut u32,
  marker: u32,
) -> UserDispatchSaturation {
  let signer_account = crate::AccountId::from(signer.public());
  let user_base = BlockResourceBudgetValue::get().limits().user_base_turn();
  let mut calls = 0u32;
  loop {
    assert!(calls < 1_000, "Router saturation must remain bounded");
    let native_to_local = calls.is_multiple_of(2);
    let call = RuntimeCall::DeosRouter(pallet_deos_router::Call::swap {
      from: if native_to_local {
        AssetKind::Native
      } else {
        AssetKind::Local(ASSET_A)
      },
      to: if native_to_local {
        AssetKind::Local(ASSET_A)
      } else {
        AssetKind::Native
      },
      amount_in: super::common::SWAP_AMOUNT,
      min_amount_out: 1,
      recipient: signer_account.clone(),
      deadline: marker.saturating_add(1),
    });
    let extrinsic = signed_extrinsic(signer, crate::Nonce::from(*nonce), call);
    let next_weight = polkadot_sdk::frame_system::calculate_consumed_extrinsic_weight::<RuntimeCall>(
      &crate::configs::RuntimeBlockWeights::get(),
      &extrinsic.get_dispatch_info(),
      extrinsic.encoded_size(),
    );
    let state = Actors::block_resource_state().expect("Prepass resource state exists");
    let remaining = user_base
      .checked_sub(&state.usage().user_dispatch_used())
      .unwrap_or_else(Weight::zero);
    if !next_weight.all_lte(remaining) {
      assert!(calls > 0, "User base must admit at least one Router swap");
      return UserDispatchSaturation { calls, next_weight };
    }
    let outcome = Executive::apply_extrinsic(extrinsic)
      .unwrap_or_else(|error| panic!("valid Router saturation call rejected: {error:?}"));
    assert!(
      outcome.is_ok(),
      "Router saturation call failed: {outcome:?}"
    );
    *nonce = nonce.saturating_add(1);
    calls = calls.saturating_add(1);
  }
}

fn prepare_saturated_prepass() -> (u32, Vec<ActorId>) {
  System::set_block_number(1);
  assert_synthetic_actor_genesis();
  let actor_ids = setup_inert_actors(128, 1_000 * crate::EXISTENTIAL_DEPOSIT);
  let block = 2;
  System::set_block_number(block);
  System::reset_events();
  System::set_block_consumed_resources(Weight::zero(), 0);
  set_consensus_timestamp(
    u64::from(block).saturating_mul(primitives::ecosystem::params::ACTOR_CADENCE_TICK_MILLIS),
  );
  assert_eq!(Actors::on_initialize(block), Weight::zero());
  ensure_current_resource_state();
  (block, actor_ids)
}

#[test]
fn idle_tuple_rotation_exposes_the_drain_floor_after_xcmp() {
  use pallet_deos_actors::WeightInfo as _;
  use polkadot_sdk::frame_support::traits::{OnIdle, PalletsInfoAccess};
  type W = <Runtime as pallet_deos_actors::Config>::WeightInfo;
  let floor = W::scheduler_on_idle_base() + W::block_resource_finalize();
  let xcmp = crate::XcmpQueue::on_idle_weight();
  let joint = floor.checked_add(&xcmp).unwrap();
  let maximum = crate::configs::RuntimeBlockWeights::get().max_block;
  let selector = W::service_round_begin_populated() + W::service_round_probe_eligible();
  let pallets = crate::AllPalletsWithSystem::infos();
  let rotations = pallets.len() as u32;
  let mut blocked = 0;
  for block in 2..2 + rotations {
    let first = pallets
      .iter()
      .cycle()
      .skip((block % rotations) as usize)
      .take(pallets.len())
      .find(|p| matches!(p.name, "Actors" | "XcmpQueue"))
      .unwrap();
    let xcmp_first = first.name == "XcmpQueue";
    blocked += u32::from(xcmp_first);
    for room in [
      joint.checked_sub(&Weight::from_parts(1, 0)).unwrap(),
      joint.checked_sub(&Weight::from_parts(0, 1)).unwrap(),
      joint,
      joint + selector,
    ] {
      synthetic_actor_test_ext().execute_with(|| {
        System::set_block_number(block);
        set_consensus_timestamp(
          u64::from(block) * primitives::ecosystem::params::ACTOR_CADENCE_TICK_MILLIS,
        );
        ensure_current_resource_state();
        let before = Actors::block_resource_state().unwrap();
        // Artificial post-dispatch ledger, not a claim of reachable signed demand.
        System::set_block_consumed_resources(maximum.checked_sub(&room).unwrap(), 0);
        let remaining = maximum.saturating_sub(System::block_weight().total());
        assert_eq!(remaining, room);
        assert!(remaining.all_gt(Weight::zero()));
        let used = <crate::AllPalletsWithSystem as OnIdle<u32>>::on_idle(block, remaining);
        let after = Actors::block_resource_state().unwrap();
        if xcmp_first && room.any_lt(joint) {
          assert_eq!(used, xcmp);
          assert_eq!(after, before);
          assert!(after.finalized_snapshot().is_err());
          return;
        }
        // Actors can afford empty-ring discovery when first. XCMP then needs
        // its entire allowance or returns zero, even at the joint floor.
        let actor_cost = if xcmp_first && room == joint {
          floor
        } else {
          floor + selector
        };
        let both = xcmp_first || room == joint + selector;
        assert_eq!(used, if both { actor_cost + xcmp } else { actor_cost });
        assert_eq!(
          after.usage().actor_control_used(),
          before.usage().actor_control_used() + actor_cost
        );
        assert_eq!(after.budget(), before.budget());
        assert_eq!(after.outstanding_reservations(), 0);
        assert_eq!(
          Actors::finalized_block_resource_telemetry(),
          Some(after.finalized_snapshot().unwrap())
        );
        Actors::on_finalize(block);
      });
    }
  }
  assert!(blocked > 0 && blocked < rotations);
  println!("Idle rotations: {rotations}, XCMP first: {blocked}, joint: {joint:?}");
}

#[test]
fn saturated_prepass_requires_both_idle_floor_axes_without_refreezing() {
  use pallet_deos_actors::WeightInfo as _;
  type W = <Runtime as pallet_deos_actors::Config>::WeightInfo;
  synthetic_actor_test_ext().execute_with(|| {
    let (block, _) = prepare_saturated_prepass();
    let prepass = Actors::block_resource_state().unwrap();
    let budget = prepass.budget().unwrap();
    assert_eq!(budget, BlockResourceBudgetValue::get());
    let floor = W::scheduler_on_idle_base() + W::block_resource_finalize();
    let root = || polkadot_sdk::sp_io::storage::root(crate::VERSION.state_version());
    let before = root();
    // These are alternative invocation inputs, not multiple passes in a real block.
    for short in [Weight::from_parts(1, 0), Weight::from_parts(0, 1)] {
      let remaining = floor.checked_sub(&short).unwrap();
      assert_eq!(Actors::on_idle(block, remaining), Weight::zero());
      assert_eq!(root(), before);
    }
    let head = Actors::service_header();
    assert!(head.cursor.is_some());
    assert_eq!(Actors::on_idle(block, floor), floor);
    assert_eq!(Actors::service_header(), head);
    let finalized = Actors::block_resource_state().unwrap();
    assert_eq!(finalized.budget().unwrap(), budget);
    assert_eq!(finalized.outstanding_reservations(), 0);
    assert!(!finalized.optional_actor_work_halted());
    assert_eq!(
      finalized.usage().actor_control_used(),
      prepass.usage().actor_control_used() + floor
    );
    assert_eq!(
      finalized.usage().actor_effect_used(),
      prepass.usage().actor_effect_used()
    );
    assert_eq!(
      Actors::finalized_block_resource_telemetry(),
      Some(finalized.finalized_snapshot().unwrap())
    );
    Actors::on_finalize(block);
    assert!(Actors::block_resource_state().is_none());
  });
}

#[test]
fn saturated_prepass_preserves_drain_finalization_reachability() {
  synthetic_actor_test_ext().execute_with(|| {
    let (block, actor_ids) = prepare_saturated_prepass();
    let prepass = Actors::block_resource_state().expect("Prepass resource state exists");
    assert!(!prepass.optional_actor_work_halted());
    Actors::on_idle(block, Weight::MAX);
    let telemetry = Actors::finalized_block_resource_telemetry()
      .filter(|snapshot| snapshot.block_number() == block)
      .expect("saturated block finalizes resource telemetry");
    assert!(!telemetry.optional_actor_work_halted());
    assert!(Actors::block_resource_state().is_some_and(|state| state.finalized_snapshot().is_ok()));
    assert!(
      actor_ids.iter().any(|actor_id| {
        Actors::active_actor_state(*actor_id).is_some_and(|state| state.identity.cycle_nonce == 0)
      }),
      "fixture must leave an eligible FIFO suffix after saturating the Prepass"
    );
    Actors::on_finalize(block);
    assert!(Actors::block_resource_state().is_none());
  });
}

#[test]
fn proof_size_heavy_user_frontier_defers_without_accounting_fault_and_preserves_finalization() {
  seeded_synthetic_actor_test_ext().execute_with(|| {
    System::set_block_number(1);
    assert_synthetic_actor_genesis();
    let contract_steps = transfer_contract_steps(BOB, AssetKind::Native, 1);
    let mut actor_ids = Vec::with_capacity(128);
    for _ in 0..128 {
      let actor_id = create_system(ALICE, manual_schedule(), None, contract_steps.clone());
      fund_native(actor_id, 1_000 * crate::EXISTENTIAL_DEPOSIT);
      assert_ok!(Actors::manual_trigger(RuntimeOrigin::root(), actor_id));
      actor_ids.push(actor_id);
    }
    let signer = sr25519::Pair::from_seed(&[83u8; 32]);
    let signer_account = crate::AccountId::from(signer.public());
    assert_ok!(Balances::force_set_balance(
      RuntimeOrigin::root(),
      polkadot_sdk::sp_runtime::MultiAddress::Id(signer_account.clone()),
      u128::MAX / 4,
    ));
    assert_ok!(Assets::mint(
      RuntimeOrigin::signed(ALICE),
      ASSET_A,
      polkadot_sdk::sp_runtime::MultiAddress::Id(signer_account),
      u128::MAX / 4,
    ));

    let block = 2;
    System::set_block_number(block);
    System::reset_events();
    System::set_block_consumed_resources(Weight::zero(), 0);
    set_consensus_timestamp(
      u64::from(block).saturating_mul(primitives::ecosystem::params::ACTOR_CADENCE_TICK_MILLIS),
    );
    assert_eq!(Actors::on_initialize(block), Weight::zero());
    ensure_current_resource_state();
    let mut nonce = 0;
    let saturation = saturate_user_base_with_remarks(&signer, &mut nonce, block);
    let before_actor_idle = Actors::block_resource_state()
      .expect("User-heavy Prepass state exists")
      .usage()
      .user_dispatch_used();
    let user_limit = BlockResourceBudgetValue::get().limits().user_base_turn();
    let remaining = user_limit
      .checked_sub(&before_actor_idle)
      .expect("User usage fits its turn");
    assert!(!saturation.next_weight.all_lte(remaining));
    assert!(saturation.next_weight.ref_time() <= remaining.ref_time());
    assert!(saturation.next_weight.proof_size() > remaining.proof_size());

    Actors::on_idle(block, Weight::MAX);
    let telemetry = Actors::finalized_block_resource_telemetry()
      .filter(|snapshot| snapshot.block_number() == block)
      .expect("ProofSize-heavy block finalizes resource telemetry");
    assert!(!telemetry.optional_actor_work_halted(), "ordinary capacity pressure is not an accounting fault");
    assert!(actor_ids.iter().any(|actor_id| {
      Actors::active_actor_state(*actor_id).is_some_and(|state| state.identity.cycle_nonce > 0)
    }));
    assert!(Actors::block_resource_state().is_some_and(|state| state.finalized_snapshot().is_ok()));
    println!(
      "ACTOR_USER_FRONTIER_V1 calls={} user_ref_time={} user_proof_size={} remaining_ref_time={} remaining_proof_size={} next_ref_time={} next_proof_size={}",
      saturation.calls,
      before_actor_idle.ref_time(),
      before_actor_idle.proof_size(),
      remaining.ref_time(),
      remaining.proof_size(),
      saturation.next_weight.ref_time(),
      saturation.next_weight.proof_size(),
    );
    Actors::on_finalize(block);
    assert!(Actors::block_resource_state().is_none());
  });
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BaseRefusalFrontier {
  EffectRefTime,
  EffectProofSize,
  ControlProofSize,
}

#[test]
fn paired_base_refusal_uses_real_prefix_and_preserves_recovery_order() {
  // The production allocation reaches its control frontier before its effect frontier at this
  // population, so this case isolates the control frontier; the effect frontiers are isolated by
  // the design-comparison fixture, which injects a sized reference block.
  assert_paired_base_refusal(
    &[BaseRefusalFrontier::ControlProofSize],
    BlockResourceBudgetValue::get,
    |_| Actors::actor_prepass(RuntimeOrigin::none()).unwrap(),
  );
}

pub(super) fn assert_paired_base_refusal(
  frontiers: &[BaseRefusalFrontier],
  budget_input: impl Fn() -> pallet_deos_actors::BlockResourceBudget,
  open_prepass: impl Fn(u32) -> polkadot_sdk::frame_support::dispatch::PostDispatchInfo,
) {
  use BaseRefusalFrontier as Frontier;
  type Weights = crate::weights::pallet_deos_actors::SubstrateWeight<Runtime>;

  assert!(!frontiers.is_empty());
  for &frontier in frontiers {
    seeded_synthetic_actor_test_ext().execute_with(|| {
      System::set_block_number(1);
      assert_synthetic_actor_genesis();
      let task = match frontier {
        Frontier::EffectRefTime => {
          assert_ok!(super::common::setup_deos_router_infrastructure());
          Task::SwapIn {
            asset_in: AssetKind::Native,
            amount_in: AmountResolution::Fixed(crate::EXISTENTIAL_DEPOSIT),
            asset_out: AssetKind::Local(ASSET_A),
            slippage_tolerance: Perbill::zero(),
          }
        }
        Frontier::EffectProofSize => {
          assert_ok!(create_pool(
            RuntimeOrigin::signed(ALICE),
            AssetKind::Native,
            AssetKind::Local(ASSET_A)
          ));
          assert_ok!(add_liquidity(
            RuntimeOrigin::signed(ALICE),
            AssetKind::Native,
            AssetKind::Local(ASSET_A),
            100 * crate::UNIT,
            100 * crate::UNIT,
            1,
            1,
            &ALICE,
          ));
          Task::AddLiquidity {
            asset_a: AssetKind::Native,
            asset_b: AssetKind::Local(ASSET_A),
            amount_a: AmountResolution::Fixed(crate::UNIT),
            amount_b: AmountResolution::Fixed(crate::UNIT),
            min_lp_out: 1,
          }
        }
        Frontier::ControlProofSize => transfer_contract_steps(BOB, AssetKind::Native, 1)[0]
          .task
          .clone(),
      };
      let effect = TmctolTaskEffectWeight::maximum_effect_weight(&task).unwrap();
      let expected_budget = budget_input();
      let limits = expected_budget.limits();
      let ref_time_capacity = limits.actor_base_turn().ref_time() / effect.ref_time();
      let proof_size_capacity = limits.actor_base_turn().proof_size() / effect.proof_size();
      match frontier {
        Frontier::EffectRefTime => assert!(ref_time_capacity < proof_size_capacity),
        Frontier::EffectProofSize => assert!(proof_size_capacity < ref_time_capacity),
        Frontier::ControlProofSize => {}
      }
      let effect_capacity = ref_time_capacity.min(proof_size_capacity);
      let population = if frontier == Frontier::ControlProofSize {
        128
      } else {
        effect_capacity + 2
      };
      assert!(
        (3..=128).contains(&population),
        "bounded fixture must be requalified if Weight changes"
      );
      let mut steps = vec![make_step(task)];
      if frontier != Frontier::ControlProofSize {
        // A real continuation keeps Opening below the effect frontier without discounting Control.
        steps.push(transfer_contract_steps(BOB, AssetKind::Native, 1)[0].clone());
      }
      let steps = BoundedVec::try_from(steps).unwrap();
      let ids = (0..population)
        .map(|_| {
          let id = create_system(ALICE, manual_schedule(), None, steps.clone());
          fund_native(id, 10_000 * crate::UNIT);
          if frontier == Frontier::EffectProofSize {
            assert_ok!(mint_tokens(
              ASSET_A,
              &ALICE,
              &actor_account(id),
              10 * crate::UNIT
            ));
          }
          assert_ok!(Actors::manual_trigger(RuntimeOrigin::root(), id));
          assert_eq!(Actors::service_nodes(id).unwrap().eligible_from, 2);
          id
        })
        .collect::<Vec<_>>();
      let snapshot = |id| {
        let node = Actors::service_nodes(id).map(|node| {
          // Completed peers leave Service and legitimately relink the refused suffix.
          (
            node.generation,
            node.kind,
            node.eligible_from,
            node.last_considered,
          )
        });
        (
          Actors::active_actor_state(id),
          pallet_deos_actors::ActorProcesses::<Runtime>::get(id),
          node,
          pallet_deos_actors::ActorStateHolds::<Runtime>::get(id),
          Balances::free_balance(actor_account(id)),
          Assets::balance(ASSET_A, actor_account(id)),
        )
          .encode()
      };
      let before = ids.iter().map(|id| snapshot(*id)).collect::<Vec<_>>();
      let resources = pallet_deos_actors::ActorContractHeads::<Runtime>::get(ids[0])
        .unwrap()
        .first_step_resources
        .unwrap();
      let inspection = Weights::service_round_begin_populated()
        .saturating_add(Weights::service_round_probe_eligible())
        .saturating_add(Weights::scheduler_actor_state_probe());
      let suffix = Weights::service_round_admit_eligible()
        .max(Weights::service_member_retire_interior())
        .max(Weights::service_member_retire_pair_cursor())
        .max(Weights::service_member_retire_singleton());
      let next_control = inspection
        .saturating_add(resources.control)
        .saturating_add(suffix);
      let housekeeping =
        Weights::scheduler_on_idle_base().saturating_add(Weights::block_resource_finalize());
      // Consensus context is synthetic. Resource usage comes only from these real Actor hooks.
      polkadot_sdk::cumulus_pallet_parachain_system::ValidationData::<Runtime>::put(
        polkadot_sdk::cumulus_primitives_core::PersistedValidationData {
          max_pov_size: crate::MAXIMUM_BLOCK_WEIGHT.proof_size() as u32,
          ..Default::default()
        },
      );
      let prepass = |block: u32| {
        System::set_block_number(block);
        System::reset_events();
        System::set_block_consumed_resources(Weight::zero(), 0);
        set_consensus_timestamp(
          u64::from(block) * primitives::ecosystem::params::ACTOR_CADENCE_TICK_MILLIS,
        );
        assert_eq!(Actors::on_initialize(block), Weight::zero());
        open_prepass(block)
      };
      let progressed = || {
        System::events()
          .into_iter()
          .filter_map(|record| match record.event {
            RuntimeEvent::Actors(Event::TransferExecuted {
              actor_id, amount, ..
            }) if ids.contains(&actor_id) => {
              assert_eq!(frontier, Frontier::ControlProofSize);
              assert_eq!(amount, 1);
              Some(actor_id)
            }
            RuntimeEvent::Actors(Event::SwapExecuted {
              actor_id,
              asset_in,
              asset_out,
              amount_in,
              amount_out,
              ..
            }) if ids.contains(&actor_id) => {
              assert_eq!(frontier, Frontier::EffectRefTime);
              assert_eq!(asset_in, AssetKind::Native);
              assert_eq!(asset_out, AssetKind::Local(ASSET_A));
              assert_eq!(amount_in, crate::EXISTENTIAL_DEPOSIT);
              assert!(amount_out > 0);
              Some(actor_id)
            }
            RuntimeEvent::Actors(Event::LiquidityAdded {
              actor_id,
              amount_a,
              amount_b,
              lp_minted,
              ..
            }) if ids.contains(&actor_id) => {
              assert_eq!((amount_a, amount_b), (crate::UNIT, crate::UNIT));
              assert!(lp_minted > 0);
              Some(actor_id)
            }
            RuntimeEvent::Actors(
              Event::StepFailed { actor_id, .. } | Event::StepSkipped { actor_id, .. },
            ) if ids.contains(&actor_id) => {
              panic!("the bounded prefix must execute useful Tasks")
            }
            _ => None,
          })
          .collect::<Vec<_>>()
      };
      let post = prepass(2);
      let executed = progressed();
      let count = executed.len();
      assert!(count > 0 && count + 2 <= ids.len());
      assert_eq!(executed, ids[..count]);
      let refused = &ids[count..];
      for (offset, id) in refused.iter().enumerate() {
        assert_eq!(
          snapshot(*id),
          before[count + offset],
          "refused suffix stays untouched: {frontier:?}"
        );
      }
      let live_ids = if frontier == Frontier::ControlProofSize {
        refused
      } else {
        &ids
      };
      assert_eq!(Actors::service_header().count as usize, live_ids.len());
      let member = |actor_id| pallet_deos_actors::ActorRef {
        actor_id,
        generation: Actors::service_nodes(actor_id).unwrap().generation,
      };
      for (index, id) in live_ids.iter().enumerate() {
        let node = Actors::service_nodes(*id).unwrap();
        assert_eq!(
          node.previous,
          member(live_ids[(index + live_ids.len() - 1) % live_ids.len()])
        );
        assert_eq!(node.next, member(live_ids[(index + 1) % live_ids.len()]));
      }
      assert_eq!(
        Actors::service_header().cursor.unwrap().actor_id,
        refused[0]
      );
      let state = Actors::block_resource_state().unwrap();
      assert_eq!(state.budget().unwrap(), expected_budget);
      assert_eq!(state.outstanding_reservations(), 0);
      assert!(!state.optional_actor_work_halted());
      assert_eq!(
        state.usage().actor_effect_used(),
        effect.saturating_mul(count as u64)
      );
      assert_eq!(
        post.actual_weight,
        Some(
          state
            .usage()
            .actor_control_used()
            .saturating_add(state.usage().actor_effect_used())
        )
      );
      let effect_left = limits
        .actor_base_turn()
        .checked_sub(&state.usage().actor_effect_used())
        .unwrap();
      let control_left = limits
        .actor_control()
        .checked_sub(&state.usage().actor_control_used())
        .unwrap()
        .checked_sub(&housekeeping)
        .unwrap();
      match frontier {
        Frontier::EffectRefTime | Frontier::EffectProofSize => {
          assert_eq!(count as u64, effect_capacity);
          assert!(
            next_control.all_lte(control_left),
            "Control must not explain effect refusal: {frontier:?}"
          );
          assert_eq!(
            effect.ref_time() > effect_left.ref_time(),
            frontier == Frontier::EffectRefTime
          );
          assert_eq!(
            effect.proof_size() > effect_left.proof_size(),
            frontier == Frontier::EffectProofSize
          );
        }
        Frontier::ControlProofSize => {
          assert!(effect.all_lte(effect_left));
          assert!(next_control.ref_time() <= control_left.ref_time());
          assert!(next_control.proof_size() > control_left.proof_size());
        }
      }
      let prepass_weight = state
        .usage()
        .actor_control_used()
        .saturating_add(state.usage().actor_effect_used());
      Actors::on_idle(
        2,
        expected_budget
          .maximum_block()
          .checked_sub(&prepass_weight)
          .unwrap(),
      );
      let finalized = Actors::block_resource_state().unwrap();
      assert_eq!(finalized.budget(), Ok(expected_budget));
      assert_eq!(finalized.usage().user_dispatch_used(), Weight::zero());
      assert_eq!(finalized.outstanding_reservations(), 0);
      assert!(!finalized.optional_actor_work_halted());
      assert_ok!(finalized.finalized_snapshot());
      if frontier == Frontier::ControlProofSize {
        assert_eq!(
          progressed(),
          executed,
          "Drain cannot borrow effect capacity for Control"
        );
        for (offset, id) in refused.iter().enumerate() {
          assert_eq!(snapshot(*id), before[count + offset]);
        }
        Actors::on_finalize(2);
        prepass(3);
        let recovery = progressed();
        assert!(recovery.len() >= 2);
        assert_eq!(recovery, refused[..recovery.len()]);
        Actors::on_idle(3, Weight::MAX);
        Actors::on_finalize(3);
      } else {
        assert_eq!(
          progressed(),
          ids,
          "unused user turn admits the refused head before its successor"
        );
        assert_eq!(
          finalized.usage().actor_effect_used(),
          effect.saturating_mul(ids.len() as u64)
        );
        assert!(
          finalized
            .usage()
            .actor_effect_used()
            .any_gt(limits.actor_base_turn())
        );
        assert!(
          finalized
            .usage()
            .actor_effect_used()
            .all_lte(limits.shared_economic())
        );
        for id in &ids {
          let run = Actors::actor_run_state(*id).unwrap();
          assert_eq!(run.cursor, 1, "Q1 preserves the unexecuted second Step");
          assert_eq!(run.eligible_at, 3);
        }
        Actors::on_finalize(2);
      }
      assert!(Actors::block_resource_state().is_none());
    });
  }
}

#[cfg(feature = "benchmark-authority-scaffolding")]
fn create_paired_drain_prefix(
  budget: pallet_deos_actors::BlockResourceBudget,
  running: bool,
) -> (Vec<ActorId>, Weight) {
  let prefix = prepare_paired_drain_prefix(budget, running, |steps| {
    create_system(ALICE, manual_schedule(), None, steps)
  });
  for id in &prefix.0 {
    assert_ok!(Actors::manual_trigger(RuntimeOrigin::root(), *id));
  }
  prefix
}

/// Return funded, inactive prefix Actors so callers can use a later public activation block.
#[cfg(feature = "benchmark-authority-scaffolding")]
pub(super) fn prepare_paired_drain_prefix(
  budget: pallet_deos_actors::BlockResourceBudget,
  running: bool,
  mut create: impl FnMut(RuntimeContractSteps) -> ActorId,
) -> (Vec<ActorId>, Weight) {
  assert_ok!(create_pool(
    RuntimeOrigin::signed(ALICE),
    AssetKind::Native,
    AssetKind::Local(ASSET_A)
  ));
  assert_ok!(add_liquidity(
    RuntimeOrigin::signed(ALICE),
    AssetKind::Native,
    AssetKind::Local(ASSET_A),
    100 * crate::UNIT,
    100 * crate::UNIT,
    1,
    1,
    &ALICE,
  ));
  let task = Task::AddLiquidity {
    asset_a: AssetKind::Native,
    asset_b: AssetKind::Local(ASSET_A),
    amount_a: AmountResolution::Fixed(crate::UNIT),
    amount_b: AmountResolution::Fixed(crate::UNIT),
    min_lp_out: 1,
  };
  let effect = TmctolTaskEffectWeight::maximum_effect_weight(&task).unwrap();
  let base = budget.limits().actor_base_turn();
  let capacity = (base.ref_time() / effect.ref_time()).min(base.proof_size() / effect.proof_size());
  assert!(
    (1..128).contains(&capacity),
    "the bounded real prefix needs requalification"
  );
  let mut steps = vec![make_step(task.clone())];
  if running {
    steps.push(make_step(task));
  }
  steps.push(make_step(Task::StopCycle));
  let steps = BoundedVec::try_from(steps).unwrap();
  let ids = (0..=capacity)
    .map(|_| {
      let id = create(steps.clone());
      fund_native(id, 10_000 * crate::UNIT);
      assert_ok!(mint_tokens(
        ASSET_A,
        &ALICE,
        &actor_account(id),
        10 * crate::UNIT
      ));
      id
    })
    .collect::<Vec<_>>();
  (ids, effect)
}

#[cfg(feature = "benchmark-authority-scaffolding")]
fn close_paired_drain_head(ids: &[ActorId], effect: Weight) {
  close_paired_drain_head_with(ids, effect, |id| {
    assert_ok!(Actors::close_actor(RuntimeOrigin::root(), id));
  });
}

#[cfg(feature = "benchmark-authority-scaffolding")]
pub(super) fn close_paired_drain_head_with(
  ids: &[ActorId],
  effect: Weight,
  close: impl FnOnce(ActorId),
) {
  use pallet_deos_actors::BlockResourceDomain;
  let executed = System::events()
    .into_iter()
    .filter_map(|record| match record.event {
      RuntimeEvent::Actors(Event::LiquidityAdded {
        actor_id,
        amount_a,
        amount_b,
        lp_minted,
        ..
      }) if ids.contains(&actor_id) => {
        assert_eq!((amount_a, amount_b), (crate::UNIT, crate::UNIT));
        assert!(lp_minted > 0);
        Some(actor_id)
      }
      RuntimeEvent::Actors(Event::StepFailed { actor_id, .. }) if ids.contains(&actor_id) => {
        panic!("the real prefix must add liquidity successfully");
      }
      _ => None,
    })
    .collect::<Vec<_>>();
  assert_eq!(executed, ids[..ids.len() - 1]);
  assert_eq!(
    Actors::service_header().cursor.unwrap().actor_id,
    *ids.last().unwrap()
  );
  let round = Actors::service_header().round_block;
  assert_eq!(round, Some(System::block_number()));
  let mut state = Actors::block_resource_state().unwrap();
  assert!(!state.optional_actor_work_halted());
  assert_eq!(
    state.usage().actor_effect_used(),
    effect.saturating_mul((ids.len() - 1) as u64)
  );
  assert!(
    effect.any_gt(
      state
        .budget()
        .unwrap()
        .limits()
        .actor_base_turn()
        .checked_sub(&state.usage().actor_effect_used())
        .unwrap()
    )
  );
  // Remove only the refused setup head. Committed prefix actors finish by authored StopCycle.
  // Account the ordinary lifecycle call's selected weight separately.
  // This is seeded native composition, not complete signed-block or physical Weight certification.
  let actor_id = *ids.last().unwrap();
  let account = actor_account(actor_id);
  let custody = (
    Balances::free_balance(&account),
    Assets::balance(ASSET_A, &account),
  );
  let closing = RuntimeCall::Actors(pallet_deos_actors::Call::close_actor { actor_id })
    .get_dispatch_info()
    .total_weight();
  let mut reservation = state
    .reserve(
      state.budget().unwrap().limits(),
      BlockResourceDomain::UserDispatch,
      closing,
    )
    .unwrap();
  pallet_deos_actors::CurrentBlockResourceState::<Runtime>::put(state);
  close(actor_id);
  assert_eq!(Actors::service_header().round_block, round);
  assert_eq!(
    (
      Balances::free_balance(&account),
      Assets::balance(ASSET_A, &account)
    ),
    custody
  );
  let mut state = Actors::block_resource_state().unwrap();
  assert_ok!(state.settle(&mut reservation, closing));
  assert_eq!(state.outstanding_reservations(), 0);
  assert!(!state.optional_actor_work_halted());
  pallet_deos_actors::CurrentBlockResourceState::<Runtime>::put(state);
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn paired_drain_refusal_preserves_runtime_actors_and_recovers_next_prepass() {
  assert_paired_drain_refusal(BlockResourceBudgetValue::get, |_| {
    Actors::actor_prepass(RuntimeOrigin::none()).unwrap()
  });
}

#[cfg(feature = "benchmark-authority-scaffolding")]
pub(super) fn assert_paired_drain_refusal(
  budget_input: impl Fn() -> pallet_deos_actors::BlockResourceBudget,
  open_prepass: impl Fn(u32) -> polkadot_sdk::frame_support::dispatch::PostDispatchInfo,
) {
  use pallet_deos_actors::{BlockResourceDomain as Domain, BlockResourcePhase};
  type Weights = crate::weights::pallet_deos_actors::SubstrateWeight<Runtime>;

  for control_shortfall in [false, true] {
    for proof_shortfall in [false, true] {
      for running in [false, true] {
        seeded_synthetic_actor_test_ext().execute_with(|| {
          System::set_block_number(1);
          assert_synthetic_actor_genesis();
          let (prefix, prefix_effect) = create_paired_drain_prefix(budget_input(), running);
          let steps = BoundedVec::try_from(vec![
            transfer_contract_steps(BOB, AssetKind::Native, 1)
              [0]
              .clone();
            3
          ])
          .expect("three identical Steps fit the runtime Contract");
          let ids = (0..2)
            .map(|_| {
              let id = create_user(ALICE, manual_schedule(), None, steps.clone());
              fund_native(id, 10_000 * crate::UNIT);
              assert_ok!(Actors::manual_trigger(RuntimeOrigin::signed(ALICE), id));
              assert_eq!(Actors::service_nodes(id).unwrap().eligible_from, 2);
              id
            })
            .collect::<Vec<_>>();
          // Synthetic context and settled usage; real Actor hooks, adapters and Weight selectors.
          polkadot_sdk::cumulus_pallet_parachain_system::ValidationData::<Runtime>::put(
            polkadot_sdk::cumulus_primitives_core::PersistedValidationData {
              max_pov_size: crate::MAXIMUM_BLOCK_WEIGHT.proof_size() as u32,
              ..Default::default()
            },
          );
          let prepass = |block: u32| {
            System::set_block_number(block);
            System::reset_events();
            System::set_block_consumed_resources(Weight::zero(), 0);
            set_consensus_timestamp(
              u64::from(block) * primitives::ecosystem::params::ACTOR_CADENCE_TICK_MILLIS,
            );
            assert_eq!(Actors::on_initialize(block), Weight::zero());
            open_prepass(block);
          };
          if running {
            prepass(2);
            Actors::on_idle(2, Weight::MAX);
            Actors::on_finalize(2);
            for id in &ids {
              assert_eq!(Actors::actor_run_state(*id).unwrap().cursor, 1);
            }
          }
          let block = if running { 3 } else { 2 };
          prepass(block);
          close_paired_drain_head(&prefix, prefix_effect);
          assert_eq!(Actors::service_header().cursor.unwrap().actor_id, ids[0]);
          for id in &ids {
            assert_eq!(
              Actors::actor_run_state(*id).map(|run| run.cursor),
              running.then_some(1)
            );
          }
          let mut state = Actors::block_resource_state().unwrap();
          assert_eq!(state.phase(), BlockResourcePhase::ExternalPhase);
          assert!(!state.optional_actor_work_halted());
          let budget = state.budget().unwrap();
          assert_eq!(budget, budget_input());
          assert_eq!(budget.maximum_block(), crate::MAXIMUM_BLOCK_WEIGHT);
          let limits = budget.limits();
          let resources = if running {
            pallet_deos_actors::ActorContractTailChunks::<Runtime>::get(ids[0], 0)
              .unwrap()
              .step_resources[0]
          } else {
            pallet_deos_actors::ActorContractHeads::<Runtime>::get(ids[0])
              .unwrap()
              .first_step_resources
              .unwrap()
          };
          assert_eq!(
            resources.effect,
            Actors::actor_cost_quote(ids[0])
              .unwrap()
              .maximum_next_action_fee
              .maximum_effect_weight
          );
          let inspection = Weights::service_round_begin_populated()
            .saturating_add(Weights::service_round_probe_eligible())
            .saturating_add(Weights::scheduler_actor_state_probe());
          let suffix = Weights::service_round_admit_eligible()
            .max(Weights::service_member_retire_interior())
            .max(Weights::service_member_retire_pair_cursor())
            .max(Weights::service_member_retire_singleton());
          let housekeeping =
            Weights::scheduler_on_idle_base().saturating_add(Weights::block_resource_finalize());
          let (domain, remaining, required) = if control_shortfall {
            (
              Domain::ActorControl,
              limits
                .actor_control()
                .checked_sub(&state.usage().actor_control_used())
                .unwrap(),
              housekeeping
                .saturating_add(inspection)
                .saturating_add(resources.control)
                .saturating_add(suffix),
            )
          } else {
            (
              Domain::UserDispatch,
              limits
                .shared_economic()
                .checked_sub(
                  &state
                    .usage()
                    .actor_effect_used()
                    .saturating_add(state.usage().user_dispatch_used()),
                )
                .unwrap(),
              resources.effect,
            )
          };
          assert!(required.all_lte(remaining));
          let prior_usage = if proof_shortfall {
            Weight::from_parts(0, remaining.proof_size() - required.proof_size() + 1)
          } else {
            Weight::from_parts(remaining.ref_time() - required.ref_time() + 1, 0)
          };
          let mut reservation = state.reserve(limits, domain, prior_usage).unwrap();
          assert_ok!(state.settle(&mut reservation, prior_usage));
          let usage_before = state.usage();
          pallet_deos_actors::CurrentBlockResourceState::<Runtime>::put(state);
          let sink = <Runtime as pallet_deos_actors::Config>::FeeSink::get();
          let actor_snapshot = || {
            (
              Actors::service_header(),
              ids
                .iter()
                .map(|id| {
                  (
                    Actors::active_actor_state(*id),
                    pallet_deos_actors::ActorProcesses::<Runtime>::get(id),
                    Actors::service_nodes(*id),
                    pallet_deos_actors::ActorStateHolds::<Runtime>::get(id),
                    pallet_deos_actors::ActorContractHeads::<Runtime>::get(id),
                    pallet_deos_actors::ActorContractTailChunks::<Runtime>::get(id, 0),
                    Balances::free_balance(actor_account(*id)),
                    Balances::reserved_balance(actor_account(*id)),
                  )
                })
                .collect::<Vec<_>>(),
              Balances::free_balance(BOB),
              Balances::free_balance(&sink),
              System::events(),
            )
              .encode()
          };
          let before = actor_snapshot();
          let returned = Actors::on_idle(block, Weight::MAX);
          assert_eq!(
            actor_snapshot(),
            before,
            "capacity refusal must not mutate either Actor, custody or fees"
          );
          assert_eq!(returned, housekeeping.saturating_add(inspection));
          let refused = Actors::block_resource_state().unwrap();
          assert_eq!(refused.phase(), BlockResourcePhase::Finalizable);
          assert_eq!(
            refused.usage().actor_control_used(),
            usage_before.actor_control_used().saturating_add(returned)
          );
          assert_eq!(
            refused.usage().actor_effect_used(),
            usage_before.actor_effect_used()
          );
          assert_eq!(
            refused.usage().user_dispatch_used(),
            usage_before.user_dispatch_used()
          );
          assert_eq!(refused.outstanding_reservations(), 0);
          assert!(!refused.optional_actor_work_halted());
          assert_eq!(Actors::service_header().cursor.unwrap().actor_id, ids[0]);
          assert_eq!(
            Actors::finalized_block_resource_telemetry(),
            Some(refused.finalized_snapshot().unwrap())
          );
          Actors::on_finalize(block);
          assert!(Actors::block_resource_state().is_none());

          let recipient = Balances::free_balance(BOB);
          let sink_before = Balances::free_balance(&sink);
          prepass(block + 1);
          let transfers = || {
            System::events()
              .into_iter()
              .filter_map(|record| match record.event {
                RuntimeEvent::Actors(Event::TransferExecuted { actor_id, .. }) => Some(actor_id),
                _ => None,
              })
              .collect::<Vec<_>>()
          };
          assert_eq!(
            transfers(),
            ids,
            "next Prepass serves the refused head before its successor exactly once"
          );
          for id in &ids {
            let run = Actors::actor_run_state(*id).unwrap();
            assert_eq!(run.cursor, u32::from(running) + 1);
            assert_eq!(run.eligible_at, block + 2);
          }
          assert_eq!(Balances::free_balance(BOB), recipient + 2);
          assert!(Balances::free_balance(&sink) > sink_before);
          Actors::on_idle(block + 1, Weight::MAX);
          assert_eq!(
            transfers(),
            ids,
            "Drain must preserve Q1 and B+1 after recovery"
          );
          let recovered = Actors::block_resource_state().unwrap();
          assert_eq!(recovered.outstanding_reservations(), 0);
          assert!(!recovered.optional_actor_work_halted());
          assert_ok!(recovered.finalized_snapshot());
          Actors::on_finalize(block + 1);
          assert!(Actors::block_resource_state().is_none());
        });
      }
    }
  }
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn paired_runtime_business_failure_commits_attempt_before_successor() {
  assert_paired_business_failure(BlockResourceBudgetValue::get, |_| {
    Actors::actor_prepass(RuntimeOrigin::none()).unwrap()
  });
}

#[cfg(feature = "benchmark-authority-scaffolding")]
pub(super) fn assert_paired_business_failure(
  budget_input: impl Fn() -> pallet_deos_actors::BlockResourceBudget,
  open_prepass: impl Fn(u32) -> polkadot_sdk::frame_support::dispatch::PostDispatchInfo,
) {
  for drain in [false, true] {
    seeded_synthetic_actor_test_ext().execute_with(|| {
      System::set_block_number(1);
      assert_synthetic_actor_genesis();
      let prefix = drain.then(|| create_paired_drain_prefix(budget_input(), false));
      let ids = [BOB, CHARLIE].map(|recipient| {
        let id = create_user(
          ALICE,
          manual_schedule(),
          None,
          transfer_contract_steps(recipient, AssetKind::Local(ASSET_A), 1),
        );
        fund_native(id, 10_000 * crate::UNIT);
        assert_ok!(mint_tokens(ASSET_A, &ALICE, &actor_account(id), 1_000));
        assert_ok!(Actors::manual_trigger(RuntimeOrigin::signed(ALICE), id));
        id
      });
      assert_ok!(mint_tokens(ASSET_A, &ALICE, &BOB, 1));
      assert_ok!(Assets::block(
        RuntimeOrigin::signed(ALICE),
        ASSET_A,
        BOB.into()
      ));
      let bob_before = Assets::balance(ASSET_A, BOB);
      let charlie_before = Assets::balance(ASSET_A, CHARLIE);
      let head_native = Balances::free_balance(actor_account(ids[0]));
      let sink = <Runtime as pallet_deos_actors::Config>::FeeSink::get();
      let sink_before = Balances::free_balance(&sink);
      let effect = Actors::actor_cost_quote(ids[0])
        .unwrap()
        .maximum_next_action_fee
        .maximum_effect_weight;
      // Only consensus context is synthetic; refusal comes from the real blocked asset account.
      polkadot_sdk::cumulus_pallet_parachain_system::ValidationData::<Runtime>::put(
        polkadot_sdk::cumulus_primitives_core::PersistedValidationData {
          max_pov_size: crate::MAXIMUM_BLOCK_WEIGHT.proof_size() as u32,
          ..Default::default()
        },
      );
      System::set_block_number(2);
      System::reset_events();
      System::set_block_consumed_resources(Weight::zero(), 0);
      set_consensus_timestamp(2 * primitives::ecosystem::params::ACTOR_CADENCE_TICK_MILLIS);
      assert_eq!(Actors::on_initialize(2), Weight::zero());
      open_prepass(2);
      let prefix_effect = prefix.as_ref().map_or(Weight::zero(), |(ids, effect)| {
        effect.saturating_mul((ids.len() - 1) as u64)
      });
      assert_eq!(
        Actors::block_resource_state().unwrap().budget(),
        Ok(budget_input())
      );
      assert_eq!(
        Actors::block_resource_state()
          .unwrap()
          .usage()
          .actor_effect_used(),
        if drain {
          prefix_effect
        } else {
          effect.saturating_mul(2)
        },
      );
      if let Some((prefix_ids, prefix_effect)) = &prefix {
        close_paired_drain_head(prefix_ids, *prefix_effect);
        assert_eq!(Actors::service_header().cursor.unwrap().actor_id, ids[0]);
      }
      let external_usage = Actors::block_resource_state()
        .unwrap()
        .usage()
        .user_dispatch_used();
      Actors::on_idle(2, Weight::MAX);
      let outcomes = System::events()
        .into_iter()
        .filter_map(|record| match record.event {
          RuntimeEvent::Actors(Event::StepFailed {
            actor_id,
            retry_class,
            error,
            ..
          }) if ids.contains(&actor_id) => {
            assert_eq!(retry_class, RetryClass::Temporary);
            assert_eq!(
              error,
              pallet_deos_actors::Error::<Runtime>::RecipientDepositUnavailable.into()
            );
            Some((actor_id, false))
          }
          RuntimeEvent::Actors(Event::TransferExecuted { actor_id, .. })
            if ids.contains(&actor_id) =>
          {
            Some((actor_id, true))
          }
          _ => None,
        })
        .collect::<Vec<_>>();
      assert_eq!(outcomes, vec![(ids[0], false), (ids[1], true)]);
      assert_eq!(Assets::balance(ASSET_A, BOB), bob_before);
      assert_eq!(Assets::balance(ASSET_A, CHARLIE), charlie_before + 1);
      assert_eq!(Assets::balance(ASSET_A, actor_account(ids[0])), 1_000);
      assert_eq!(Assets::balance(ASSET_A, actor_account(ids[1])), 999);
      assert!(Balances::free_balance(actor_account(ids[0])) < head_native);
      assert!(Balances::free_balance(&sink) > sink_before);
      for id in ids {
        let state = Actors::active_actor_state(id).unwrap();
        assert_eq!(state.identity.cycle_nonce, 1);
        assert_eq!(state.hot.cycle_state, pallet_deos_actors::CycleState::Idle);
        assert!(!state.hot.pending_signal);
        assert!(state.run_state.is_none());
      }
      let state = Actors::block_resource_state().unwrap();
      assert_eq!(state.budget(), Ok(budget_input()));
      assert_eq!(state.usage().user_dispatch_used(), external_usage);
      assert_eq!(
        state.usage().actor_effect_used(),
        prefix_effect.saturating_add(effect.saturating_mul(2))
      );
      assert_eq!(state.outstanding_reservations(), 0);
      assert!(!state.optional_actor_work_halted());
      assert_ok!(state.finalized_snapshot());
      Actors::on_finalize(2);
      assert!(Actors::block_resource_state().is_none());
    });
  }
}

fn run_current_manual_predicate_group(
  actor_count: u32,
  driver_rows: u32,
  predicate_counts: &[u32],
) {
  assert!(actor_count >= 4 && driver_rows >= 2);
  for &predicate_count in predicate_counts {
    synthetic_actor_test_ext().execute_with(|| {
      System::set_block_number(1);
      assert_synthetic_actor_genesis();
      let amount = crate::EXISTENTIAL_DEPOSIT;
      let mut ids = Vec::new();
      let mut before = BTreeMap::new();
      assert!(actor_count <= <Runtime as pallet_deos_actors::Config>::MaxActiveActors::get());
      for index in 0..actor_count {
        let mut predicates = transfer_matrix_predicates(predicate_count);
        if index == 1 {
          predicates[0] = pallet_deos_actors::Predicate::BalanceAbove {
            asset: AssetKind::Native,
            threshold: 10_000 * amount,
          };
        }
        let steps = vec![RuntimeStep {
          precondition: all_preconditions(predicates),
          task: Task::Transfer {
            asset: AssetKind::Native,
            to: BOB,
            amount: AmountResolution::Fixed(amount),
          },
          on_error: StepErrorPolicy::AbortCycle,
        }]
        .try_into()
        .expect("one predicated Step fits");
        let id = Actors::next_actor_id();
        let contract = system_active_contract(manual_schedule(), None, steps).unwrap();
        assert_ok!(Actors::create_system_actor(
          RuntimeOrigin::root(),
          ALICE,
          Mutability::Mutable,
          Some(contract),
        ));
        assert_eq!(
          Actors::active_actor_state(id)
            .unwrap()
            .identity
            .last_control_mutation_block,
          1
        );
        fund_native(id, 1_000 * amount);
        let balance = native_balance(&actor_account(id));
        assert!(balance >= 1_000 * amount && balance < 10_000 * amount);
        before.insert(id, balance);
        ids.push(id);
      }
      let skipped_id = ids[1];
      let expected_transfers = ids.iter().copied().filter(|id| *id != skipped_id).collect::<Vec<_>>();
      let sink = <Runtime as pallet_deos_actors::Config>::FeeSink::get();
      let sink_before = native_balance(&sink);
      let owner_before = native_balance(&ALICE);
      let recipient_before = native_balance(&BOB);
      let issuance = Balances::total_issuance();
      System::set_block_number(2);
      for &id in &ids {
        assert_ok!(Actors::manual_trigger(RuntimeOrigin::root(), id));
        let node = Actors::service_nodes(id).unwrap();
        assert_eq!(node.eligible_from, 3, "real next-block Manual publication");
        assert!(pallet_deos_actors::TriggerDeadlineHandles::<Runtime>::get(id).is_none());
        assert!(Actors::deadline_handles(id).is_none());
      }
      assert_eq!(pallet_deos_actors::ServiceHeader::<Runtime>::get().count, actor_count);
      let mut completed = Vec::new();
      let mut transfers = Vec::new();
      let mut transferred_ids = BTreeSet::new();
      let mut receipts = BTreeSet::new();
      let mut diagnostics = ProductionThroughputDiagnostics::default();
      let mut first_complete_block = None;
      for block in 2..=driver_rows.checked_add(1).unwrap() {
        System::set_block_number(block);
        System::reset_events();
        System::set_block_consumed_resources(Weight::zero(), 0);
        set_consensus_timestamp(
          u64::from(block) * primitives::ecosystem::params::ACTOR_CADENCE_TICK_MILLIS,
        );
        assert_eq!(Actors::on_initialize(block), Weight::zero());
        ensure_current_resource_state();
        let base_event_end = System::events().len();
        Actors::on_idle(block, Weight::MAX);
        diagnostics.record_one_step_block(
          block,
          base_event_end,
          Weight::zero(),
          Weight::zero(),
          None,
        );
        let mut distinct = BTreeSet::new();
        let mut effects = 0;
        for event in actor_events() {
          match event {
            Event::TransferExecuted {
              actor_id,
              cycle_nonce,
              step_index,
              asset,
              amount: transferred,
              to,
            } => {
              assert!(block >= 3);
              assert_eq!(Some(&actor_id), expected_transfers.get(transfers.len()));
              assert_eq!((cycle_nonce, step_index), (1, 0));
              assert_eq!((asset, transferred, to), (AssetKind::Native, amount, BOB));
              assert!(transferred_ids.insert(actor_id));
              transfers.push(actor_id);
              effects += 1;
            }
            Event::ActionFeeCharged {
              actor_id,
              cycle_nonce,
              step_index,
              actual_effect_weight,
              fee,
            } => {
              assert!(before.contains_key(&actor_id) && actor_id != skipped_id);
              assert!(receipts.insert(actor_id));
              assert_eq!((cycle_nonce, step_index, fee), (1, 0, 0));
              assert_ne!(actual_effect_weight, Weight::zero());
            }
            Event::CycleSummary {
              actor_id,
              cycle_nonce,
              outcomes,
              ..
            } => {
              assert!(block >= 3, "B+1 forbids completion in the signal block");
              assert_eq!(
                Some(&actor_id),
                ids.get(completed.len()),
                "FIFO includes skipped Steps"
              );
              assert!(distinct.insert(actor_id), "Q1");
              assert_eq!(cycle_nonce, 1);
              let expected = if actor_id == skipped_id {
                pallet_deos_actors::OutcomeTotals {
                  precondition_skips: 1,
                  ..Default::default()
                }
              } else {
                pallet_deos_actors::OutcomeTotals {
                  executed_steps: 1,
                  committed_effectful_tasks: 1,
                  ..Default::default()
                }
              };
              assert_eq!(outcomes, expected);
              completed.push(actor_id);
            }
            Event::TriggerOccurrenceProcessed { fee, .. }
            | Event::PipelineFeeCharged { fee, .. } => assert_eq!(fee, 0),
            Event::StepFailed { .. } | Event::ActorClosed { .. } => {
              panic!("funded Manual group must not fail or close")
            }
            _ => {}
          }
        }
        let snapshot = Actors::finalized_block_resource_telemetry().unwrap();
        assert_eq!(snapshot.block_number(), block);
        assert!(!snapshot.optional_actor_work_halted());
        let usage = snapshot.usage();
        assert!(
          usage
            .actor_control_used()
            .all_lte(snapshot.budget().limits().actor_control())
        );
        assert!(
          usage
            .shared_used()
            .unwrap()
            .all_lte(snapshot.budget().limits().shared_economic())
        );
        assert_eq!(usage.user_dispatch_used(), Weight::zero());
        assert_eq!(usage.actor_effect_used() == Weight::zero(), effects == 0);
        for &id in &ids {
          let debit = if transferred_ids.contains(&id) { amount } else { 0 };
          assert_eq!(native_balance(&actor_account(id)), before[&id] - debit);
          assert!(pallet_deos_actors::TriggerDeadlineHandles::<Runtime>::get(id).is_none());
          assert!(Actors::deadline_handles(id).is_none());
        }
        assert_eq!(
          native_balance(&BOB),
          recipient_before + transfers.len() as u128 * amount
        );
        assert_eq!(
          native_balance(&sink),
          sink_before,
          "System fee exemption is not User fee evidence"
        );
        assert_eq!(native_balance(&ALICE), owner_before);
        assert_eq!(Balances::total_issuance(), issuance);
        Actors::on_finalize(block);
        if completed.len() == ids.len() && first_complete_block.is_none() {
          first_complete_block = Some(block);
        }
      }
      assert_eq!(completed, ids);
      assert_eq!(transfers, expected_transfers);
      assert_eq!(receipts, transferred_ids);
      diagnostics.assert_complete_first_traversal(&ids);
      assert_eq!(diagnostics.samples.len(), driver_rows as usize);
      assert_eq!(diagnostics.cadenced_occurrences(), 0);
      assert_eq!(pallet_deos_actors::ServiceHeader::<Runtime>::get().count, 0);
      for id in ids {
        let state = Actors::active_actor_state(id).unwrap();
        assert_eq!(state.identity.cycle_nonce, 1);
        assert_eq!(state.hot.cycle_state, pallet_deos_actors::CycleState::Idle);
        assert!(!state.hot.pending_signal);
        assert!(Actors::actor_run_state(id).is_none());
        assert!(Actors::service_nodes(id).is_none());
      }
      println!("MANUAL_PREDICATE_GROUP predicates={predicate_count} actors={actor_count} driver_rows={driver_rows} dispositions={} transfers={} first_complete_block={} custody_and_system_fees_reconciled=true",
        completed.len(), transfers.len(), first_complete_block.expect("complete traversal exists"));
      #[cfg(feature = "try-runtime")]
      assert_ok!(Actors::try_state(System::block_number()));
    });
  }
}

#[test]
fn current_manual_predicate_group_reconciles_real_transfers_and_skips() {
  run_current_manual_predicate_group(4, 5, &[2, 4]);
}

#[test]
#[ignore = "Current Manual-only 10k four-predicate effects; exact native selection only"]
fn current_manual_predicate_group_10k_four_predicates() {
  run_current_manual_predicate_group(10_000, 2_500, &[4]);
}

fn run_transfer_homogeneous_trigger_profile(label: &str, cadenced: bool) {
  super::common::synthetic_actor_test_ext().execute_with(|| {
    System::set_block_number(1);
    assert_synthetic_actor_genesis();
    let actor_count = <Runtime as pallet_deos_actors::Config>::MaxActiveActors::get();
    let initial_balance = 1_000u128.saturating_mul(crate::EXISTENTIAL_DEPOSIT);
    let contract_steps = transfer_contract_steps(BOB, AssetKind::Native, 1);
    let (next_control_maximum, next_effect_maximum) = one_step_fifo_attempt_maxima(&contract_steps);
    let mut actor_ids = Vec::with_capacity(actor_count as usize);
    for _ in 0..actor_count {
      let actor_id = create_system(
        ALICE,
        RuntimeSchedule {
          trigger: if cadenced {
            Trigger::cadenced(1)
          } else {
            Trigger::manual()
          },
          cooldown_blocks: 0,
        },
        None,
        contract_steps.clone(),
      );
      fund_native(actor_id, initial_balance);
      if !cadenced {
        assert_ok!(Actors::manual_trigger(RuntimeOrigin::root(), actor_id));
      }
      actor_ids.push(actor_id);
    }

    let mut diagnostics = ProductionThroughputDiagnostics::default();
    for block in 2..=2_501u32 {
      System::set_block_number(block);
      System::reset_events();
      System::set_block_consumed_resources(Weight::zero(), 0);
      set_consensus_timestamp(
        u64::from(block).saturating_mul(primitives::ecosystem::params::ACTOR_CADENCE_TICK_MILLIS),
      );
      assert_eq!(Actors::on_initialize(block), Weight::zero());
      ensure_current_resource_state();
      let base_event_end = System::events().len();
      Actors::on_idle(block, Weight::MAX);
      diagnostics.record_one_step_block(
        block,
        base_event_end,
        next_control_maximum,
        next_effect_maximum,
        None,
      );
      Actors::on_finalize(block);
      if diagnostics.progressed_actor_ids.len() == actor_ids.len() {
        break;
      }
    }
    diagnostics.assert_complete_first_traversal(&actor_ids);
    let per_block_steps = diagnostics
      .samples
      .iter()
      .map(|sample| sample.progressed_actor_ids.len() as u32)
      .collect::<Vec<_>>();
    let total_steps = per_block_steps.iter().sum::<u32>();
    let control_stops = diagnostics
      .samples
      .iter()
      .filter(|sample| sample.stop_reason == ProductionStopReason::ActorControl)
      .count();
    if cadenced {
      assert_eq!(diagnostics.samples.len(), 1_726);
      assert_eq!(total_steps, 10_002);
      assert_eq!(nearest_rank_percentile(&per_block_steps, 50), 6);
      assert_eq!(nearest_rank_percentile(&per_block_steps, 95), 13);
      assert_eq!(control_stops, 1_725);
      assert_eq!(diagnostics.maximum_service_gap_blocks, 1_723);
      assert_eq!(diagnostics.cadenced_occurrences(), 19_992);
    } else {
      assert_eq!(diagnostics.samples.len(), 477);
      assert_eq!(total_steps, 10_000);
      assert_eq!(nearest_rank_percentile(&per_block_steps, 50), 21);
      assert_eq!(nearest_rank_percentile(&per_block_steps, 95), 21);
      assert_eq!(control_stops, 476);
      assert_eq!(diagnostics.maximum_service_gap_blocks, 0);
      assert_eq!(diagnostics.cadenced_occurrences(), 0);
    }
    diagnostics.print_summary(label);
  });
}

#[test]
#[ignore = "10,000 homogeneous Manual/Cadenced Trigger attribution; run through actors-assurance"]
fn transfer_10k_homogeneous_trigger_attribution() {
  run_transfer_homogeneous_trigger_profile("ACTOR_THROUGHPUT_MANUAL_ONLY", false);
  run_transfer_homogeneous_trigger_profile("ACTOR_THROUGHPUT_CADENCED_ONLY", true);
}

fn run_transfer_predicate_population_profile(predicate_count: u32) {
  super::common::synthetic_actor_test_ext().execute_with(|| {
    System::set_block_number(1);
    assert_synthetic_actor_genesis();
    let actor_count = <Runtime as pallet_deos_actors::Config>::MaxActiveActors::get();
    let initial_balance = 1_000u128.saturating_mul(crate::EXISTENTIAL_DEPOSIT);
    let contract_steps = BoundedVec::try_from(vec![RuntimeStep {
      precondition: all_preconditions(transfer_matrix_predicates(predicate_count)),
      task: Task::Transfer {
        asset: AssetKind::Native,
        to: BOB,
        amount: AmountResolution::Fixed(crate::EXISTENTIAL_DEPOSIT),
      },
      on_error: StepErrorPolicy::AbortCycle,
    }])
    .expect("one predicated Transfer Step fits");
    let (next_control_maximum, next_effect_maximum) = one_step_fifo_attempt_maxima(&contract_steps);
    let mut actor_ids = Vec::with_capacity(actor_count as usize);
    for index in 0..actor_count {
      let actor_id = create_system(
        ALICE,
        RuntimeSchedule {
          trigger: if index.is_multiple_of(2) {
            Trigger::manual()
          } else {
            Trigger::cadenced(1)
          },
          cooldown_blocks: 0,
        },
        None,
        contract_steps.clone(),
      );
      fund_native(actor_id, initial_balance);
      if index.is_multiple_of(2) {
        assert_ok!(Actors::manual_trigger(RuntimeOrigin::root(), actor_id));
      }
      actor_ids.push(actor_id);
    }

    let mut diagnostics = ProductionThroughputDiagnostics::default();
    for block in 2..=2_501u32 {
      System::set_block_number(block);
      System::reset_events();
      System::set_block_consumed_resources(Weight::zero(), 0);
      set_consensus_timestamp(
        u64::from(block).saturating_mul(primitives::ecosystem::params::ACTOR_CADENCE_TICK_MILLIS),
      );
      assert_eq!(Actors::on_initialize(block), Weight::zero());
      ensure_current_resource_state();
      let base_event_end = System::events().len();
      Actors::on_idle(block, Weight::MAX);
      diagnostics.record_one_step_block(
        block,
        base_event_end,
        next_control_maximum,
        next_effect_maximum,
        None,
      );
      Actors::on_finalize(block);
      if diagnostics.progressed_actor_ids.len() == actor_ids.len() {
        break;
      }
    }
    diagnostics.assert_complete_first_traversal(&actor_ids);
    let per_block_steps = diagnostics
      .samples
      .iter()
      .map(|sample| sample.progressed_actor_ids.len() as u32)
      .collect::<Vec<_>>();
    diagnostics.print_summary(&format!("ACTOR_THROUGHPUT_PREDICATES_{predicate_count}"));
    match predicate_count {
      2 => {
        assert_eq!(diagnostics.samples.len(), 1_900);
        assert_eq!(per_block_steps.iter().sum::<u32>(), 10_002);
        assert_eq!(nearest_rank_percentile(&per_block_steps, 50), 5);
        assert_eq!(nearest_rank_percentile(&per_block_steps, 95), 8);
        assert_eq!(diagnostics.maximum_service_gap_blocks, 999);
        assert_eq!(diagnostics.cadenced_occurrences(), 9_997);
      }
      4 => {
        assert_eq!(diagnostics.samples.len(), 1_345);
        assert_eq!(per_block_steps.iter().sum::<u32>(), 10_002);
        assert_eq!(nearest_rank_percentile(&per_block_steps, 50), 7);
        assert_eq!(nearest_rank_percentile(&per_block_steps, 95), 15);
        assert_eq!(diagnostics.maximum_service_gap_blocks, 731);
        assert_eq!(diagnostics.cadenced_occurrences(), 9_996);
      }
      _ => panic!("unsupported homogeneous Predicate population"),
    }
  });
}

#[test]
#[ignore = "10,000-Actor homogeneous 2/4-Predicate attribution; run through actors-assurance"]
fn transfer_10k_homogeneous_predicate_attribution() {
  run_transfer_predicate_population_profile(2);
  run_transfer_predicate_population_profile(4);
}

fn run_control_only_10k_profile(label: &str, proof_saturated_user: bool) {
  super::common::synthetic_actor_test_ext().execute_with(|| {
    System::set_block_number(1);
    assert_synthetic_actor_genesis();
    let actor_count = <Runtime as pallet_deos_actors::Config>::MaxActiveActors::get();
    let contract_steps =
      BoundedVec::try_from(vec![make_step(Task::StopCycle)]).expect("one control Step fits");
    let (next_control_maximum, next_effect_maximum) = one_step_fifo_attempt_maxima(&contract_steps);
    assert_eq!(next_effect_maximum, Weight::zero());
    let mut actor_ids = Vec::with_capacity(actor_count as usize);
    for index in 0..actor_count {
      let trigger = if index % 2 == 0 {
        Trigger::manual()
      } else {
        Trigger::cadenced(1)
      };
      let actor_id = create_system(
        ALICE,
        RuntimeSchedule {
          trigger,
          cooldown_blocks: 0,
        },
        None,
        contract_steps.clone(),
      );
      if index % 2 == 0 {
        assert_ok!(Actors::manual_trigger(RuntimeOrigin::root(), actor_id));
      }
      actor_ids.push(actor_id);
    }

    let signer_pair = sr25519::Pair::from_seed(&[59u8; 32]);
    let signer = AccountId::from(signer_pair.public());
    let _ = <Balances as Currency<AccountId>>::deposit_creating(&signer, 1_000_000_000_000_000_000);
    let mut user_nonce = 0u32;
    let mut diagnostics = ProductionThroughputDiagnostics::default();
    for block in 2..=1_301u32 {
      System::set_block_number(block);
      System::reset_events();
      System::set_block_consumed_resources(Weight::zero(), 0);
      set_consensus_timestamp(
        u64::from(block).saturating_mul(primitives::ecosystem::params::ACTOR_CADENCE_TICK_MILLIS),
      );
      assert_eq!(Actors::on_initialize(block), Weight::zero());
      ensure_current_resource_state();
      let base_event_end = System::events().len();
      let user_saturation = proof_saturated_user
        .then(|| saturate_user_base_with_remarks(&signer_pair, &mut user_nonce, block));
      Actors::on_idle(block, Weight::MAX);
      diagnostics.record_one_step_block(
        block,
        base_event_end,
        next_control_maximum,
        next_effect_maximum,
        user_saturation,
      );
      Actors::on_finalize(block);
      if diagnostics.progressed_actor_ids.len() == actor_ids.len() {
        break;
      }
    }
    diagnostics.assert_complete_first_traversal(&actor_ids);
    diagnostics.print_summary(label);
  });
}

#[test]
#[ignore = "10,000 control-only Actor production profile; run through actors-assurance"]
fn control_only_10k_manual_and_reactive_first_traversal() {
  run_control_only_10k_profile("ACTOR_THROUGHPUT_CONTROL_ONLY_W1", false);
}

#[test]
#[ignore = "10,000 control-only Actors with proof-saturated valid user demand; run through actors-assurance"]
fn control_only_10k_first_traversal_with_continuous_user_dispatch() {
  run_control_only_10k_profile("ACTOR_THROUGHPUT_CONTROL_ONLY_W2_PROOF_SATURATED", true);
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ProductionUserLoad {
  None,
  ProofSaturatedRemarks,
  RefTimeHeavyRouter,
}

fn run_swapout_10k_profile(label: &str, user_load: ProductionUserLoad) {
  seeded_synthetic_actor_test_ext().execute_with(|| {
    System::set_block_number(1);
    assert_synthetic_actor_genesis();
    assert_ok!(super::common::setup_deos_router_infrastructure());
    let actor_count = <Runtime as pallet_deos_actors::Config>::MaxActiveActors::get();
    let initial_balance = 10_000u128.saturating_mul(crate::EXISTENTIAL_DEPOSIT);
    let contract_steps = BoundedVec::try_from(vec![make_step(Task::SwapOut {
      asset_out: AssetKind::Local(ASSET_A),
      amount_out: AmountResolution::Fixed(crate::EXISTENTIAL_DEPOSIT),
      asset_in: AssetKind::Native,
      input_limit: InputLimit::Absolute(initial_balance),
      slippage_tolerance: Perbill::from_percent(5),
    })])
    .expect("one SwapOut Step fits");
    let (next_control_maximum, next_effect_maximum) = one_step_fifo_attempt_maxima(&contract_steps);
    let mut actor_ids = Vec::with_capacity(actor_count as usize);
    for index in 0..actor_count {
      let actor_id = create_system(
        ALICE,
        RuntimeSchedule {
          trigger: if index % 2 == 0 {
            Trigger::manual()
          } else {
            Trigger::cadenced(1)
          },
          cooldown_blocks: 0,
        },
        None,
        contract_steps.clone(),
      );
      fund_native(actor_id, initial_balance);
      if index % 2 == 0 {
        assert_ok!(Actors::manual_trigger(RuntimeOrigin::root(), actor_id));
      }
      actor_ids.push(actor_id);
    }

    let signer_pair = sr25519::Pair::from_seed(&[60u8; 32]);
    let signer = AccountId::from(signer_pair.public());
    let _ = <Balances as Currency<AccountId>>::deposit_creating(&signer, u128::MAX / 4);
    if user_load == ProductionUserLoad::RefTimeHeavyRouter {
      assert_ok!(Assets::mint(
        RuntimeOrigin::signed(ALICE),
        ASSET_A,
        polkadot_sdk::sp_runtime::MultiAddress::Id(signer.clone()),
        u128::MAX / 4,
      ));
    }
    let mut user_nonce = 0u32;
    let mut diagnostics = ProductionThroughputDiagnostics::default();
    for block in 2..=1_301u32 {
      System::set_block_number(block);
      System::reset_events();
      System::set_block_consumed_resources(Weight::zero(), 0);
      set_consensus_timestamp(
        u64::from(block).saturating_mul(primitives::ecosystem::params::ACTOR_CADENCE_TICK_MILLIS),
      );
      assert_eq!(Actors::on_initialize(block), Weight::zero());
      ensure_current_resource_state();
      let base_event_end = System::events().len();
      let user_saturation = match user_load {
        ProductionUserLoad::None => None,
        ProductionUserLoad::ProofSaturatedRemarks => Some(saturate_user_base_with_remarks(
          &signer_pair,
          &mut user_nonce,
          block,
        )),
        ProductionUserLoad::RefTimeHeavyRouter => Some(saturate_user_base_with_router_swaps(
          &signer_pair,
          &mut user_nonce,
          block,
        )),
      };
      Actors::on_idle(block, Weight::MAX);
      diagnostics.record_one_step_block(
        block,
        base_event_end,
        next_control_maximum,
        next_effect_maximum,
        user_saturation,
      );
      Actors::on_finalize(block);
      if diagnostics.progressed_actor_ids.len() == actor_ids.len() {
        break;
      }
    }
    diagnostics.assert_complete_first_traversal(&actor_ids);
    diagnostics.print_summary(label);
  });
}

#[test]
#[ignore = "10,000 Router-backed SwapOut Actor production profile; run through actors-assurance"]
fn swapout_10k_manual_and_reactive_first_traversal() {
  run_swapout_10k_profile("ACTOR_THROUGHPUT_SWAPOUT_W1", ProductionUserLoad::None);
}

#[test]
#[ignore = "10,000 Router-backed SwapOut Actors with proof-saturated valid user demand; run through actors-assurance"]
fn swapout_10k_first_traversal_with_continuous_user_dispatch() {
  run_swapout_10k_profile(
    "ACTOR_THROUGHPUT_SWAPOUT_W2_PROOF_SATURATED",
    ProductionUserLoad::ProofSaturatedRemarks,
  );
}

#[test]
#[ignore = "10,000 Router-backed SwapOut Actors with continuous RefTime-heavy valid user demand; run through actors-assurance"]
fn swapout_10k_first_traversal_with_ref_time_heavy_user_dispatch() {
  run_swapout_10k_profile(
    "ACTOR_THROUGHPUT_SWAPOUT_W3_REF_TIME_HEAVY",
    ProductionUserLoad::RefTimeHeavyRouter,
  );
}

#[test]
#[ignore = "10,000 effectful Actor production profile; run through actors-assurance"]
fn transfer_10k_manual_and_reactive_first_traversal() {
  synthetic_actor_test_ext().execute_with(|| {
    System::set_block_number(1);
    assert_synthetic_actor_genesis();
    let actor_count = <Runtime as pallet_deos_actors::Config>::MaxActiveActors::get();
    let initial_balance = 1_000u128.saturating_mul(crate::EXISTENTIAL_DEPOSIT);
    let contract_steps = transfer_contract_steps(BOB, AssetKind::Native, 1);
    let (next_control_maximum, next_effect_maximum) =
      one_step_fifo_attempt_maxima(&contract_steps);
    let mut actor_ids = Vec::with_capacity(actor_count as usize);
    for index in 0..actor_count {
      let trigger = if index % 2 == 0 {
        Trigger::manual()
      } else {
        Trigger::cadenced(1)
      };
      let actor_id = create_system(
        ALICE,
        RuntimeSchedule {
          trigger,
          cooldown_blocks: 0,
        },
        None,
        contract_steps.clone(),
      );
      fund_native(actor_id, initial_balance);
      if index % 2 == 0 {
        assert_ok!(Actors::manual_trigger(RuntimeOrigin::root(), actor_id));
      }
      actor_ids.push(actor_id);
    }
    assert_eq!(
      pallet_deos_actors::ActiveActorCount::<Runtime>::get(),
      actor_count
    );

    let mut diagnostics = ProductionThroughputDiagnostics::default();
    let mut completion_block = None;
    for block in 2..=1_301u32 {
      System::set_block_number(block);
      System::reset_events();
      System::set_block_consumed_resources(Weight::zero(), 0);
      set_consensus_timestamp(
        u64::from(block).saturating_mul(primitives::ecosystem::params::ACTOR_CADENCE_TICK_MILLIS),
      );
      assert_eq!(Actors::on_initialize(block), Weight::zero());
      ensure_current_resource_state();
      let base_event_end = System::events().len();
      Actors::on_idle(block, Weight::MAX);
      diagnostics.record_one_step_block(
        block,
        base_event_end,
        next_control_maximum,
        next_effect_maximum,
        None,
      );
      Actors::on_finalize(block);
      if diagnostics.progressed_actor_ids.len() == actor_ids.len() {
        completion_block = Some(block);
        break;
      }
    }
    diagnostics.assert_complete_first_traversal(&actor_ids);
    diagnostics.print_summary("ACTOR_THROUGHPUT_W1");
    assert_eq!(diagnostics.cadenced_occurrences(), 9_997);
    let limits = crate::configs::BlockResourceBudgetValue::get().limits();
    println!(
      "CONTROL_SWEEP_W1 control={:?} shared={:?} actor_base={:?} user_base={:?} completion_block={:?}",
      limits.actor_control(),
      limits.shared_economic(),
      limits.actor_base_turn(),
      limits.user_base_turn(),
      completion_block,
    );
  });
}

#[test]
#[ignore = "10,000 effectful Actors with proof-saturated valid user demand; run through actors-assurance"]
fn transfer_10k_first_traversal_with_continuous_user_dispatch() {
  synthetic_actor_test_ext().execute_with(|| {
    System::set_block_number(1);
    assert_synthetic_actor_genesis();
    let actor_count = <Runtime as pallet_deos_actors::Config>::MaxActiveActors::get();
    let initial_balance = 1_000u128.saturating_mul(crate::EXISTENTIAL_DEPOSIT);
    let contract_steps = transfer_contract_steps(BOB, AssetKind::Native, 1);
    let (next_control_maximum, next_effect_maximum) = one_step_fifo_attempt_maxima(&contract_steps);
    let mut actor_ids = Vec::with_capacity(actor_count as usize);
    for index in 0..actor_count {
      let actor_id = create_system(
        ALICE,
        RuntimeSchedule {
          trigger: if index % 2 == 0 {
            Trigger::manual()
          } else {
            Trigger::cadenced(1)
          },
          cooldown_blocks: 0,
        },
        None,
        contract_steps.clone(),
      );
      fund_native(actor_id, initial_balance);
      if index % 2 == 0 {
        assert_ok!(Actors::manual_trigger(RuntimeOrigin::root(), actor_id));
      }
      actor_ids.push(actor_id);
    }

    let signer_pair = sr25519::Pair::from_seed(&[58u8; 32]);
    let signer = AccountId::from(signer_pair.public());
    let _ = <Balances as Currency<AccountId>>::deposit_creating(&signer, 1_000_000_000_000_000_000);
    let mut user_nonce = 0u32;
    let mut diagnostics = ProductionThroughputDiagnostics::default();
    let mut completion_block = None;
    for block in 2..=1_301u32 {
      System::set_block_number(block);
      System::reset_events();
      System::set_block_consumed_resources(Weight::zero(), 0);
      set_consensus_timestamp(
        u64::from(block).saturating_mul(primitives::ecosystem::params::ACTOR_CADENCE_TICK_MILLIS),
      );
      assert_eq!(Actors::on_initialize(block), Weight::zero());
      ensure_current_resource_state();
      let base_event_end = System::events().len();
      let user_saturation = saturate_user_base_with_remarks(&signer_pair, &mut user_nonce, block);
      let after_user = Actors::block_resource_state().expect("mixed block state exists");
      assert_ne!(after_user.usage().user_dispatch_used(), Weight::zero());
      Actors::on_idle(block, Weight::MAX);
      diagnostics.record_one_step_block(
        block,
        base_event_end,
        next_control_maximum,
        next_effect_maximum,
        Some(user_saturation),
      );
      Actors::on_finalize(block);
      if diagnostics.progressed_actor_ids.len() == actor_ids.len() {
        completion_block = Some(block);
        break;
      }
    }
    let missing_manual = actor_ids
      .iter()
      .step_by(2)
      .filter(|actor_id| !diagnostics.progressed_actor_ids.contains(actor_id))
      .count();
    let missing_reactive = actor_ids
      .iter()
      .skip(1)
      .step_by(2)
      .filter(|actor_id| !diagnostics.progressed_actor_ids.contains(actor_id))
      .count();
    assert_eq!(
      diagnostics.progressed_actor_ids.len(),
      actor_ids.len(),
      "missing Manual={missing_manual}, reactive={missing_reactive}"
    );
    diagnostics.assert_complete_first_traversal(&actor_ids);
    diagnostics.print_summary("ACTOR_THROUGHPUT_W2_PROOF_SATURATED");
    let limits = crate::configs::BlockResourceBudgetValue::get().limits();
    println!(
      "CONTROL_SWEEP control={:?} shared={:?} actor_base={:?} user_base={:?} completion_block={:?}",
      limits.actor_control(),
      limits.shared_economic(),
      limits.actor_base_turn(),
      limits.user_base_turn(),
      completion_block,
    );
  });
}

#[test]
#[ignore = "mixed 10,000-Actor production throughput profile"]
fn mixed_9500_transfer_400_swapout_100_control_first_traversal() {
  seeded_synthetic_actor_test_ext().execute_with(|| {
    System::set_block_number(1);
    assert_synthetic_actor_genesis();
    assert_ok!(super::common::setup_deos_router_infrastructure());
    let actor_count = <Runtime as pallet_deos_actors::Config>::MaxActiveActors::get();
    let initial_balance = 10_000u128.saturating_mul(crate::EXISTENTIAL_DEPOSIT);
    let transfer_steps = transfer_contract_steps(BOB, AssetKind::Native, 1);
    let swap_steps = BoundedVec::try_from(vec![make_step(Task::SwapOut {
      asset_out: AssetKind::Local(ASSET_A),
      amount_out: AmountResolution::Fixed(crate::EXISTENTIAL_DEPOSIT),
      asset_in: AssetKind::Native,
      input_limit: InputLimit::Absolute(initial_balance),
      slippage_tolerance: Perbill::from_percent(5),
    })])
    .expect("one SwapOut Step fits");
    let control_steps = BoundedVec::try_from(vec![make_step(Task::StopCycle)])
      .expect("one control Step fits");
    let (next_control_maximum, transfer_effect_maximum) =
      one_step_fifo_attempt_maxima(&transfer_steps);
    let (swap_control_maximum, swap_effect_maximum) =
      one_step_fifo_attempt_maxima(&swap_steps);
    assert_eq!(next_control_maximum, swap_control_maximum);
    let next_effect_maximum = transfer_effect_maximum.max(swap_effect_maximum);
    let mut actor_ids = Vec::with_capacity(actor_count as usize);
    let mut transfer_ids = BTreeSet::new();
    let mut swap_ids = BTreeSet::new();
    let mut control_ids = BTreeSet::new();
    for index in 0..actor_count {
      let steps = if index < 9_500 {
        transfer_steps.clone()
      } else if index < 9_900 {
        swap_steps.clone()
      } else {
        control_steps.clone()
      };
      let actor_id = create_system(
        ALICE,
        RuntimeSchedule {
          trigger: if index % 2 == 0 {
            Trigger::manual()
          } else {
            Trigger::cadenced(1)
          },
          cooldown_blocks: 0,
        },
        None,
        steps,
      );
      fund_native(actor_id, initial_balance);
      if index % 2 == 0 {
        assert_ok!(Actors::manual_trigger(RuntimeOrigin::root(), actor_id));
      }
      if index < 9_500 {
        transfer_ids.insert(actor_id);
      } else if index < 9_900 {
        swap_ids.insert(actor_id);
      } else {
        control_ids.insert(actor_id);
      }
      actor_ids.push(actor_id);
    }
    assert_eq!(
      (transfer_ids.len(), swap_ids.len(), control_ids.len()),
      (9_500, 400, 100)
    );

    let signer_pair = sr25519::Pair::from_seed(&[59u8; 32]);
    let signer = AccountId::from(signer_pair.public());
    let _ = <Balances as Currency<AccountId>>::deposit_creating(
      &signer,
      1_000_000_000_000_000_000,
    );
    let mut user_nonce = 0u32;
    let mut diagnostics = ProductionThroughputDiagnostics::default();
    let mut completion_block = None;
    for block in 2..=1_301u32 {
      System::set_block_number(block);
      System::reset_events();
      System::set_block_consumed_resources(Weight::zero(), 0);
      set_consensus_timestamp(
        u64::from(block).saturating_mul(primitives::ecosystem::params::ACTOR_CADENCE_TICK_MILLIS),
      );
      assert_eq!(Actors::on_initialize(block), Weight::zero());
      ensure_current_resource_state();
      let base_event_end = System::events().len();
      let user_saturation =
        saturate_user_base_with_remarks(&signer_pair, &mut user_nonce, block);
      Actors::on_idle(block, Weight::MAX);
      diagnostics.record_one_step_block(
        block,
        base_event_end,
        next_control_maximum,
        next_effect_maximum,
        Some(user_saturation),
      );
      Actors::on_finalize(block);
      if diagnostics.progressed_actor_ids.len() == actor_ids.len() {
        completion_block = Some(block);
        break;
      }
    }
    diagnostics.assert_complete_first_traversal(&actor_ids);
    diagnostics.print_summary("ACTOR_THROUGHPUT_MIXED_9500_400_100_W2");
    assert_eq!(diagnostics.cadenced_occurrences(), 9_998);
    assert!(
      completion_block.is_some_and(|block| block <= 1_301),
      "all 10,000 Actors must complete first traversal within the measured horizon"
    );
    let progressed = diagnostics
      .samples
      .iter()
      .flat_map(|sample| sample.progressed_actor_ids.iter())
      .copied()
      .collect::<BTreeSet<_>>();
    let transfer_commits = progressed.intersection(&transfer_ids).count();
    let swap_commits = progressed.intersection(&swap_ids).count();
    let control_commits = progressed.intersection(&control_ids).count();
    assert_eq!((transfer_commits, swap_commits, control_commits), (9_500, 400, 100));
    println!(
      "ACTOR_MIXED_REPORT_V1 {{\"completionBlock\":{},\"transferCommits\":{transfer_commits},\"swapOutCommits\":{swap_commits},\"controlCommits\":{control_commits},\"failedSteps\":0}}",
      completion_block.unwrap_or_default(),
    );
  });
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn mixed_class_paused_scheduler_preserves_fifo_and_real_fees() {
  run_mixed_class_paused_scheduler_contract(1);
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn mixed_class_recurring_scheduler_preserves_fifo_and_real_fees() {
  run_mixed_class_paused_scheduler_contract(5);
}

#[cfg(feature = "benchmark-authority-scaffolding")]
fn run_mixed_class_paused_scheduler_contract(cycles: u32) {
  synthetic_actor_test_ext().execute_with(|| {
    System::set_block_number(1);
    assert_synthetic_actor_genesis();
    assert!(pallet_deos_actors::UserCreationEnabled::<Runtime>::get());
    let paused = setup_inert_actors(3, 1_000 * crate::EXISTENTIAL_DEPOSIT);
    System::set_block_number(2);
    set_consensus_timestamp(2 * primitives::ecosystem::params::ACTOR_CADENCE_TICK_MILLIS);
    for &id in &paused {
      assert_ok!(Actors::pause_actor(RuntimeOrigin::root(), id));
    }
    let paused_before = paused.iter().map(|id| (
      Actors::active_actor_state(*id), Actors::actor_processes(*id), native_balance(&actor_account(*id)),
    )).collect::<Vec<_>>();
    let fee_sink = <Runtime as pallet_deos_actors::Config>::FeeSink::get();
    let sink_before = native_balance(&fee_sink);
    let owner_before = native_balance(&ALICE);
    let creation_fee = <Runtime as pallet_deos_actors::Config>::ActorCreationFee::get();
    let floor = <Runtime as pallet_deos_actors::Config>::MinUserBalance::get();
    let steps: RuntimeContractSteps = vec![make_step(Task::StopCycle)].try_into().unwrap();
    let mut ids = Vec::new();
    let mut user_fees = alloc::collections::BTreeMap::new();
    let mut holds = alloc::collections::BTreeMap::new();
    for index in 0..8 {
      let id = Actors::next_actor_id();
      if index % 2 == 0 {
        assert_ok!(Actors::create_system_actor(RuntimeOrigin::root(), ALICE, Mutability::Mutable, inert_timer_contract()));
      } else {
        prefund_active_user_creation(&ALICE, &steps);
        assert_ok!(Actors::create_user_actor(RuntimeOrigin::signed(ALICE), Mutability::Mutable,
          user_active_contract(Schedule { trigger: Trigger::cadenced(1), cooldown_blocks: 0 }, None, steps.clone())));
        let quote = Actors::actor_cost_quote(id).unwrap();
        assert_eq!(quote.actor_type, ActorType::User);
        assert_eq!(quote.creation_fee, creation_fee);
        let trigger = quote.prospective_trigger_fee.unwrap().fee;
        let pipeline = quote.prospective_pipeline_fee.unwrap().total_fee;
        assert!(creation_fee > 0 && trigger > 0 && pipeline > 0);
        assert_eq!(quote.maximum_next_action_fee.maximum_effect_fee, 0);
        // Fixture setup prefunds one Pipeline; back the remaining cycles and every Trigger.
        fund_native(id, u128::from(cycles) * trigger + u128::from(cycles - 1) * pipeline);
        assert!(native_balance(&actor_account(id)) >= floor + u128::from(cycles) * (trigger + pipeline));
        user_fees.insert(id, (trigger, pipeline));
        holds.insert(id, actor_state_hold_total(id));
      }
      assert_eq!(Actors::active_actor_state(id).unwrap().identity.last_control_mutation_block, 2);
      ids.push(id);
    }
    let count_active = || pallet_deos_actors::ActorSemanticStates::<Runtime>::iter_values()
      .filter(|state| matches!(state, pallet_deos_actors::ActorSemanticState::Active(_))).count();
    assert_eq!(count_active(), 11);
    assert_eq!(pallet_deos_actors::ActorProcesses::<Runtime>::iter_keys().count(), 11);
    let creation_total = creation_fee * user_fees.len() as u128;
    assert_eq!(native_balance(&fee_sink), sink_before + creation_total);
    let owner_after_setup = native_balance(&ALICE);
    assert_eq!(owner_before - owner_after_setup, creation_total + holds.values().sum::<u128>());
    let before_balances = ids.iter().map(|id| (*id, native_balance(&actor_account(*id)))).collect::<alloc::collections::BTreeMap<_, _>>();
    let issuance = Balances::total_issuance();
    let mut completed = Vec::new();
    let mut publications = alloc::collections::BTreeMap::new();
    // One publication per Tick and B+1: five complete eight-Actor rounds end at B43.
    let last_block = 3 + cycles * ids.len() as u32;
    for block in 3..=last_block {
      System::set_block_number(block);
      System::reset_events();
      Actors::on_initialize(block);
      run_current_idle(Weight::MAX);
      Actors::on_finalize(block);
      let mut distinct = alloc::collections::BTreeSet::new();
      for record in System::events() {
        if let RuntimeEvent::Actors(Event::CycleSummary { actor_id, cycle_nonce, outcomes, .. }) = record.event {
          assert_eq!(Some(&actor_id), ids.get(completed.len() % ids.len()), "class-neutral canonical FIFO across recurrence");
          assert_eq!(cycle_nonce, 1 + (completed.len() / ids.len()) as u64);
          assert!(distinct.insert(actor_id), "Q1 forbids a second Step in one block");
          assert!(publications.remove(&actor_id).is_some_and(|at| at < block), "each Cycle consumes its own earlier paid-readiness publication (B+1)");
          assert_eq!(outcomes, pallet_deos_actors::OutcomeTotals { executed_steps: 1, ..Default::default() });
          completed.push(actor_id);
        }
      }
      let mut cycle_debits = 0u128;
      for &id in &ids {
        let state = Actors::active_actor_state(id).expect("funded mixed Actor survives");
        let done = completed.iter().filter(|&&completed_id| completed_id == id).count() as u32;
        assert_cadenced_pressure_actor(id, done);
        if let Some(node) = Actors::service_nodes(id) {
          assert_eq!(node.eligible_from, block + 1);
          publications.insert(id, block);
        }
        let debit = if let Some(&(trigger, pipeline)) = user_fees.get(&id) {
          assert_eq!(actor_state_hold_total(id), holds[&id]);
          u128::from(done) * (trigger + pipeline) + if state.hot.pending_signal { trigger } else { 0 }
        } else { 0 };
        assert_eq!(before_balances[&id] - native_balance(&state.identity.sovereign_account), debit,
          "Trigger latch and Pipeline completion have independent exact fee owners");
        cycle_debits += debit;
      }
      assert_eq!(native_balance(&fee_sink), sink_before + creation_total + cycle_debits);
      assert_eq!(native_balance(&ALICE), owner_after_setup);
      assert_eq!(Balances::total_issuance(), issuance);
      assert_eq!(count_active(), 11);
      assert_eq!(pallet_deos_actors::ActorProcesses::<Runtime>::iter_keys().count(), 11);
      for (index, &id) in paused.iter().enumerate() {
        assert_eq!((Actors::active_actor_state(id), Actors::actor_processes(id), native_balance(&actor_account(id))), paused_before[index]);
        assert!(Actors::service_nodes(id).is_none());
        assert!(Actors::deadline_handles(id).is_none());
        assert!(pallet_deos_actors::TriggerDeadlineHandles::<Runtime>::get(id).is_none());
      }
      let snapshot = Actors::finalized_block_resource_telemetry().unwrap();
      assert_eq!(snapshot.block_number(), block);
      assert!(!snapshot.optional_actor_work_halted());
      assert_eq!(snapshot.usage().actor_effect_used(), Weight::zero());
    }
    let expected = (0..cycles).flat_map(|_| ids.iter().copied()).collect::<Vec<_>>();
    assert_eq!(completed, expected);
    for &id in &ids {
      assert_cadenced_pressure_actor(id, cycles);
    }
    println!("MIXED_CLASS_PAUSED active=8 users=4 systems=4 paused=3 driver_blocks={} completed={} rounds={} creation_fees={} cycle_fees={} custody_and_paused_preserved=true",
      last_block - 2, completed.len(), cycles, creation_total,
      u128::from(cycles) * user_fees.values().map(|(trigger, pipeline)| trigger + pipeline).sum::<u128>());
    #[cfg(feature = "try-runtime")]
    assert_ok!(Actors::try_state(System::block_number()));
  });
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
#[ignore] // Opt-in model stress: cargo test --release --features benchmark-authority-scaffolding stress_10k_actors_queue_scheduler -- --ignored
fn stress_10k_actors_queue_scheduler() {
  synthetic_actor_test_ext().execute_with(|| {
    System::set_block_number(1);
    let num_blocks = 2_500u32;
    let initial_balance: u128 = 1_000 * crate::EXISTENTIAL_DEPOSIT;
    let max_active = <Runtime as pallet_deos_actors::Config>::MaxActiveActors::get() as u64;
    assert_synthetic_actor_genesis();
    // Retain paused synthetic actors to validate mixed ready/non-ready fairness
    // at the active cap without removing sealed reference genesis identities.
    let paused_ids = setup_inert_actors(3, initial_balance);
    for id in paused_ids {
      age_fixture_control_clock(id);
      assert_ok!(Actors::pause_actor(RuntimeOrigin::root(), id));
    }
    let active_before = pallet_deos_actors::ActorControlLocators::<Runtime>::iter_keys().count() as u64;
    assert!(
      active_before < max_active,
      "Test precondition failed: active_before={} must be < max_active={}",
      active_before,
      max_active,
    );
    let actor_count = max_active - active_before;
    let actor_ids = setup_mixed_inert_actors(actor_count, initial_balance);
    assert_eq!(actor_ids.len(), actor_count as usize);
    let active_after = pallet_deos_actors::ActorControlLocators::<Runtime>::iter_keys().count() as u64;
    assert_eq!(
      active_after, max_active,
      "ActiveActors must be saturated to max capacity",
    );
    let diag = run_blocks_with_diagnostics(&actor_ids, num_blocks, Weight::MAX);
    // All stress actors must execute at least once
    let zero_actors: alloc::vec::Vec<u64> = actor_ids
      .iter()
      .filter(|&&id| *diag.actor_cycle_counts.get(&id).unwrap_or(&0) == 0)
      .copied()
      .collect();
    assert!(
      zero_actors.is_empty(),
      "Starvation: {} stress actors never executed (first 10: {:?})",
      zero_actors.len(),
      &zero_actors[..zero_actors.len().min(10)],
    );
    // User and System actors have materially different fee envelopes, so fairness is
    // assessed within each equally funded class rather than by comparing their throughput.
    for (parity, class_name) in [(0usize, "System"), (1usize, "User")] {
      let nonces: alloc::vec::Vec<u32> = actor_ids
        .iter()
        .enumerate()
        .filter(|(index, _)| index % 2 == parity)
        .map(|(_, id)| *diag.actor_cycle_counts.get(id).unwrap_or(&0))
        .collect();
      let min_nonce = *nonces.iter().min().expect("class is nonempty");
      let max_nonce = *nonces.iter().max().expect("class is nonempty");
      let nonce_spread = max_nonce - min_nonce;
      assert!(
        nonce_spread <= 3,
        "{class_name} FIFO fairness spread {nonce_spread} exceeds 3 (min={min_nonce}, max={max_nonce})",
      );
    }
    // MaxExecutionsPerBlock is a count ceiling, not a throughput promise. The measured
    // two-dimensional Weight envelope controls actual service; saturation evidence therefore
    // requires bounded execution, complete first traversal, and fairness rather than utilization
    // against an unreachable count-only maximum.
    let execution_ceiling = <Runtime as pallet_deos_actors::Config>::MaxExecutionsPerBlock::get();
    assert!(
      diag.max_per_block <= execution_ceiling,
      "Per-block executions {} exceeds MaxExecutionsPerBlock={execution_ceiling}",
      diag.max_per_block,
    );
    let total_executions: u32 = diag.actor_cycle_counts.values().sum();
    assert!(
      u64::from(total_executions) >= actor_count,
      "Total executions {total_executions} must cover the complete {actor_count}-actor traversal",
    );
    assert_core_stability(&actor_ids, &diag);
  });
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn dust_attack_min_balance_actors_preserve_scheduler_stability() {
  seeded_test_ext().execute_with(|| {
    let min_balance = <Runtime as pallet_deos_actors::Config>::MinUserBalance::get();
    let actor_count = 96u32;
    let baseline_active = pallet_deos_actors::ActorSemanticStates::<Runtime>::iter_keys().count();
    let mut actor_ids = Vec::new();
    for i in 0..actor_count {
      let mut owner_bytes = [0u8; 32];
      owner_bytes[0] = (i & 0xFF) as u8;
      owner_bytes[31] = ((i + 17) & 0xFF) as u8;
      let owner = crate::AccountId::from(owner_bytes);
      let _ = <Balances as Currency<crate::AccountId>>::deposit_creating(
        &owner,
        min_balance.saturating_mul(20),
      );
      let schedule = Schedule {
        trigger: Trigger::cadenced(1),
        cooldown_blocks: 0,
      };
      let actor_id = create_user(
        owner.clone(),
        schedule,
        None,
        transfer_contract_steps(owner, AssetKind::Native, 1),
      );
      let sovereign = actor_account(actor_id);
      let _ = <Balances as Currency<crate::AccountId>>::deposit_creating(
        &sovereign,
        min_balance.saturating_mul(10),
      );
      actor_ids.push(actor_id);
    }
    let initial_active = pallet_deos_actors::ActorSemanticStates::<Runtime>::iter_keys().count();
    assert_eq!(initial_active, baseline_active + actor_count as usize);
    for block in 1..=32u32 {
      System::set_block_number(block);
      run_idle(Weight::MAX);
    }
    let final_active = pallet_deos_actors::ActorSemanticStates::<Runtime>::iter_keys().count();
    let progressed = actor_ids
      .iter()
      .filter(|id| {
        Actors::active_actor_state(**id)
          .map(|state| state.identity.cycle_nonce > 0)
          .unwrap_or(true)
      })
      .count();
    assert!(
      progressed > 0,
      "Scheduler should execute or terminally close at least some dust actors"
    );
    assert!(
      final_active > 0,
      "Dust load must not collapse scheduler to zero active actors"
    );
    assert!(
      final_active <= initial_active,
      "Active actors cannot increase without new creations"
    );
  });
}

#[test]
fn fee_ingress_updates_live_available_balance_exactly_once() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    // A Mutable System actor with an accepting funding policy and a
    // Native-tracking plan: exactly one certified ingress notification must
    // accumulate exactly `amount`, never `2 * amount` from a duplicate
    // submission of the same movement.
    let tracking_plan =
      pallet_deos_actors::ContractSteps::<Runtime>::try_from(vec![pallet_deos_actors::Step {
        precondition: None,
        task: pallet_deos_actors::Task::Transfer {
          to: BOB,
          asset: AssetKind::Native,
          amount: pallet_deos_actors::AmountResolution::Percent(
            polkadot_sdk::sp_runtime::Perbill::from_percent(100),
          ),
        },
        on_error: pallet_deos_actors::StepErrorPolicy::AbortCycle,
      }])
      .expect("tracking plan fits");
    let actor_id = create_system(ALICE, manual_schedule(), None, tracking_plan);
    assert_ok!(update_actor_contract_partial!(
      RuntimeOrigin::root(),
      actor_id,
      FundingSourcePolicy::AnyVerifiedIngress,
    ));
    let amount = crate::EXISTENTIAL_DEPOSIT.saturating_mul(3);
    let payer = BOB;
    let instance = Actors::active_actor_state(actor_id).expect("Actors exists");
    assert_ok!(<Balances as Currency<crate::AccountId>>::transfer(
      &payer,
      &instance.identity.sovereign_account,
      amount,
      polkadot_sdk::frame_support::traits::ExistenceRequirement::AllowDeath,
    ));
    // One certified notification (the exact ingress the FeeCollector emits).
    assert_ok!(Actors::notify_address_event(
      actor_id,
      AssetKind::Native,
      amount,
      &payer,
    ));
    assert_eq!(
      native_balance(&instance.identity.sovereign_account),
      amount,
      "one certified ingress must credit exactly amount, never 2 * amount"
    );
  });
}

#[test]
fn fee_collector_charge_leaves_the_single_cadence_placement_unchanged() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let fee_sink_id = primitives::ecosystem::actor_ids::FEE_SINK_ACTORS_ID;
    let fee_sink = crate::Actors::sovereign_account_id_system(fee_sink_id);
    let amount = crate::EXISTENTIAL_DEPOSIT;
    let payer = BOB;
    assert_ok!(TmctolFeeCollector::collect_fee(
      &payer,
      &fee_sink,
      AssetKind::Native,
      amount,
    ));
    let hot = Actors::actor_hot(fee_sink_id).expect("Fee Sink hot state");
    assert!(!hot.pending_signal);
    assert!(hot.queue_ticket.is_none());
    assert!(hot.wakeup_pointer.is_none());
    assert!(
      hot.trigger_wakeup_pointer.is_some(),
      "cadence remains the sole Trigger placement"
    );
  });
}

#[test]
fn fee_collector_noop_zero_emits_no_ingress() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let fee_sink_id = primitives::ecosystem::actor_ids::FEE_SINK_ACTORS_ID;
    let fee_sink = crate::Actors::sovereign_account_id_system(fee_sink_id);
    let events_before = System::event_count();
    assert_ok!(TmctolFeeCollector::collect_fee(
      &BOB,
      &fee_sink,
      AssetKind::Native,
      0,
    ));
    assert_eq!(
      System::event_count(),
      events_before,
      "zero/no-op collection must emit no ingress events"
    );
    let hot = Actors::actor_hot(fee_sink_id).expect("Fee Sink remains active");
    assert!(!hot.pending_signal);
    assert!(hot.queue_ticket.is_none());
    assert!(hot.wakeup_pointer.is_none());
    assert!(
      hot.trigger_wakeup_pointer.is_some(),
      "cadence remains armed"
    );
  });
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn user_close_preserves_public_preimage_hold_and_producer() {
  use codec::MaxEncodedLen;
  use polkadot_sdk::frame_support::traits::{StorageInfoTrait, VariantCount};
  use polkadot_sdk::sp_runtime::traits::Hash;
  use polkadot_sdk::{frame_system, pallet_balances, pallet_preimage, pallet_session, pallet_xcm};
  // The representation bound includes currently disabled producer reasons. Changing these
  // bindings reopens the reachable currency geometry instead of fabricating those holds.
  assert_eq!(<RuntimeHoldReason as VariantCount>::VARIANT_COUNT, 4);
  assert_eq!(RuntimeHoldReason::max_encoded_len(), 2);
  let session_deposit: Balance = <Runtime as pallet_session::Config>::KeyDeposit::get();
  assert_eq!(session_deposit, 0);
  fn alias_disabled<
    T: pallet_xcm::Config<
        AuthorizedAliasConsideration = polkadot_sdk::frame_support::traits::Disabled,
      >,
  >() {
  }
  alias_disabled::<Runtime>();

  // FRAME's size consumer includes the hashed suffix and value, excluding the 32-byte prefix.
  // The record/key/metadata sizes below are distinct from trie witnesses and PoV estimates.
  let holds_info = pallet_balances::Holds::<Runtime>::storage_info()
    .pop()
    .unwrap();
  let account_info = frame_system::Account::<Runtime>::storage_info()
    .pop()
    .unwrap();
  assert_eq!(holds_info.prefix.len(), 32);
  assert_eq!(account_info.prefix.len(), 32);
  assert_eq!(holds_info.max_values, None);
  assert_eq!(account_info.max_values, None);
  assert_eq!(holds_info.max_size, Some(121));
  assert_eq!(account_info.max_size, Some(128));

  for dormant in [false, true] {
    for last_slot in [false, true] {
      seeded_synthetic_actor_test_ext().execute_with(|| {
        System::set_block_number(1);
        let bytes = vec![0xa5; 64];
        let hash = <Runtime as frame_system::Config>::Hashing::hash(&bytes);
        assert_ok!(crate::Preimage::note_preimage(
          RuntimeOrigin::signed(ALICE),
          bytes
        ));
        let preimage_reason = RuntimeHoldReason::Preimage(pallet_preimage::HoldReason::Preimage);
        let peer_amount = Balances::balance_on_hold(&preimage_reason, &ALICE);
        assert!(peer_amount > 0);
        let producer = pallet_preimage::RequestStatusFor::<Runtime>::get(hash).encode();
        let payload = pallet_preimage::PreimageFor::<Runtime>::get((hash, 64)).encode();
        let target = create_user(
          ALICE,
          manual_schedule(),
          None,
          transfer_contract_steps(BOB, AssetKind::Native, 1),
        );
        let peer = (!last_slot).then(|| {
          create_user(
            ALICE,
            manual_schedule(),
            None,
            transfer_contract_steps(CHARLIE, AssetKind::Native, 1),
          )
        });
        if dormant {
          assert_ok!(Actors::deactivate_actor(
            RuntimeOrigin::signed(ALICE),
            target
          ));
        }
        let actor_reason = RuntimeHoldReason::Actors(pallet_deos_actors::HoldReason::ActorState);
        let holds = pallet_balances::Holds::<Runtime>::get(ALICE);
        assert_eq!(holds.len(), 2);
        assert_eq!(holds[0].id, preimage_reason);
        assert_eq!(holds[1].id, actor_reason);
        assert_eq!(holds.encoded_size(), 37);
        assert_eq!(
          pallet_balances::Holds::<Runtime>::hashed_key_for(ALICE).len(),
          80
        );
        fn value_bound<T: MaxEncodedLen>(_: &T) -> usize {
          T::max_encoded_len()
        }
        assert_eq!(value_bound(&holds), 73);
        let account = System::account(ALICE);
        assert_eq!(account.encoded_size(), 80);
        assert_eq!(value_bound(&account), 80);
        assert_eq!(
          frame_system::Account::<Runtime>::hashed_key_for(ALICE).len(),
          80
        );
        assert_eq!(
          holds_info.max_size.unwrap() as usize,
          pallet_balances::Holds::<Runtime>::hashed_key_for(ALICE).len() - holds_info.prefix.len()
            + value_bound(&holds)
        );
        assert_eq!(
          account_info.max_size.unwrap() as usize,
          frame_system::Account::<Runtime>::hashed_key_for(ALICE).len() - account_info.prefix.len()
            + value_bound(&account)
        );
        assert_ok!(Actors::close_actor(RuntimeOrigin::signed(ALICE), target));
        assert!(Actors::actor_state_hold(target).is_none());
        assert_eq!(
          Balances::balance_on_hold(&preimage_reason, &ALICE),
          peer_amount
        );
        assert_eq!(
          pallet_preimage::RequestStatusFor::<Runtime>::get(hash).encode(),
          producer
        );
        assert_eq!(
          pallet_preimage::PreimageFor::<Runtime>::get((hash, 64)).encode(),
          payload
        );
        assert_eq!(
          pallet_balances::Holds::<Runtime>::get(ALICE).len(),
          if last_slot { 1 } else { 2 }
        );
        if let Some(peer) = peer {
          assert!(Balances::balance_on_hold(&actor_reason, &ALICE) > 0);
          assert_ok!(Actors::close_actor(RuntimeOrigin::signed(ALICE), peer));
        }
        assert_eq!(Balances::balance_on_hold(&actor_reason, &ALICE), 0);
        assert_eq!(pallet_balances::Holds::<Runtime>::get(ALICE).len(), 1);
        assert_ok!(crate::Preimage::unnote_preimage(
          RuntimeOrigin::signed(ALICE),
          hash
        ));
        assert_eq!(Balances::balance_on_hold(&preimage_reason, &ALICE), 0);
        assert!(pallet_balances::Holds::<Runtime>::get(ALICE).is_empty());
        assert!(!pallet_balances::Holds::<Runtime>::contains_key(ALICE));
      });
    }
  }
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn user_close_at_minimum_free_balance_preserves_native_account() {
  for dormant in [false, true] {
    for last_slot in [false, true] {
      for extra_provider in [false, true] {
        seeded_synthetic_actor_test_ext().execute_with(|| {
          System::set_block_number(1);
          if extra_provider {
            // Seed a host reference; the following transfer and Close use actual dispatch.
            System::inc_providers(&ALICE);
          }
          let target = create_user(
            ALICE,
            manual_schedule(),
            None,
            transfer_contract_steps(BOB, AssetKind::Native, 1),
          );
          let sovereign = actor_account(target);
          let peer = (!last_slot).then(|| {
            create_user(
              ALICE,
              manual_schedule(),
              None,
              transfer_contract_steps(CHARLIE, AssetKind::Native, 1),
            )
          });
          if dormant {
            assert_ok!(Actors::deactivate_actor(
              RuntimeOrigin::signed(ALICE),
              target
            ));
          }
          let released = actor_state_hold_total(target);
          let reason = RuntimeHoldReason::Actors(pallet_deos_actors::HoldReason::ActorState);
          let held_before = Balances::balance_on_hold(&reason, &ALICE);
          assert!(released >= crate::EXISTENTIAL_DEPOSIT);
          assert_eq!(System::providers(&ALICE), 1 + u32::from(extra_provider));
          assert_eq!(System::consumers(&ALICE), 1);

          // A sole provider retains ED; an additional host reference permits zero free balance.
          assert_ok!(Balances::transfer_all(
            RuntimeOrigin::signed(ALICE),
            BOB.into(),
            false,
          ));
          assert_eq!(
            Balances::free_balance(ALICE),
            if extra_provider {
              0
            } else {
              crate::EXISTENTIAL_DEPOSIT
            },
          );
          let mut expected_account = System::account(ALICE);
          expected_account.data.free += released;
          expected_account.data.reserved -= released;
          expected_account.consumers = u32::from(!last_slot);
          expected_account.providers += u32::from(extra_provider);
          let issuance = Balances::total_issuance();
          let custody = Balances::free_balance(&sovereign);
          let fee_sink = Actors::sovereign_account_id_system(
            primitives::ecosystem::actor_ids::FEE_SINK_ACTORS_ID,
          );
          let fee_sink_balance = Balances::free_balance(&fee_sink);
          let events_before = System::events();

          assert_ok!(Actors::close_actor(RuntimeOrigin::signed(ALICE), target));
          assert!(polkadot_sdk::frame_system::Account::<Runtime>::contains_key(ALICE));
          assert_eq!(System::account(ALICE), expected_account);
          let mut expected_events = Vec::new();
          if extra_provider && last_slot {
            expected_events.push(RuntimeEvent::Balances(
              polkadot_sdk::pallet_balances::Event::Endowed {
                account: ALICE,
                free_balance: released,
              },
            ));
          }
          expected_events.extend([
            RuntimeEvent::Balances(polkadot_sdk::pallet_balances::Event::Released {
              reason,
              who: ALICE,
              amount: released,
            }),
            RuntimeEvent::Actors(Event::ActorClosed {
              actor_id: target,
              reason: CloseReason::OwnerInitiated,
            }),
          ]);
          assert_eq!(
            Balances::balance_on_hold(&reason, &ALICE),
            held_before - released
          );
          assert_eq!(Balances::total_issuance(), issuance);
          assert_eq!(Balances::free_balance(&sovereign), custody);
          assert_eq!(Balances::free_balance(&fee_sink), fee_sink_balance);
          assert!(Actors::actor_identity(target).is_none());
          assert!(Actors::actor_state_hold(target).is_none());
          if let Some(peer) = peer {
            assert!(Actors::actor_identity(peer).is_some());
            assert_eq!(actor_state_hold_total(peer), held_before - released);
          }
          let events_after = System::events();
          assert_eq!(events_after[..events_before.len()], events_before);
          assert_eq!(
            events_after[events_before.len()..]
              .iter()
              .map(|record| record.event.clone())
              .collect::<Vec<_>>(),
            expected_events,
          );
        });
      }
    }
  }
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn native_currency_release_committed_root_proof_has_two_key_inventory() {
  use polkadot_sdk::{
    frame_support::{
      storage::{TransactionOutcome, with_transaction},
      traits::fungible::MutateHold,
    },
    sp_core::{Blake2Hasher, H256},
    sp_runtime::{StateVersion, traits::Hash},
    sp_trie::{LayoutV1, delta_trie_root, recorder::Recorder},
  };

  fn native_hooks<
    T: polkadot_sdk::frame_system::Config<OnNewAccount = (), OnKilledAccount = ()>,
  >() {
  }
  native_hooks::<Runtime>();
  for (zero_free, preimage, materialized_prefix) in [
    (false, true, false),
    (true, false, false),
    (false, true, true),
    (true, false, true),
  ] {
    let mut ext = seeded_synthetic_actor_test_ext();
    let (actor, released, reason, issuance) = ext.execute_with(|| {
      System::set_block_number(1);
      if zero_free {
        // A seeded extra host reference exercises restoration of a native provider.
        System::inc_providers(&ALICE);
      }
      if preimage {
        assert_ok!(crate::Preimage::note_preimage(
          RuntimeOrigin::signed(ALICE),
          vec![0xa5; 64]
        ));
      }
      let actor = create_user(
        ALICE,
        manual_schedule(),
        None,
        transfer_contract_steps(BOB, AssetKind::Native, 1),
      );
      assert_ok!(Balances::transfer_all(
        RuntimeOrigin::signed(ALICE),
        BOB.into(),
        false
      ));
      assert_eq!(
        Balances::free_balance(ALICE),
        if zero_free {
          0
        } else {
          crate::EXISTENTIAL_DEPOSIT
        }
      );
      assert!(System::account(ALICE).data.flags.is_new_logic());
      for _ in 0..70 {
        assert_ok!(System::remark_with_event(
          RuntimeOrigin::signed(BOB),
          vec![0xa5],
        ));
      }
      (
        actor,
        actor_state_hold_total(actor),
        RuntimeHoldReason::Actors(pallet_deos_actors::HoldReason::ActorState),
        Balances::total_issuance(),
      )
    });
    ext.commit_all().unwrap();
    let currency_keys = BTreeSet::from([
      polkadot_sdk::pallet_balances::Holds::<Runtime>::hashed_key_for(ALICE),
      polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(ALICE),
    ]);
    let mutation_keys = currency_keys
      .iter()
      .cloned()
      .chain([
        polkadot_sdk::frame_support::storage::storage_prefix(b"System", b"Events").to_vec(),
        polkadot_sdk::frame_support::storage::storage_prefix(b"System", b"EventCount").to_vec(),
        polkadot_sdk::frame_support::storage::storage_prefix(b"System", b"Number").to_vec(),
      ])
      .collect::<BTreeSet<_>>();
    let (before, pre_root, actor_hold, account) = ext.execute_with(|| {
      let before = mutation_keys
        .into_iter()
        .map(|key| {
          let value = polkadot_sdk::sp_io::storage::get(&key).map(|value| value.to_vec());
          (key, value)
        })
        .collect::<BTreeMap<_, _>>();
      (
        before,
        H256::from_slice(&polkadot_sdk::sp_io::storage::root(StateVersion::V1)),
        Actors::actor_state_hold(actor),
        System::account(ALICE),
      )
    });
    let events_key = polkadot_sdk::frame_support::storage::storage_prefix(b"System", b"Events");
    let old_events = before[events_key.as_slice()].as_ref().unwrap().clone();
    assert!(old_events.len() > 33);
    let event_prefix = ext.execute_with(|| {
      // Retain Executive's event reset in the overlay, without claiming a complete block.
      System::reset_events();
      System::set_block_number(2);
      for _ in 0..63 {
        assert_ok!(System::remark_with_event(
          RuntimeOrigin::signed(BOB),
          vec![0x5a],
        ));
      }
      assert_eq!(System::event_count(), 63);
      let expected = vec![
        polkadot_sdk::frame_system::EventRecord {
          phase: System::execution_phase().unwrap_or_default(),
          event: RuntimeEvent::System(polkadot_sdk::frame_system::Event::Remarked {
            sender: BOB,
            hash: <Runtime as polkadot_sdk::frame_system::Config>::Hashing::hash(&[0x5a]),
          }),
          topics: Vec::new(),
        };
        63
      ];
      if materialized_prefix {
        assert_eq!(System::events(), expected);
      }
      // The other branch leaves Append's compact count unmaterialized until the recorded root.
      expected
    });
    let recorder = Recorder::<Blake2Hasher>::default();
    let (read_keys, post_root) = ext.execute_with_recorder(recorder.clone(), || {
      assert_eq!(
        with_transaction(|| {
          TransactionOutcome::Commit(Balances::release(
            &reason,
            &ALICE,
            released,
            Precision::Exact,
          ))
        })
        .unwrap(),
        released
      );
      let read_keys = recorder
        .recorded_keys()
        .into_values()
        .flat_map(|keys| keys.into_keys().map(|key| key.as_ref().to_vec()))
        .collect::<BTreeSet<_>>();
      (
        read_keys,
        H256::from_slice(&polkadot_sdk::sp_io::storage::root(StateVersion::V1)),
      )
    });
    let balances_namespace =
      &polkadot_sdk::pallet_balances::Holds::<Runtime>::hashed_key_for(ALICE)[..16];
    let account_namespace =
      &polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(ALICE)[..32];
    let currency_reads = read_keys
      .iter()
      .filter(|key| key.starts_with(balances_namespace) || key.starts_with(account_namespace))
      .cloned()
      .collect::<BTreeSet<_>>();
    assert_eq!(currency_reads, currency_keys);
    let expected_reads = currency_keys
      .into_iter()
      .chain([
        polkadot_sdk::frame_support::storage::storage_prefix(b"System", b"ExecutionPhase").to_vec(),
      ])
      .collect::<BTreeSet<_>>();
    assert_eq!(read_keys, expected_reads);
    let delta = ext.execute_with(|| {
      assert_eq!(Balances::total_issuance(), issuance);
      assert_eq!(Actors::actor_state_hold(actor), actor_hold);
      let mut expected_account = account;
      expected_account.data.free += released;
      expected_account.data.reserved -= released;
      expected_account.providers += u32::from(zero_free);
      expected_account.consumers = u32::from(preimage);
      assert_eq!(System::account(ALICE), expected_account);
      assert_eq!(
        polkadot_sdk::pallet_balances::Holds::<Runtime>::contains_key(ALICE),
        preimage
      );
      let mut expected_events = Vec::new();
      if zero_free {
        expected_events.push(RuntimeEvent::Balances(
          polkadot_sdk::pallet_balances::Event::Endowed {
            account: ALICE,
            free_balance: released,
          },
        ));
      }
      expected_events.push(RuntimeEvent::Balances(
        polkadot_sdk::pallet_balances::Event::Released {
          reason,
          who: ALICE,
          amount: released,
        },
      ));
      let events = System::events();
      assert_eq!(events[..event_prefix.len()], event_prefix);
      assert_eq!(System::event_count() as usize, events.len());
      assert_eq!(
        events[event_prefix.len()..]
          .iter()
          .map(|record| record.event.clone())
          .collect::<Vec<_>>(),
        expected_events,
      );
      assert!(events.iter().all(|record| record.topics.is_empty()));
      before
        .into_iter()
        .filter_map(|(key, old)| {
          let new = polkadot_sdk::sp_io::storage::get(&key).map(|value| value.to_vec());
          (new != old).then_some((key, new))
        })
        .collect::<Vec<_>>()
    });
    assert_eq!(delta.len(), 5);
    let proof = recorder.to_storage_proof();
    assert!(proof.iter_nodes().all(|node| node != &old_events));
    let mut proof_database = proof.into_memory_db::<Blake2Hasher>();
    assert_eq!(
      delta_trie_root::<LayoutV1<Blake2Hasher>, _, _, _, _, _>(
        &mut proof_database,
        pre_root,
        delta,
        None,
        None,
      )
      .unwrap(),
      post_root
    );
  }
}

#[test]
fn public_parked_serial_churn_preserves_reference_capacity() {
  use pallet_deos_actors::{
    ActorClass, BalanceDependencySources, DependencyRegistrationFreeIndices,
    DependencyRegistrationFreePositions, DependencyRegistrationHeaders,
    DependencyRegistrationPages, DependencyRegistrationPosition, DependencyRegistrationPositions,
    DependencyRevisions, DependencyScanSourceListState, DependencyScanSourceNodes,
    GenesisSystemActors, ParkedBalanceActivationOf, ParkedBalanceEpisodes, ParkedBalanceRule,
    SystemSovereignState, SystemSovereigns,
  };
  use polkadot_sdk::sp_io::TestExternalities;

  fn contract(assets: &[u32]) -> pallet_deos_actors::ActorContractOf<Runtime> {
    let steps = (0..<Runtime as pallet_deos_actors::Config>::MaxContractSteps::get())
      .map(|_| make_step(Task::StopCycle))
      .collect::<Vec<_>>()
      .try_into()
      .unwrap();
    let mut contract = system_active_contract(manual_schedule(), None, steps).unwrap();
    contract.parked_balance_activation = Some(
      ParkedBalanceActivationOf::<Runtime>::try_from_rules(
        assets
          .iter()
          .map(|asset| ParkedBalanceRule {
            asset: AssetKind::Local(*asset),
            authored_min_delta: 100,
          })
          .collect(),
      )
      .unwrap(),
    );
    contract
  }

  fn park(contract: pallet_deos_actors::ActorContractOf<Runtime>, slot: Option<u64>) -> u64 {
    let actor = Actors::next_actor_id();
    if let Some(slot) = slot {
      assert_ok!(Actors::create_system_actor_at_sovereign_id(
        RuntimeOrigin::root(),
        slot,
        ALICE,
        Mutability::Mutable,
        Some(contract),
      ));
    } else {
      assert_ok!(Actors::create_system_actor(
        RuntimeOrigin::root(),
        ALICE,
        Mutability::Mutable,
        Some(contract),
      ));
    }
    assert!(ParkedBalanceEpisodes::<Runtime>::contains_key(actor));
    actor
  }

  fn temporary(contract: pallet_deos_actors::ActorContractOf<Runtime>, slot: &mut Option<u64>) {
    let actor = park(contract, *slot);
    let ActorClass::System { sovereign_id } = Actors::actor_identity(actor).unwrap().actor_class
    else {
      panic!("System authority")
    };
    if let Some(previous) = *slot {
      assert_eq!(sovereign_id, previous);
      assert_ne!(
        actor, previous,
        "reattachment creates a fresh Actor identity"
      );
    }
    *slot = Some(sovereign_id);
    #[cfg(feature = "try-runtime")]
    <Actors as Hooks<u32>>::try_state(System::block_number()).unwrap();
    assert_ok!(Actors::close_actor(RuntimeOrigin::signed(ALICE), actor));
    assert_eq!(
      SystemSovereigns::<Runtime>::get(sovereign_id),
      Some(SystemSovereignState::Vacant)
    );
  }

  for preset in crate::genesis_config_presets::preset_names() {
    let storage = super::production_block_replay::preset_genesis_storage(&[], &preset);
    TestExternalities::new(storage).execute_with(|| {
      System::set_block_number(1);
      assert!(!Actors::user_creation_enabled());
      let base = (
        Actors::actor_identity_count(),
        Actors::active_actor_count(),
        Actors::system_sovereign_count(),
      );
      assert_eq!(base, (15, 3, 15));
      let genesis_ids = TmctolGenesisSystemActors::system_actors()
        .into_iter()
        .map(|(actor, _, _, _)| actor)
        .chain(
          TmctolGenesisSystemActors::dormant_system_actors()
            .into_iter()
            .map(|(actor, _, _)| actor),
        )
        .collect::<Vec<_>>();
      let genesis_state = || {
        genesis_ids
          .iter()
          .map(|actor| {
            (
              Actors::actor_identity(*actor).unwrap().encode(),
              Actors::active_actor_state(*actor).map(|state| state.encode()),
              SystemSovereigns::<Runtime>::get(*actor).unwrap().encode(),
            )
          })
          .collect::<Vec<_>>()
      };
      let before_genesis = genesis_state();
      let retained = 9_968u32;
      let construction_slots = retained + 1;
      assert!(
        base.0 + construction_slots
          <= <Runtime as pallet_deos_actors::Config>::MaxActorIdentities::get()
      );
      assert!(
        base.1 + construction_slots <= pallet_deos_actors::ActiveActorLimit::<Runtime>::get()
      );
      assert!(
        base.2 + construction_slots
          <= <Runtime as pallet_deos_actors::Config>::MaxSystemSovereigns::get()
      );

      let watches = <Runtime as pallet_deos_actors::Config>::MaxParkedBalanceWatches::get();
      assert_eq!(watches, 1);
      let assets = (100..100 + watches).collect::<Vec<_>>();
      for asset in &assets {
        assert_ok!(create_test_asset(*asset, &ALICE));
      }
      let shared = contract(&assets);
      let pages = assets
        .iter()
        .enumerate()
        .map(|(index, _)| if index % 2 == 0 { [0, 2, 5] } else { [0, 1, 7] })
        .collect::<Vec<_>>();
      let mut slot = None;
      let mut permanent = Vec::new();
      for ordinal in 0..3usize {
        if ordinal != 0 {
          for (source_index, asset) in assets.iter().enumerate() {
            let source =
              BalanceDependencySources::<Runtime>::get(AssetKind::Local(*asset)).unwrap();
            let desired = pages[source_index][ordinal] * 32;
            while DependencyRegistrationHeaders::<Runtime>::get(source).next_index < desired {
              let before = DependencyRegistrationHeaders::<Runtime>::get(source);
              let holes = (0..before.free_count)
                .map(|index| {
                  DependencyRegistrationFreePositions::<Runtime>::get(source, index).unwrap()
                })
                .collect::<Vec<_>>();
              temporary(contract(&[*asset]), &mut slot);
              let mut expected = before;
              expected.next_index += 1;
              assert_eq!(
                DependencyRegistrationHeaders::<Runtime>::get(source),
                expected
              );
              assert!(!DependencyRegistrationPages::<Runtime>::contains_key(
                source,
                before.next_index / 32
              ));
              assert!(DependencyScanSourceNodes::<Runtime>::contains_key(source));
              assert!(
                DependencyRevisions::<Runtime>::get(source)
                  .scan_target
                  .is_some()
              );
              for (index, position) in holes.into_iter().enumerate() {
                assert_eq!(
                  DependencyRegistrationFreePositions::<Runtime>::get(source, index as u64),
                  Some(position)
                );
                assert_eq!(
                  DependencyRegistrationFreeIndices::<Runtime>::get(source, position),
                  Some(index as u64)
                );
              }
              assert_eq!(Actors::actor_identity_count(), base.0 + ordinal as u32);
              assert_eq!(
                Actors::system_sovereign_count(),
                base.2 + ordinal as u32 + 1
              );
            }
          }
        }
        let actor = park(shared.clone(), None);
        permanent.push(actor);
        for (source_index, asset) in assets.iter().enumerate() {
          let source = BalanceDependencySources::<Runtime>::get(AssetKind::Local(*asset)).unwrap();
          assert_eq!(
            DependencyRegistrationPositions::<Runtime>::get(source, actor),
            Some(DependencyRegistrationPosition {
              page: pages[source_index][ordinal],
              slot: 0
            })
          );
          // Actual event-publishing Task adapter; full producer blocks are a separate obligation.
          assert_ok!(TmctolAssetOps::mint(
            &actor_account(actor),
            AssetKind::Local(*asset),
            1
          ));
          assert!(
            DependencyRevisions::<Runtime>::get(source)
              .scan_target
              .is_some()
          );
        }
        for _ in 0..31 {
          temporary(shared.clone(), &mut slot);
        }
        assert_eq!(Actors::actor_identity_count(), base.0 + ordinal as u32 + 1);
        assert_eq!(Actors::active_actor_count(), base.1 + ordinal as u32 + 1);
        assert_eq!(
          Actors::system_sovereign_count(),
          base.2 + ordinal as u32 + 2
        );
        for (source_index, asset) in assets.iter().enumerate() {
          let source = BalanceDependencySources::<Runtime>::get(AssetKind::Local(*asset)).unwrap();
          let header = DependencyRegistrationHeaders::<Runtime>::get(source);
          assert_eq!(
            (header.count, header.free_count),
            (ordinal as u32 + 1, 31 * (ordinal as u64 + 1))
          );
          assert_eq!(header.next_index, 32 * (pages[source_index][ordinal] + 1));
          for index in 0..header.free_count {
            let expected = DependencyRegistrationPosition {
              page: pages[source_index][(index / 31) as usize],
              slot: (index % 31 + 1) as u8,
            };
            assert_eq!(
              DependencyRegistrationFreePositions::<Runtime>::get(source, index),
              Some(expected)
            );
            assert_eq!(
              DependencyRegistrationFreeIndices::<Runtime>::get(source, expected),
              Some(index)
            );
          }
        }
        assert_eq!(genesis_state(), before_genesis);
        #[cfg(feature = "try-runtime")]
        <Actors as Hooks<u32>>::try_state(1).unwrap();
      }
      for actor in permanent {
        assert_ok!(Actors::close_actor(RuntimeOrigin::signed(ALICE), actor));
      }
      assert_eq!(Actors::actor_identity_count(), base.0);
      assert_eq!(Actors::active_actor_count(), base.1);
      assert_eq!(Actors::system_sovereign_count(), base.2 + 4);
      assert_eq!(DependencyScanSourceListState::<Runtime>::get().count, 0);
      for asset in assets {
        assert!(!BalanceDependencySources::<Runtime>::contains_key(
          AssetKind::Local(asset)
        ));
      }
      assert_eq!(genesis_state(), before_genesis);
      assert!(!Actors::user_creation_enabled());
      #[cfg(feature = "try-runtime")]
      <Actors as Hooks<u32>>::try_state(1).unwrap();
    });
  }
}

#[test]
fn public_parked_close_replays_complete_reference_root() {
  use pallet_deos_actors::{
    ActorContractHeads, ActorContractTailChunks, ActorProcesses, ActorSemanticStates,
    BalanceTransitionIngress, DeadlineHandles, DeadlineHeaders, DeadlinePages, DependencyPlans,
    DependencyRegistrationFreeIndices, DependencyRegistrationFreePositions,
    DependencyRegistrationHeaders, DependencyRegistrationPages, DependencyRegistrationPosition,
    DependencyRegistrationPositions, DependencyRegistrations, DependencyScanSourceNodes,
    DependencySourceAllocatorState, DependencySourceBalances, DependencyTimedReviews,
    ParkedBalanceActivationOf, ParkedBalanceEpisodes, ParkedBalanceRule, PendingCheckOwners,
    PendingDependencyEvents, PendingDependencyReviews,
  };
  use polkadot_sdk::{
    frame_support::storage::{TransactionOutcome, with_transaction},
    sp_core::{Blake2Hasher, H256},
    sp_runtime::{StateVersion, traits::Hash},
    sp_trie::{LayoutV1, delta_trie_root, recorder::Recorder},
  };

  fn snapshot() -> BTreeMap<Vec<u8>, Vec<u8>> {
    let mut state = BTreeMap::new();
    let mut cursor = Vec::new();
    while let Some(key) = polkadot_sdk::sp_io::storage::next_key(&cursor) {
      let value = polkadot_sdk::sp_io::storage::get(&key).unwrap().to_vec();
      assert!(state.insert(key.clone(), value).is_none());
      cursor = key;
    }
    state
  }

  fn assert_event_append_cache(
    ext: &polkadot_sdk::sp_io::TestExternalities,
    count: u32,
    materialized: Option<u32>,
  ) {
    let key = polkadot_sdk::frame_support::storage::storage_prefix(b"System", b"Events");
    let entry = ext
      .overlayed_changes()
      .changes()
      .find(|(candidate, _)| candidate.as_slice() == key)
      .unwrap()
      .1;
    // Immutable Debug inspection of the locked native SDK's private Append state does not
    // materialize Events. This diagnostic guards this fixture, not a portable host contract.
    let state = format!("{:?}", entry.value_ref());
    assert!(state.starts_with("Append {"));
    assert!(state.ends_with(&format!(
      ", current_length: {count}, materialized_length: {materialized:?}, parent_size: None }}"
    )));
  }

  let mut ext = synthetic_actor_test_ext();
  let (target, sovereign, plan, allocator, counts, custody) = ext.execute_with(|| {
    System::set_block_number(1);
    let watches = <Runtime as pallet_deos_actors::Config>::MaxParkedBalanceWatches::get();
    assert_eq!(watches, 1);
    let assets = (100..100 + watches).collect::<Vec<_>>();
    for asset in &assets {
      assert_ok!(create_test_asset(*asset, &ALICE));
    }
    let steps: ContractSteps<Runtime> = (0
      ..<Runtime as pallet_deos_actors::Config>::MaxContractSteps::get())
      .map(|_| make_step(Task::StopCycle))
      .collect::<Vec<_>>()
      .try_into()
      .unwrap();
    let mut contract = system_active_contract(manual_schedule(), None, steps).unwrap();
    contract.parked_balance_activation = Some(
      ParkedBalanceActivationOf::<Runtime>::try_from_rules(
        assets
          .iter()
          .map(|asset| ParkedBalanceRule {
            asset: AssetKind::Local(*asset),
            authored_min_delta: 100,
          })
          .collect(),
      )
      .unwrap(),
    );
    let mut actors = Vec::new();
    for _ in 0..128 {
      let actor = Actors::next_actor_id();
      assert_ok!(Actors::create_system_actor(
        RuntimeOrigin::root(),
        ALICE,
        Mutability::Mutable,
        Some(contract.clone()),
      ));
      actors.push(actor);
    }
    let target = actors[32];
    for index in (33..64).chain(64..95).chain(std::iter::once(96)) {
      assert_ok!(Actors::close_actor(RuntimeOrigin::root(), actors[index]));
    }
    let sovereign = actor_account(target);
    assert_ok!(Balances::transfer_keep_alive(
      RuntimeOrigin::signed(ALICE),
      sovereign.clone().into(),
      crate::EXISTENTIAL_DEPOSIT,
    ));
    assert_ok!(mint_tokens(assets[0], &ALICE, &sovereign, 17));
    let plan = DependencyPlans::<Runtime>::get(target);
    assert_eq!(plan.len(), watches as usize);
    for entry in &plan {
      let source = entry.source;
      assert_eq!(
        DependencyRegistrationPositions::<Runtime>::get(source, target),
        Some(DependencyRegistrationPosition { page: 1, slot: 0 }),
      );
      let header = DependencyRegistrationHeaders::<Runtime>::get(source);
      assert_eq!((header.count, header.free_count), (65, 63));
      let asset = DependencySourceBalances::<Runtime>::get(source).unwrap();
      // Declared host occurrence, separate from a complete signed producer block.
      assert_ok!(with_transaction(|| TransactionOutcome::Commit(
        <Actors as BalanceTransitionIngress<AssetKind>>::note_balance_transition(asset),
      )));
      assert!(DependencyScanSourceNodes::<Runtime>::contains_key(source));
    }
    assert!(ActorContractHeads::<Runtime>::contains_key(target));
    assert_eq!(
      ActorContractTailChunks::<Runtime>::iter_prefix(target).count(),
      3
    );
    assert!(ParkedBalanceEpisodes::<Runtime>::contains_key(target));
    let custody = (
      System::account(&sovereign),
      plan
        .iter()
        .map(|entry| {
          let asset = DependencySourceBalances::<Runtime>::get(entry.source).unwrap();
          (asset, TmctolAssetOps::total_balance(&sovereign, asset))
        })
        .collect::<Vec<_>>(),
      Balances::total_issuance(),
    );
    (
      target,
      sovereign,
      plan,
      DependencySourceAllocatorState::<Runtime>::get(),
      (Actors::actor_identity_count(), Actors::active_actor_count()),
      custody,
    )
  });
  ext.commit_all().unwrap();
  let (before, pre_root, allowed) = ext.execute_with(|| {
    let handle = DeadlineHandles::<Runtime>::get(target).unwrap();
    let mut allowed = BTreeSet::from([
      ActorSemanticStates::<Runtime>::hashed_key_for(target),
      ActorContractHeads::<Runtime>::hashed_key_for(target),
      ActorProcesses::<Runtime>::hashed_key_for(target),
      pallet_deos_actors::ActorIdentityCount::<Runtime>::hashed_key().to_vec(),
      pallet_deos_actors::ActiveActorCount::<Runtime>::hashed_key().to_vec(),
      pallet_deos_actors::SovereignIndex::<Runtime>::hashed_key_for(&sovereign),
      pallet_deos_actors::SystemSovereigns::<Runtime>::hashed_key_for(target),
      DependencyPlans::<Runtime>::hashed_key_for(target),
      DependencyTimedReviews::<Runtime>::hashed_key_for(target),
      ParkedBalanceEpisodes::<Runtime>::hashed_key_for(target),
      PendingCheckOwners::<Runtime>::hashed_key_for(target),
      PendingDependencyEvents::<Runtime>::hashed_key_for(target),
      PendingDependencyReviews::<Runtime>::hashed_key_for(target),
      DeadlineHandles::<Runtime>::hashed_key_for(target),
      DeadlineHeaders::<Runtime>::hashed_key_for(handle.key),
      polkadot_sdk::frame_support::storage::storage_prefix(b"System", b"Events").to_vec(),
      polkadot_sdk::frame_support::storage::storage_prefix(b"System", b"EventCount").to_vec(),
      polkadot_sdk::frame_support::storage::storage_prefix(b"System", b"Number").to_vec(),
    ]);
    for chunk in 0..3u32 {
      allowed.insert(ActorContractTailChunks::<Runtime>::hashed_key_for(
        target, chunk,
      ));
    }
    for page in 0..4u64 {
      allowed.insert(DeadlinePages::<Runtime>::hashed_key_for(handle.key, page));
    }
    for entry in &plan {
      let source = entry.source;
      allowed.extend([
        DependencyRegistrationHeaders::<Runtime>::hashed_key_for(source),
        DependencyRegistrations::<Runtime>::hashed_key_for(source, target),
        DependencyRegistrationPositions::<Runtime>::hashed_key_for(source, target),
      ]);
      for page in 0..3u64 {
        allowed.insert(DependencyRegistrationPages::<Runtime>::hashed_key_for(
          source, page,
        ));
      }
      for index in 0..64u64 {
        allowed
          .insert(DependencyRegistrationFreePositions::<Runtime>::hashed_key_for(source, index));
      }
      for slot in 0..32u8 {
        allowed.insert(
          DependencyRegistrationFreeIndices::<Runtime>::hashed_key_for(
            source,
            DependencyRegistrationPosition { page: 1, slot },
          ),
        );
      }
      for index in 32..63u64 {
        let position = DependencyRegistrationFreePositions::<Runtime>::get(source, index).unwrap();
        allowed
          .insert(DependencyRegistrationFreeIndices::<Runtime>::hashed_key_for(source, position));
      }
    }
    (
      snapshot(),
      H256::from_slice(&polkadot_sdk::sp_io::storage::root(StateVersion::V1)),
      allowed,
    )
  });
  let events_key = polkadot_sdk::frame_support::storage::storage_prefix(b"System", b"Events");
  let old_events = before.get(events_key.as_slice()).unwrap();
  assert!(old_events.len() > 33);
  let reset_event_prefix = || {
    System::reset_events();
    System::set_block_number(2);
    for _ in 0..63 {
      assert_ok!(System::remark_with_event(
        RuntimeOrigin::signed(BOB),
        vec![0x5a]
      ));
    }
    assert_eq!(System::event_count(), 63);
    vec![
      polkadot_sdk::frame_system::EventRecord {
        phase: System::execution_phase().unwrap_or_default(),
        event: RuntimeEvent::System(polkadot_sdk::frame_system::Event::Remarked {
          sender: BOB,
          hash: <Runtime as polkadot_sdk::frame_system::Config>::Hashing::hash(&[0x5a]),
        }),
        topics: Vec::new(),
      };
      63
    ]
  };
  let event_prefix = ext.execute_with(reset_event_prefix);
  assert_event_append_cache(&ext, 63, None);
  let before_rollback = ext.execute_with(snapshot);
  assert_event_append_cache(&ext, 63, Some(63));
  ext.execute_with(|| {
    let result: Result<(), DispatchError> = with_transaction(|| {
      assert_ok!(Actors::close_actor(RuntimeOrigin::root(), target));
      assert!(Actors::actor_identity(target).is_none());
      assert_eq!(System::events().len(), 64);
      TransactionOutcome::Rollback(Ok(()))
    });
    assert_ok!(result);
  });
  // Rollback restores the logical count while carrying the child's encoded prefix lazily.
  assert_event_append_cache(&ext, 63, Some(64));
  assert_eq!(ext.execute_with(snapshot), before_rollback);
  assert_event_append_cache(&ext, 63, Some(63));
  assert_eq!(ext.execute_with(reset_event_prefix), event_prefix);
  assert_event_append_cache(&ext, 63, None);
  let recorder = Recorder::<Blake2Hasher>::default();
  let read_keys = ext.execute_with_recorder(recorder.clone(), || {
    assert_ok!(Actors::close_actor(RuntimeOrigin::root(), target));
    recorder
      .recorded_keys()
      .into_values()
      .flat_map(|keys| keys.into_keys().map(|key| key.as_ref().to_vec()))
      .collect::<BTreeSet<_>>()
  });
  // The public Close and its nested commits do not repair Append's updated count.
  assert_event_append_cache(&ext, 64, None);
  let post_root = ext.execute_with_recorder(recorder.clone(), || {
    H256::from_slice(&polkadot_sdk::sp_io::storage::root(StateVersion::V1))
  });
  assert_event_append_cache(&ext, 64, Some(64));
  assert!(read_keys.contains(&ActorContractHeads::<Runtime>::hashed_key_for(target)));
  for chunk in 0..3u32 {
    assert!(
      read_keys.contains(&ActorContractTailChunks::<Runtime>::hashed_key_for(
        target, chunk
      ))
    );
  }
  let proof = recorder.to_storage_proof();
  assert!(proof.iter_nodes().all(|node| node != old_events));
  let after = ext.execute_with(|| {
    assert_eq!(Actors::actor_identity_count(), counts.0 - 1);
    assert_eq!(Actors::active_actor_count(), counts.1 - 1);
    assert!(Actors::actor_identity(target).is_none());
    assert!(!ActorContractHeads::<Runtime>::contains_key(target));
    assert!(
      ActorContractTailChunks::<Runtime>::iter_prefix(target)
        .next()
        .is_none()
    );
    assert!(!ActorProcesses::<Runtime>::contains_key(target));
    assert!(!ParkedBalanceEpisodes::<Runtime>::contains_key(target));
    assert!(!DeadlineHandles::<Runtime>::contains_key(target));
    assert_eq!(
      pallet_deos_actors::SystemSovereigns::<Runtime>::get(target),
      Some(pallet_deos_actors::SystemSovereignState::Vacant),
    );
    assert_eq!(DependencySourceAllocatorState::<Runtime>::get(), allocator);
    assert_eq!(System::account(&sovereign), custody.0);
    assert_eq!(Balances::total_issuance(), custody.2);
    for (asset, balance) in &custody.1 {
      assert_eq!(TmctolAssetOps::total_balance(&sovereign, *asset), *balance);
    }
    for entry in &plan {
      let source = entry.source;
      let header = DependencyRegistrationHeaders::<Runtime>::get(source);
      assert_eq!((header.count, header.free_count), (64, 32));
      assert!(!DependencyRegistrationPages::<Runtime>::contains_key(
        source, 1
      ));
      assert_eq!(
        DependencyRegistrationPages::<Runtime>::get(source, 0)
          .unwrap()
          .next,
        Some(2),
      );
      assert_eq!(
        DependencyRegistrationPages::<Runtime>::get(source, 2)
          .unwrap()
          .previous,
        Some(0),
      );
      assert!(DependencyScanSourceNodes::<Runtime>::contains_key(source));
      for index in 0..32u64 {
        let position = DependencyRegistrationFreePositions::<Runtime>::get(source, index).unwrap();
        assert_ne!(position.page, 1);
        assert_eq!(
          DependencyRegistrationFreeIndices::<Runtime>::get(source, position),
          Some(index)
        );
      }
      for slot in 0..32u8 {
        assert!(!DependencyRegistrationFreeIndices::<Runtime>::contains_key(
          source,
          DependencyRegistrationPosition { page: 1, slot },
        ));
      }
    }
    let events = System::events();
    assert_eq!(events.len(), 64);
    assert_eq!(events[..63], event_prefix);
    assert_eq!(
      events[63].event,
      RuntimeEvent::Actors(Event::ActorClosed {
        actor_id: target,
        reason: CloseReason::OwnerInitiated
      }),
    );
    #[cfg(feature = "try-runtime")]
    <Actors as Hooks<u32>>::try_state(System::block_number()).unwrap();
    snapshot()
  });
  let delta = before
    .keys()
    .chain(after.keys())
    .collect::<BTreeSet<_>>()
    .into_iter()
    .filter(|key| before.get(*key) != after.get(*key))
    .map(|key| (key.clone(), after.get(key).cloned()))
    .collect::<Vec<_>>();
  assert!(
    delta.iter().all(|(key, _)| allowed.contains(key)),
    "unexpected full-Close mutation: {:?}",
    delta
      .iter()
      .filter(|(key, _)| !allowed.contains(key))
      .map(|(key, _)| key)
      .collect::<Vec<_>>()
  );
  for entry in &plan {
    for prefix in [
      DependencyRegistrationFreePositions::<Runtime>::hashed_key_for(entry.source, 0),
      DependencyRegistrationFreeIndices::<Runtime>::hashed_key_for(
        entry.source,
        DependencyRegistrationPosition { page: 0, slot: 0 },
      ),
    ] {
      let changes = delta
        .iter()
        .filter(|(key, _)| key.starts_with(&prefix[..56]))
        .collect::<Vec<_>>();
      assert_eq!(changes.len(), 62);
      assert!(changes.iter().all(|(key, _)| before.contains_key(key)));
      assert_eq!(
        changes.iter().filter(|(_, value)| value.is_none()).count(),
        31
      );
    }
  }
  println!(
    "Public reference Parked Close: watches={} committed_proof_bytes={} net_keys={}",
    plan.len(),
    proof.encoded_size(),
    delta.len()
  );
  assert_ne!(pre_root, post_root);
  let mut proof_database = proof.into_memory_db::<Blake2Hasher>();
  assert_eq!(
    delta_trie_root::<LayoutV1<Blake2Hasher>, _, _, _, _, _>(
      &mut proof_database,
      pre_root,
      delta,
      None,
      None
    )
    .unwrap(),
    post_root,
  );
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn user_actor_state_uses_the_dedicated_runtime_hold_reason_and_releases_exactly() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let actor_id = create_user(
      ALICE,
      manual_schedule(),
      None,
      transfer_contract_steps(BOB, AssetKind::Native, 1),
    );
    let record = Actors::actor_state_hold(actor_id).expect("User state hold exists");
    let expected = record
      .breakdown
      .identity
      .saturating_add(record.breakdown.contract_head)
      .saturating_add(record.breakdown.contract_body)
      .saturating_add(record.breakdown.detector)
      .saturating_add(record.breakdown.run);
    let reason = RuntimeHoldReason::Actors(pallet_deos_actors::HoldReason::ActorState);
    assert_eq!(Balances::balance_on_hold(&reason, &ALICE), expected);

    System::set_block_number(2);
    assert_ok!(Actors::close_actor(RuntimeOrigin::signed(ALICE), actor_id));
    assert!(Actors::actor_state_hold(actor_id).is_none());
    assert_eq!(Balances::balance_on_hold(&reason, &ALICE), 0);
  });
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn actor_cost_runtime_api_exposes_named_deos_fee_and_hold_provenance() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let actor_id = create_user(
      ALICE,
      manual_schedule(),
      None,
      transfer_contract_steps(BOB, AssetKind::Native, 1),
    );
    let quote = Actors::actor_cost_quote(actor_id).expect("runtime cost quote exists");
    assert_eq!(quote.actor_type, pallet_deos_actors::ActorType::User);
    assert_eq!(
      quote.creation_fee,
      <Runtime as pallet_deos_actors::Config>::ActorCreationFee::get()
    );
    let trigger = quote
      .prospective_trigger_fee
      .expect("Manual Trigger quote exists");
    assert_eq!(
      trigger.trigger_family,
      pallet_deos_actors::TriggerFamily::Manual
    );
    assert!(trigger.maximum_weight.ref_time() > 0);
    assert!(trigger.fee > 0);
    let pipeline = quote
      .prospective_pipeline_fee
      .expect("Pipeline quote exists");
    assert_eq!(
      pipeline.strategy,
      pallet_deos_actors::PipelineMachineFeeStrategy::UpfrontBounded
    );
    assert_eq!(pipeline.total_fee, pipeline.pipeline_machine_fee);
    assert!(quote.maximum_next_action_fee.maximum_effect_fee > 0);
    assert!(!quote.actor_state_hold.exempt);
    assert_eq!(
      quote.actor_state_hold.base_per_component,
      <Runtime as pallet_deos_actors::Config>::ActorStateHoldBase::get()
    );
    assert_eq!(
      quote.actor_state_hold.per_encoded_byte,
      <Runtime as pallet_deos_actors::Config>::ActorStateHoldPerByte::get()
    );
    assert_eq!(
      quote.actor_state_hold.total,
      actor_state_hold_total(actor_id)
    );
  });
}

#[test]
fn eligibility_projection_binds_genesis_actors_and_signal_readiness() {
  seeded_test_ext().execute_with(|| {
    System::set_block_number(1);
    let fee_sink_id = primitives::ecosystem::actor_ids::FEE_SINK_ACTORS_ID;

    let missing = Actors::actor_eligibility(primitives::ecosystem::actor_ids::BURN_ACTOR_ID + 1000)
      .expect("projection computes");
    assert_eq!(missing, pallet_deos_actors::ActorEligibility::NotRegistered);

    let idle = Actors::actor_eligibility(fee_sink_id).expect("projection computes");
    assert!(matches!(
      idle,
      pallet_deos_actors::ActorEligibility::Active(pallet_deos_actors::ActiveActorActivation {
        eligibility: pallet_deos_actors::ActorClassification {
          terminal_reason: None,
          execution_phase: pallet_deos_actors::ActorExecutionPhase::WaitingCadenceTick(_),
        },
        ..
      })
    ));

    fund_native_via_call(BOB, fee_sink_id, 1_000);
    let funded = Actors::actor_eligibility(fee_sink_id).expect("projection computes");
    assert!(matches!(
      funded,
      pallet_deos_actors::ActorEligibility::Active(pallet_deos_actors::ActiveActorActivation {
        eligibility: pallet_deos_actors::ActorClassification {
          terminal_reason: None,
          execution_phase: pallet_deos_actors::ActorExecutionPhase::WaitingCadenceTick(_),
        },
        ..
      })
    ));
  });
}

#[test]
fn reference_parked_watch_bound_is_one_and_two_watch_encoding_is_rejected() {
  use codec::Decode;
  use pallet_deos_actors::{
    ParkedBalanceActivation, ParkedBalanceActivationError, ParkedBalanceRule,
  };
  use polkadot_sdk::frame_support::traits::{ConstU32, StorageInfoTrait};
  type ReferenceActivation = pallet_deos_actors::ParkedBalanceActivationOf<Runtime>;
  assert_eq!(
    <Runtime as pallet_deos_actors::Config>::MaxParkedBalanceWatches::get(),
    1
  );
  let metadata = Actors::storage_info();
  for (names, expected) in [
    (
      &[
        "BalanceDependencySources",
        "DependencySourceBalances",
        "DependencyRevisions",
        "DependencyScanSourceNodes",
        "DependencyRegistrationHeaders",
        "DependencyRegistrationPages",
        "DependencyRegistrationPositions",
        "DependencyRegistrations",
      ][..],
      10_000,
    ),
    (
      &[
        "DependencyRegistrationFreePositions",
        "DependencyRegistrationFreeIndices",
      ][..],
      310_000,
    ),
  ] {
    for name in names {
      let info = metadata
        .iter()
        .find(|info| info.storage_name == name.as_bytes())
        .expect("reference metadata retains its dependency owner");
      assert_eq!(info.max_values, Some(expected), "{name}");
    }
  }
  let rules = vec![
    ParkedBalanceRule {
      asset: AssetKind::Native,
      authored_min_delta: 1,
    },
    ParkedBalanceRule {
      asset: AssetKind::Local(ASSET_A),
      authored_min_delta: 1,
    },
  ];
  assert!(ReferenceActivation::try_from_rules(rules[..1].to_vec()).is_ok());
  assert_eq!(
    ReferenceActivation::try_from_rules(rules.clone()),
    Err(ParkedBalanceActivationError::TooManyAssets)
  );
  let oversized =
    ParkedBalanceActivation::<AssetKind, Balance, ConstU32<2>>::try_from_rules(rules).unwrap();
  assert!(ReferenceActivation::decode(&mut &oversized.encode()[..]).is_err());
}

/// The vendored `cumulus-pallet-xcmp-queue 0.36.0` carries the DEOS fallible decoder settle, so a
/// page that cannot pay for its decided message is retried or dropped instead of reporting more
/// weight than the allowance. This witness is the guard for that correction: it funds the bootstrap
/// and the decoder base plus one picosecond, delivers a payload whose extra cannot fit, and fails
/// if the handler reports more than the allowance again (the pre-correction behaviour, which a
/// saturating `WeightMeter::consume` produced together with an SDK debug assertion).
#[test]
fn xcmp_decoder_extra_can_exceed_the_reserved_allowance() {
  use polkadot_sdk::sp_io::TestExternalities;
  use polkadot_sdk::{
    cumulus_pallet_xcmp_queue::{WeightInfo as _, WeightInfoExt as _},
    cumulus_primitives_core::{XcmpMessageFormat, XcmpMessageHandler},
    staging_xcm::{
      VersionedXcm,
      latest::{Instruction::ClearOrigin, Xcm},
    },
  };
  type W = <Runtime as polkadot_sdk::cumulus_pallet_xcmp_queue::Config>::WeightInfo;
  let payload = VersionedXcm::from(Xcm::<RuntimeCall>(vec![ClearOrigin])).encode();
  let mut wire = XcmpMessageFormat::ConcatenatedVersionedXcm.encode();
  wire.extend_from_slice(&payload);
  let bootstrap = W::uncached_enqueue_xcmp_messages();
  let base = W::take_first_concatenated_xcm(0);
  let full = W::take_first_concatenated_xcm(payload.len().try_into().unwrap());
  assert!(
    full.any_gt(base),
    "this payload must charge a positive decoder extra"
  );
  // Fund the bootstrap and the decoder base, plus one picosecond: the extra cannot fit.
  let allowance = bootstrap
    .saturating_add(base)
    .saturating_add(Weight::from_parts(1, 0));
  assert!(
    full.any_gt(base.saturating_add(Weight::from_parts(1, 0))),
    "the decoder extra must exceed the one-picosecond remainder"
  );
  let sender = ParaId::from(1000u32);
  TestExternalities::default().execute_with(|| {
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
      <crate::XcmpQueue as XcmpMessageHandler>::handle_xcmp_messages(
        core::iter::once((sender, 1, wire.as_slice())),
        allowance,
      )
      .1
    }));
    match outcome {
      Ok(used) => {
        // The correction refuses the page, so the reported weight stays inside the allowance.
        assert!(
          used.all_lte(allowance),
          "the handler reported more weight than the allowance"
        );
        println!(
          "XCMP_DECODER_SETTLE_GUARD_V1 {}",
          serde_json::json!({
            "allowance": [allowance.ref_time(), allowance.proof_size()],
            "reported": [used.ref_time(), used.proof_size()],
            "bootstrap": [bootstrap.ref_time(), bootstrap.proof_size()],
            "decoderBase": [base.ref_time(), base.proof_size()],
            "decoderExtra": [
              full.ref_time().saturating_sub(base.ref_time()),
              full.proof_size().saturating_sub(base.proof_size())
            ],
            "payloadBytes": payload.len(),
            "overReport": false, "qualifiesPrice": false,
          })
        );
      }
      Err(panic) => {
        let message = panic
          .downcast_ref::<String>()
          .map(String::as_str)
          .or_else(|| panic.downcast_ref::<&str>().copied())
          .unwrap_or_default();
        panic!("the corrected handler must refuse the page without panicking: {message}");
      }
    }
  });
}

/// The declared fixed component is what the Actor and dispatch budgets subtract for inbound
/// transport, so if a page's byte-scaled decoder charge exceeds it, the block budget is
/// under-stated rather than merely noisy. This witness asserts that inequality on a page whose
/// message is large enough to make the byte-scaled term dominate; together with
/// `configured_frame_budget_and_zero_operational_reserve_have_explicit_boundaries`, which refuses
/// a saturated non-mandatory class with `ExhaustsResources`, it is the arithmetic falsifier for
/// the M3 consequence recorded in the backlog.
#[test]
fn xcmp_decoder_charge_can_exceed_the_declared_fixed_component() {
  use polkadot_sdk::cumulus_pallet_xcmp_queue::WeightInfo as _;
  use polkadot_sdk::sp_io::TestExternalities;

  type W = <Runtime as polkadot_sdk::cumulus_pallet_xcmp_queue::Config>::WeightInfo;
  const MESSAGE_BYTES: u32 = 4096;
  let per_byte =
    W::take_first_concatenated_xcm(MESSAGE_BYTES).saturating_sub(W::take_first_concatenated_xcm(0));
  let fixed_component = XcmpRegisteredFixedWeight::get();
  let declared_reservation = ReservedXcmpWeight::get();
  // A whole page is the largest drop the handler is invoked with.
  const PAGE_BYTES: u32 = 1 << 16;
  let page_decoder_charge =
    W::take_first_concatenated_xcm(PAGE_BYTES).saturating_sub(W::take_first_concatenated_xcm(0));
  let database_margin = fixed_component.saturating_sub(declared_reservation);

  let _ = TestExternalities::default();
  println!(
    "XCMP_FIXED_COMPONENT_V1 {{\"declaredReservation\":[{}, {}],\"fixedComponent\":[{}, {}],\"messageBytes\":{},\"byteScaledCharge\":[{}, {}]}}",
    declared_reservation.ref_time(),
    declared_reservation.proof_size(),
    fixed_component.ref_time(),
    fixed_component.proof_size(),
    MESSAGE_BYTES,
    per_byte.ref_time(),
    per_byte.proof_size()
  );
  println!(
    "XCMP_FIXED_MARGIN_V1 {{\"pageDecoderCharge\":[{}, {}],\"databaseMargin\":[{}, {}]}}",
    page_decoder_charge.ref_time(),
    page_decoder_charge.proof_size(),
    database_margin.ref_time(),
    database_margin.proof_size()
  );
  assert!(
    page_decoder_charge.any_gt(database_margin),
    "a full-page byte-scaled decoder charge must exceed the only margin the fixed component has"
  );
  assert!(
    per_byte.any_lt(fixed_component),
    "a single 4 KiB message stays far below the whole declared component"
  );
}

/// Guard for the second DEOS fallible-settle site in `cumulus-pallet-xcmp-queue 0.36.0`:
/// when no batch fits, `search_best_by` returns the default empty footprint and the enqueue
/// base for that footprint is settled through `try_consume`. This witness first places one
/// message on the sibling queue so the first page position (and therefore the empty-footprint
/// position charge) is nonzero, then discriminates a failed empty-footprint settle from
/// bootstrap and decoder starvation and from a fitting enqueue control.
#[test]
fn xcmp_enqueue_empty_footprint_settles_fallibly_at_boundary() {
  use polkadot_sdk::{
    cumulus_pallet_xcmp_queue::{WeightInfo, WeightInfoExt},
    cumulus_primitives_core::{AggregateMessageOrigin, XcmpMessageFormat, XcmpMessageHandler},
    frame_support::{
      BoundedSlice,
      traits::{BatchFootprint, EnqueueMessage, QueueFootprintQuery},
      weights::WeightMeter,
    },
    pallet_message_queue::{ItemHeader, MaxMessageLenOf},
    sp_runtime::codec::MaxEncodedLen,
    staging_xcm::{
      VersionedXcm,
      latest::{Instruction::ClearOrigin, Xcm},
    },
  };
  type W = <Runtime as polkadot_sdk::cumulus_pallet_xcmp_queue::Config>::WeightInfo;
  seeded_test_ext().execute_with(|| {
    let sender = ParaId::from(1u32);
    let origin = AggregateMessageOrigin::Sibling(sender);
    let payload = VersionedXcm::from(Xcm::<RuntimeCall>(vec![ClearOrigin])).encode();
    let bounded: BoundedSlice<'_, u8, MaxMessageLenOf<Runtime>> =
      payload.as_slice().try_into().unwrap();
    let mut wire = XcmpMessageFormat::ConcatenatedVersionedXcm.encode();
    wire.extend_from_slice(&payload);
    // One existing message gives the first queue page a nonzero append position.
    <MessageQueue as EnqueueMessage<AggregateMessageOrigin>>::enqueue_message(
      bounded,
      origin.clone(),
    );
    let baseline_footprint = MessageQueue::footprint(origin.clone());
    assert_eq!(baseline_footprint.storage.count, 1);
    assert_eq!(baseline_footprint.pages, 1);
    assert_eq!(baseline_footprint.ready_pages, 1);
    let root = || polkadot_sdk::sp_io::storage::root(crate::VERSION.state_version());
    let baseline_root = root();
    let footprints =
      MessageQueue::get_batches_footprints(origin.clone(), core::iter::once(bounded), 1);
    let first_page_pos: u32 = footprints.first_page_pos.try_into().unwrap();
    assert!(first_page_pos > 0);
    // `get_batches_footprints` starts at the last queue page's heap end: the existing item
    // header plus payload. Only the first sender batch is charged that page position's proof.
    assert_eq!(
      usize::try_from(first_page_pos).unwrap(),
      payload.len() + ItemHeader::<u32>::max_encoded_len()
    );
    let batch_footprint = footprints.footprints[0];
    let bootstrap = W::uncached_enqueue_xcmp_messages();
    let decoder_base = W::take_first_concatenated_xcm(0);
    let decoder_full = W::take_first_concatenated_xcm(payload.len().try_into().unwrap());
    assert!(decoder_full.any_gt(decoder_base));
    let batch_required = W::enqueue_xcmp_messages(first_page_pos, &batch_footprint, true);
    let empty_required = W::enqueue_xcmp_messages(first_page_pos, &BatchFootprint::default(), true);
    assert!(empty_required.any_gt(Weight::zero()));
    assert!(empty_required.proof_size() > 0);
    assert!(batch_required.any_gt(empty_required));
    let later_batch_empty_required =
      W::enqueue_xcmp_messages(first_page_pos, &BatchFootprint::default(), false);
    assert_eq!(
      later_batch_empty_required.ref_time(),
      empty_required.ref_time()
    );
    assert_eq!(later_batch_empty_required.proof_size(), 0);
    // The actual search_best_by returns the default empty footprint when the remaining meter
    // cannot pay for the first candidate batch.
    let no_fit_meter = WeightMeter::with_limit(
      empty_required
        .checked_sub(&Weight::from_parts(1, 0))
        .unwrap(),
    );
    let selected = footprints.search_best_by(|batch_info| {
      let required = W::enqueue_xcmp_messages(first_page_pos, batch_info, true);
      if no_fit_meter.can_consume(required) {
        core::cmp::Ordering::Less
      } else {
        core::cmp::Ordering::Greater
      }
    });
    assert_eq!(*selected, BatchFootprint::default());
    assert!(!no_fit_meter.can_consume(empty_required));
    let decoded_prefix = bootstrap.checked_add(&decoder_full).unwrap();
    // Bootstrap starvation control: neither decoder nor enqueue is reached.
    let bootstrap_starved = bootstrap.checked_sub(&Weight::from_parts(1, 0)).unwrap();
    let (processed, consumed) = <XcmpQueue as XcmpMessageHandler>::handle_xcmp_messages(
      core::iter::once((sender, 1, wire.as_slice())),
      bootstrap_starved,
    );
    assert_eq!(processed, 1);
    assert_eq!(consumed, Weight::zero());
    assert_eq!(MessageQueue::footprint(origin.clone()), baseline_footprint);
    assert_eq!(root(), baseline_root);
    // Decoder starvation control: bootstrap and decoder base are paid, the extra is refused.
    let decoder_starved = bootstrap.checked_add(&decoder_base).unwrap();
    let (processed, consumed) = <XcmpQueue as XcmpMessageHandler>::handle_xcmp_messages(
      core::iter::once((sender, 1, wire.as_slice())),
      decoder_starved,
    );
    assert_eq!(processed, 1);
    assert_eq!(consumed, decoder_starved);
    assert!(consumed.any_gt(Weight::zero()));
    assert_eq!(MessageQueue::footprint(origin.clone()), baseline_footprint);
    assert_eq!(root(), baseline_root);
    // Bootstrap and decoder fully funded, but after them the empty-footprint settle itself
    // cannot be paid. The corrected handler drops the batch within the allowance; a
    // saturating consumer here would report more than the allowance and trip the SDK meter.
    let empty_settle_shortfall = empty_required
      .checked_sub(&Weight::from_parts(1, 0))
      .unwrap();
    let failing_allowance = decoded_prefix.checked_add(&empty_settle_shortfall).unwrap();
    let (processed, consumed) = <XcmpQueue as XcmpMessageHandler>::handle_xcmp_messages(
      core::iter::once((sender, 1, wire.as_slice())),
      failing_allowance,
    );
    assert_eq!(processed, 1);
    assert_eq!(consumed, decoded_prefix);
    assert!(consumed.all_lte(failing_allowance));
    let remaining = failing_allowance.checked_sub(&consumed).unwrap();
    assert!(!empty_required.all_lte(remaining));
    assert!(!batch_required.all_lte(remaining));
    assert_eq!(MessageQueue::footprint(origin.clone()), baseline_footprint);
    assert_eq!(root(), baseline_root);
    // ProofSize-only one-byte shortfall: ref_time fully funds the empty quote, proof_size is
    // one byte short. The actual search still selects the empty footprint and the handler must
    // refuse the empty-footprint settle without consuming its quote.
    let proof_shortfall = empty_required
      .checked_sub(&Weight::from_parts(0, 1))
      .unwrap();
    assert_eq!(proof_shortfall.ref_time(), empty_required.ref_time());
    assert_eq!(
      proof_shortfall.proof_size() + 1,
      empty_required.proof_size()
    );
    let proof_no_fit_meter = WeightMeter::with_limit(proof_shortfall);
    let selected = footprints.search_best_by(|batch_info| {
      let required = W::enqueue_xcmp_messages(first_page_pos, batch_info, true);
      if proof_no_fit_meter.can_consume(required) {
        core::cmp::Ordering::Less
      } else {
        core::cmp::Ordering::Greater
      }
    });
    assert_eq!(*selected, BatchFootprint::default());
    assert!(!proof_no_fit_meter.can_consume(empty_required));
    let proof_shortfall_allowance = decoded_prefix.checked_add(&proof_shortfall).unwrap();
    let (proof_processed, proof_consumed) = <XcmpQueue as XcmpMessageHandler>::handle_xcmp_messages(
      core::iter::once((sender, 1, wire.as_slice())),
      proof_shortfall_allowance,
    );
    assert_eq!(proof_processed, 1);
    assert_eq!(proof_consumed, decoded_prefix);
    assert!(proof_consumed.all_lte(proof_shortfall_allowance));
    let proof_remaining = proof_shortfall_allowance
      .checked_sub(&proof_consumed)
      .unwrap();
    assert_eq!(proof_remaining.ref_time(), empty_required.ref_time());
    assert_eq!(
      proof_remaining.proof_size() + 1,
      empty_required.proof_size()
    );
    assert!(!empty_required.all_lte(proof_remaining));
    assert_eq!(MessageQueue::footprint(origin.clone()), baseline_footprint);
    assert_eq!(root(), baseline_root);
    // Exact empty quote control: funding the empty-footprint quote exactly settles it and
    // enqueues zero messages; the batch is still dropped as out of weight, and the queue and
    // root stay unchanged independently of the later fitting control.
    let exact_empty_meter = WeightMeter::with_limit(empty_required);
    let selected = footprints.search_best_by(|batch_info| {
      let required = W::enqueue_xcmp_messages(first_page_pos, batch_info, true);
      if exact_empty_meter.can_consume(required) {
        core::cmp::Ordering::Less
      } else {
        core::cmp::Ordering::Greater
      }
    });
    assert_eq!(*selected, BatchFootprint::default());
    assert!(exact_empty_meter.can_consume(empty_required));
    let empty_quote_allowance = decoded_prefix.checked_add(&empty_required).unwrap();
    let (empty_quote_processed, empty_quote_consumed) =
      <XcmpQueue as XcmpMessageHandler>::handle_xcmp_messages(
        core::iter::once((sender, 1, wire.as_slice())),
        empty_quote_allowance,
      );
    assert_eq!(empty_quote_processed, 1);
    assert_eq!(empty_quote_consumed, empty_quote_allowance);
    assert!(empty_quote_consumed.all_lte(empty_quote_allowance));
    let empty_quote_remaining = empty_quote_allowance
      .checked_sub(&empty_quote_consumed)
      .unwrap();
    assert_eq!(empty_quote_remaining, Weight::zero());
    assert_eq!(MessageQueue::footprint(origin.clone()), baseline_footprint);
    assert_eq!(root(), baseline_root);
    // Fitting control: the complete batch charge fits exactly and enqueues one more message.
    let fitting_allowance = decoded_prefix.checked_add(&batch_required).unwrap();
    let (processed, consumed) = <XcmpQueue as XcmpMessageHandler>::handle_xcmp_messages(
      core::iter::once((sender, 1, wire.as_slice())),
      fitting_allowance,
    );
    assert_eq!(processed, 1);
    assert_eq!(consumed, fitting_allowance);
    assert!(consumed.all_lte(fitting_allowance));
    let fitted_footprint = MessageQueue::footprint(origin.clone());
    assert_eq!(fitted_footprint.storage.count, 2);
    assert_eq!(fitted_footprint.pages, 1);
    assert_ne!(root(), baseline_root);
    let pair = |weight: Weight| [weight.ref_time(), weight.proof_size()];
    println!(
      "XCMP_ENQUEUE_EMPTY_FOOTPRINT_SETTLE_V1 {}",
      serde_json::json!({
        "sender": u32::from(sender),
        "firstPagePos": first_page_pos,
        "bootstrap": pair(bootstrap),
        "decoderBase": pair(decoder_base),
        "decoderFull": pair(decoder_full),
        "batchRequired": pair(batch_required),
        "emptyFootprintRequired": pair(empty_required),
        "bootstrapStarvedConsumed": [0, 0],
        "decoderStarvedConsumed": pair(decoder_starved),
        "failingAllowance": pair(failing_allowance),
        "failureReported": pair(decoded_prefix),
        "failureRemaining": pair(remaining),
        "emptySettleShortfall": true,
        "emptyFootprintSelected": true,
        "proofSettleShortfall": true,
        "proofShortfallAllowance": pair(proof_shortfall_allowance),
        "proofShortfallReported": pair(proof_consumed),
        "proofShortfallRemaining": pair(proof_remaining),
        "emptyQuoteAllowance": pair(empty_quote_allowance),
        "emptyQuoteReported": pair(empty_quote_consumed),
        "emptyQuoteRemaining": pair(empty_quote_remaining),
        "emptyQuoteSettled": true,
        "fittingAllowance": pair(fitting_allowance),
        "fittingReported": pair(fitting_allowance),
        "custodyBeforeRefusals": 1,
        "custodyAfterRefusals": 1,
        "custodyAfterFitting": 2,
        "overReport": false,
        "qualifiesPrice": false,
      })
    );
  });
}

/// Guard for the later retryable page boundary after a successful first page in
/// `cumulus-pallet-xcmp-queue 0.36.0`: a later page is retried as a whole, so the batch prefix
/// it already enqueued rolls back with its suffix, while a non-retryable first page commits its
/// affordable prefix and drops the suffix. Resubmitting the failed page recovers its messages
/// exactly once.
#[test]
fn xcmp_later_retryable_page_rolls_back_after_first_page_and_recovers_exactly_once() {
  use polkadot_sdk::{
    cumulus_pallet_xcmp_queue::{WeightInfo, WeightInfoExt},
    cumulus_primitives_core::{AggregateMessageOrigin, XcmpMessageFormat, XcmpMessageHandler},
    frame_support::{BoundedSlice, traits::QueueFootprintQuery, weights::WeightMeter},
    pallet_message_queue::MaxMessageLenOf,
    staging_xcm::{
      VersionedXcm,
      latest::{Instruction::ClearOrigin, Xcm},
    },
  };
  type W = <Runtime as polkadot_sdk::cumulus_pallet_xcmp_queue::Config>::WeightInfo;
  seeded_test_ext().execute_with(|| {
    let sender = ParaId::from(1u32);
    let origin = AggregateMessageOrigin::Sibling(sender);
    let payload = VersionedXcm::from(Xcm::<RuntimeCall>(vec![ClearOrigin])).encode();
    let bounded: BoundedSlice<'_, u8, MaxMessageLenOf<Runtime>> =
      payload.as_slice().try_into().unwrap();
    let mut first_wire = XcmpMessageFormat::ConcatenatedVersionedXcm.encode();
    first_wire.extend_from_slice(&payload);
    let mut later_wire = XcmpMessageFormat::ConcatenatedVersionedXcm.encode();
    later_wire.extend_from_slice(&payload);
    later_wire.extend_from_slice(&payload);
    let root = || polkadot_sdk::sp_io::storage::root(crate::VERSION.state_version());
    let empty_root = root();
    assert_eq!(MessageQueue::footprint(origin.clone()).storage.count, 0);
    let bootstrap = W::uncached_enqueue_xcmp_messages();
    let decode = W::take_first_concatenated_xcm(payload.len().try_into().unwrap());
    let first_footprints =
      MessageQueue::get_batches_footprints(origin.clone(), core::iter::once(bounded), 1);
    assert_eq!(first_footprints.first_page_pos, 0);
    assert_eq!(first_footprints.footprints.len(), 1);
    let first_publication = W::enqueue_xcmp_messages(
      first_footprints.first_page_pos.try_into().unwrap(),
      &first_footprints.footprints[0],
      true,
    );
    let first_page_required = bootstrap
      .checked_add(&decode)
      .and_then(|weight| weight.checked_add(&first_publication))
      .unwrap();
    // Two messages on a cold first page: the first message is affordable, the second is not.
    // The non-retryable first page commits that prefix and drops the suffix.
    let cold_pair_footprints = MessageQueue::get_batches_footprints(
      origin.clone(),
      [bounded, bounded].into_iter(),
      1,
    );
    assert_eq!(cold_pair_footprints.first_page_pos, 0);
    assert_eq!(cold_pair_footprints.footprints.len(), 2);
    assert_eq!(cold_pair_footprints.footprints[0], first_footprints.footprints[0]);
    let cold_pair_full_publication = W::enqueue_xcmp_messages(
      cold_pair_footprints.first_page_pos.try_into().unwrap(),
      &cold_pair_footprints.footprints[1],
      true,
    );
    assert!(cold_pair_full_publication.any_gt(first_publication));
    assert!(!cold_pair_full_publication.all_lte(first_publication));
    let first_refusal_allowance = bootstrap
      .checked_add(&decode)
      .and_then(|weight| weight.checked_add(&decode))
      .and_then(|weight| weight.checked_add(&first_publication))
      .unwrap();
    // Establish first-page custody and derive the later page's warm quotes, then roll back.
    polkadot_sdk::sp_io::storage::start_transaction();
    let (first_processed, first_consumed) =
      <XcmpQueue as XcmpMessageHandler>::handle_xcmp_messages(
        core::iter::once((sender, 1, first_wire.as_slice())),
        first_page_required,
      );
    assert_eq!(first_processed, 1);
    assert_eq!(first_consumed, first_page_required);
    let root_after_first = root();
    let footprint_after_first = MessageQueue::footprint(origin.clone());
    assert_eq!(footprint_after_first.storage.count, 1);
    let later_footprints = MessageQueue::get_batches_footprints(
      origin.clone(),
      [bounded, bounded].into_iter(),
      1,
    );
    let later_pos: u32 = later_footprints.first_page_pos.try_into().unwrap();
    assert!(later_pos > 0);
    assert_eq!(later_footprints.footprints.len(), 2);
    assert_eq!(later_footprints.footprints[0].msgs_count, 1);
    assert_eq!(later_footprints.footprints[1].msgs_count, 2);
    let later_prefix_required =
      W::enqueue_xcmp_messages(later_pos, &later_footprints.footprints[0], false);
    let later_full_required =
      W::enqueue_xcmp_messages(later_pos, &later_footprints.footprints[1], false);
    assert!(later_full_required.any_gt(later_prefix_required));
    let later_decode = decode.checked_add(&decode).unwrap();
    let failing_allowance = first_page_required
      .checked_add(&later_decode)
      .and_then(|weight| weight.checked_add(&later_prefix_required))
      .unwrap();
    // After the first page and both decodes, the remaining allowance pays for the page's first
    // batch prefix exactly and cannot pay for the complete batch.
    let mut later_meter = WeightMeter::with_limit(failing_allowance);
    assert!(later_meter.try_consume(first_page_required).is_ok());
    assert!(later_meter.try_consume(later_decode).is_ok());
    let selected = later_footprints.search_best_by(|batch_info| {
      let required = W::enqueue_xcmp_messages(later_pos, batch_info, false);
      if later_meter.can_consume(required) {
        core::cmp::Ordering::Less
      } else {
        core::cmp::Ordering::Greater
      }
    });
    assert_eq!(selected.msgs_count, 1);
    assert!(!later_meter.can_consume(later_full_required));
    assert!(later_meter.try_consume(later_prefix_required).is_ok());
    assert_eq!(later_meter.consumed(), failing_allowance);
    polkadot_sdk::sp_io::storage::rollback_transaction();
    assert_eq!(root(), empty_root);
    assert_eq!(MessageQueue::footprint(origin.clone()).storage.count, 0);
    // First-page non-retryable control: the same shortfall pays the prefix and leaves the suffix
    // dropped, committing one queued message and reporting the page processed.
    polkadot_sdk::sp_io::storage::start_transaction();
    let (first_refusal_processed, first_refusal_consumed) =
      <XcmpQueue as XcmpMessageHandler>::handle_xcmp_messages(
        core::iter::once((sender, 1, later_wire.as_slice())),
        first_refusal_allowance,
      );
    assert_eq!(first_refusal_processed, 1);
    assert_eq!(first_refusal_consumed, first_refusal_allowance);
    assert!(first_refusal_consumed.all_lte(first_refusal_allowance));
    assert_eq!(MessageQueue::footprint(origin.clone()), footprint_after_first);
    assert_eq!(root(), root_after_first);
    polkadot_sdk::sp_io::storage::rollback_transaction();
    assert_eq!(root(), empty_root);
    // Later retryable page after a successful first page with the same shortfall: the first
    // page remains committed as the processed prefix, while the later page's enqueued batch
    // prefix and dropped suffix both roll back.
    let (combined_processed, combined_consumed) =
      <XcmpQueue as XcmpMessageHandler>::handle_xcmp_messages(
        [
          (sender, 1, first_wire.as_slice()),
          (sender, 2, later_wire.as_slice()),
        ]
        .into_iter(),
        failing_allowance,
      );
    assert_eq!(combined_processed, 1);
    assert_eq!(combined_consumed, failing_allowance);
    assert!(combined_consumed.all_lte(failing_allowance));
    assert_eq!(MessageQueue::footprint(origin.clone()), footprint_after_first);
    assert_eq!(root(), root_after_first);
    assert_ne!(root(), empty_root);
    // Resubmitting the failed page as a fresh first sender batch requires the bootstrap and the
    // first-batch tail proof again, and recovers both messages exactly once.
    let recovery_footprints = MessageQueue::get_batches_footprints(
      origin.clone(),
      [bounded, bounded].into_iter(),
      1,
    );
    assert_eq!(
      recovery_footprints.first_page_pos,
      later_footprints.first_page_pos
    );
    assert_eq!(recovery_footprints.footprints, later_footprints.footprints);
    let recovery_pos: u32 = recovery_footprints.first_page_pos.try_into().unwrap();
    let recovery_publication = W::enqueue_xcmp_messages(
      recovery_pos,
      &recovery_footprints.footprints[1],
      true,
    );
    assert!(recovery_publication.any_gt(later_full_required));
    let recovery_allowance = bootstrap
      .checked_add(&later_decode)
      .and_then(|weight| weight.checked_add(&recovery_publication))
      .unwrap();
    let (recovered_processed, recovered_consumed) =
      <XcmpQueue as XcmpMessageHandler>::handle_xcmp_messages(
        core::iter::once((sender, 2, later_wire.as_slice())),
        recovery_allowance,
      );
    assert_eq!(recovered_processed, 1);
    assert_eq!(recovered_consumed, recovery_allowance);
    let recovered_footprint = MessageQueue::footprint(origin.clone());
    assert_eq!(recovered_footprint.storage.count, 3);
    assert_eq!(
      recovered_footprint.storage.count,
      footprint_after_first.storage.count + 2
    );
    assert_ne!(root(), root_after_first);
    let pair = |weight: Weight| [weight.ref_time(), weight.proof_size()];
    println!(
      "XCMP_LATER_RETRYABLE_PAGE_ROLLBACK_V1 {}",
      serde_json::json!({
        "firstPageRequired": pair(first_page_required),
        "laterPrefixRequired": pair(later_prefix_required),
        "laterFullRequired": pair(later_full_required),
        "failingAllowance": pair(failing_allowance),
        "combinedProcessedPages": combined_processed,
        "combinedReported": pair(combined_consumed),
        "firstPageCustody": footprint_after_first.storage.count,
        "custodyAfterRollback": footprint_after_first.storage.count,
        "rootRestoredToFirstPage": true,
        "firstPageRefusalProcessedPages": first_refusal_processed,
        "firstPageRefusalReported": pair(first_refusal_consumed),
        "firstPageRefusalCommittedPrefix": footprint_after_first.storage.count,
        "recoveryAllowance": pair(recovery_allowance),
        "recoveryReported": pair(recovered_consumed),
        "custodyAfterRecovery": recovered_footprint.storage.count,
        "recoveredExactlyOnce": true,
        "scope": "selected vendored XCMP 0.36 later retry rollback and first-page prefix drop; no physical pricing",
      })
    );
  });
}
