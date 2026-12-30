//! Actors pallet configuration for the DEOS reference runtime.
//!
//! Wires the two adapter traits (`AssetOps`, `DexOps`) to concrete runtime pallets:
//! - Native token: `pallet-balances`
//! - Foreign assets: `pallet-assets`
//! - Swaps: DEOS Router
//! - Liquidity: Asset Conversion

use super::*;
use codec::Encode;
use primitives::{AssetKind, ecosystem};

use polkadot_sdk::frame_support::traits::{
  Currency, Get, StorageInfoTrait,
  fungible::{Inspect as NativeInspect, Mutate as NativeMutate},
  fungibles::{Inspect as FungiblesInspect, Mutate as FungiblesMutate},
  tokens::{DepositConsequence, Fortitude, Precision, Preservation, Provenance},
};
use polkadot_sdk::pallet_asset_conversion::PoolLocator;
use polkadot_sdk::sp_core::U256;
use polkadot_sdk::{
  sp_runtime::{DispatchError, DispatchResult, Perbill, TokenError},
  sp_weights::Weight,
};

use crate::{AssetConversion, RuntimeOrigin, Timestamp};
use pallet_deos_actors::{
  ActorPrepassContext, ActorType, AdmissionCertificateAuthority,
  AdmissionCertificateAuthorityProvider, AssetOps, BalanceTransitionIngress, DexOps,
  DexSwapOutcome, ExecutionContext, FeeCollector, FundingAuthority, LiquidityOps,
  StepControlExecution, StepControlOutcome, StepControlPhase, StepControlPlacement,
  StepControlWeightProvider, Task, TaskEffectWeightProvider, TaskFailure,
  WeightInfo as ActorsWeightInfo,
};

parameter_types! {
  // --- Identity and ownership ---

  pub const ActorsPalletId: PalletId = PalletId(*ecosystem::pallet_ids::ACTORS_PALLET_ID);
  pub const ActorFeeNativeAssetId: AssetKind = AssetKind::Native;
  pub const ActorCadenceTickMillis: u64 = ecosystem::params::ACTOR_CADENCE_TICK_MILLIS;
  /// User Actors slot capacity per owner; System Actors is not constrained by this limit
  pub const ActorMaxOwnerSlots: u8 = 255;

  // --- Execution-plan and task bounds ---

  /// Independent structural ceilings, not a Cartesian admission promise. Creation derives the
  /// authored Contract geometry and admits it only when its complete per-Contract resource
  /// envelope fits the guaranteed Actor service floor.
  pub const ActorMaxContractSteps: u32 = 12;
  pub const ActorMaxParkedBalanceWatches: u32 = 1;
  pub const ActorMaxFundingTrackedAssets: u32 = 40;
  pub const ActorMaxPreconditionClauses: u32 = 4;
  pub const ActorMaxPredicatesPerClause: u32 = 4;
  pub const ActorMaxPredicatesPerStep: u32 = 4;

  // --- Trigger and schedule bounds ---

  pub const ActorTargetBlockTime: u64 = 6;
  pub const ActorMaxExecutionDelayBlocks: BlockNumber = 52_596_000;
  pub const ActorMaxTemporalDelayTicks: u64 = 631_152_000;
  pub const ActorMinWindowLength: BlockNumber = 100;
  pub const ActorMaxWhitelistSize: u32 = 16;

  // --- Scheduler controls ---

  /// Defense-in-depth count ceiling; RefTime and ProofSize admission remain primary.
  pub const ActorMaxExecutionsPerBlock: u32 = 1_000;
  pub const ActorMaxQueueLength: u32 = 10_000;
  /// Balanced production granularity selected from 32/64/128 production-Wasm evidence.
  pub const ActorQueuePageSize: u32 = 64;
  /// Production temporal page granularity selected from 32/64/128 Wasm operation evidence.
  pub const ActorWakeupPageSize: u32 = 32;
  pub const ActorMaxQueueEntriesScannedPerBlock: u32 = 10_000;
  pub const ActorMaxWakeupsPerBlock: u32 = 512;
  /// Dedicated overdue-wakeup worker envelope: one worst-case complete wakeup unit plus cursor
  /// probe remains inside it (spec 15.2.9), and it stays below the guaranteed on_idle headroom.
  pub ActorWakeupWeightLimit: Weight = Perbill::from_percent(14) * MAXIMUM_BLOCK_WEIGHT;
  pub ActorOnIdleReserve: Weight =
    MIN_ON_IDLE_RESERVE_RATIO * MAXIMUM_BLOCK_WEIGHT;
  /// Mandatory cutoff capture is Actor-specific control work, never fixed-context work.
  pub ActorControlInitializationWeight: Weight =
    <crate::weights::pallet_deos_actors::SubstrateWeight<Runtime> as pallet_deos_actors::WeightInfo>::scheduler_on_initialize_cutoff();
  // --- Lifecycle and sweep controls ---

  pub const ActorMaxConsecutiveFailures: u32 = 10;
  pub const ActorMaxRetryAttempts: u32 = 10;
  pub const ActorMaxAutoCloseNonceHorizon: u64 = 10_000;
  pub const ActorMinUserBalance: Balance = 5 * ExistentialDeposit::get();
  pub const ActorMaxSweepBatch: u32 = 5;

  // --- Starvation safeguard controls ---

  pub const ActorMaxIdleStarvationBlocks: u32 = 25;
  /// Maximum number of active Actors instances. Bounds the BTreeSet storage.
  /// Set to 10,000 for production use cases with high automation density.
  pub const ActorMaxActiveActors: u32 = 10_000;
  // --- Economic parameters ---

  pub const ActorMaxSystemPriceDeviation: Perbill =
    ecosystem::params::MAX_SYSTEM_PRICE_DEVIATION;
  pub const ActorMaxSystemReferenceAgeBlocks: u32 =
    ecosystem::params::MAX_SYSTEM_REFERENCE_AGE_BLOCKS;

  /// Non-refundable opening fee routed to `FeeSink`.
  pub const ActorCreationFee: Balance = 2 * ExistentialDeposit::get();
  /// Fixed accounting owner for each present Actor-state component.
  pub const ActorStateHoldBase: Balance = ExistentialDeposit::get();
  /// Linear refundable price for each retained SCALE byte.
  pub const ActorStateHoldPerByte: Balance = MICRO_UNIT;
}

pub struct ActorMinUserBalanceGuard;

impl Get<Balance> for ActorMinUserBalanceGuard {
  fn get() -> Balance {
    ActorMinUserBalance::get().max(ExistentialDeposit::get())
  }
}

fn ensure_user_action_fee_capacity(
  who: &AccountId,
  effect_weight: Weight,
) -> Result<(), TaskFailure> {
  let action =
    <crate::WeightToFee as polkadot_sdk::sp_weights::WeightToFee>::weight_to_fee(&effect_weight);
  let required = ActorMinUserBalanceGuard::get()
    .checked_add(action)
    .ok_or_else(|| {
      TaskFailure::permanent(DispatchError::Arithmetic(
        polkadot_sdk::sp_runtime::ArithmeticError::Overflow,
      ))
    })?;
  if TmctolAssetOps::balance(who, AssetKind::Native) < required {
    return Err(TaskFailure::permanent(DispatchError::Token(
      TokenError::FundsUnavailable,
    )));
  }
  Ok(())
}

fn active_actor_type(who: &AccountId) -> Option<ActorType> {
  crate::Actors::sovereign_index(who.clone())
    .and_then(pallet_deos_actors::ActorSemanticStates::<Runtime>::get)
    .and_then(|state| match state {
      pallet_deos_actors::ActorSemanticState::Active(record)
        if record.identity.sovereign_account == *who =>
      {
        Some(record.identity.actor_class.actor_type())
      }
      _ => None,
    })
}

fn is_active_user_actor(who: &AccountId) -> bool {
  active_actor_type(who) == Some(ActorType::User)
}

fn with_user_action_fee_capacity<R>(
  context: &ExecutionContext<'_, AccountId>,
  effect_weight: Weight,
  effect: impl FnOnce() -> Result<R, TaskFailure>,
) -> Result<R, TaskFailure> {
  if context.actor_type != ActorType::User {
    return effect();
  }
  polkadot_sdk::frame_support::storage::with_transaction(|| {
    let result = effect().and_then(|value| {
      // New consumer references can reduce spendability even without an auxiliary native debit.
      ensure_user_action_fee_capacity(context.actor, effect_weight)?;
      Ok(value)
    });
    match result {
      Ok(value) => polkadot_sdk::frame_support::storage::TransactionOutcome::Commit(Ok(value)),
      Err(error) => polkadot_sdk::frame_support::storage::TransactionOutcome::Rollback(Err(error)),
    }
  })
}

/// Canonical unified fee-collection boundary for Actors charges.
///
/// The collector transfers every opening, evaluation, and execution fee in full to the Fee Sink
/// System Actors. Phase-specific allocation happens later through that actor's bounded
/// execution plan rather than inside the collection path.
pub struct TmctolFeeCollector;

impl FeeCollector<AccountId, AssetKind, Balance> for TmctolFeeCollector {
  fn collect_fee(
    payer: &AccountId,
    fee_sink: &AccountId,
    _native_asset: AssetKind,
    amount: Balance,
  ) -> DispatchResult {
    if amount == 0 {
      return Ok(());
    }
    TmctolAssetOps::transfer_native_ledger_only(payer, fee_sink, amount)
      .map_err(|failure| failure.error)
  }
}

pub struct ActorFeeRecipient;
impl Get<crate::AccountId> for ActorFeeRecipient {
  fn get() -> crate::AccountId {
    crate::Actors::sovereign_account_id_system(ecosystem::actor_ids::FEE_SINK_ACTORS_ID)
  }
}

pub struct RuntimeStepControlWeight;

/// Whether a generated control envelope already covers invocation-receipt deposition.
enum InvocationReceiptCoverage {
  Separate,
  Included,
}

impl RuntimeStepControlWeight {
  /// Measured maximum-policy/monitor inspection owner, used as the policy component of Step
  /// control and of the separate Service inspection price.
  fn policy_inspection_weight() -> Weight {
    <crate::weights::pallet_deos_actors::SubstrateWeight<Runtime> as ActorsWeightInfo>
      ::behavior_service_inspection()
  }

  fn component_max(left: Weight, right: Weight) -> Weight {
    Weight::from_parts(
      left.ref_time().max(right.ref_time()),
      left.proof_size().max(right.proof_size()),
    )
  }

  fn current_predicate_weight(units: u32) -> Weight {
    type ControlWeights = crate::weights::pallet_deos_actors::SubstrateWeight<Runtime>;
    let count = units.min(ActorMaxPredicatesPerStep::get());
    if count == 0 {
      return Weight::zero();
    }
    let weight = Self::component_max(
      ControlWeights::predicate_set_evaluation(count),
      ControlWeights::predicate_asset_evaluation(count),
    );
    if count >= 2 {
      Self::component_max(
        weight,
        ControlWeights::predicate_observation_heavy_evaluation(count - 1),
      )
    } else {
      weight
    }
  }
}

impl RuntimeStepControlWeight {
  fn user_opening_control_weight(tail_chunks: u32) -> Weight {
    type ControlWeights = crate::weights::pallet_deos_actors::SubstrateWeight<Runtime>;
    if tail_chunks == 0 {
      ControlWeights::scheduler_inner_opening_user_complete_header_max()
    } else {
      ControlWeights::scheduler_inner_opening_user_complete_header_max_tail(tail_chunks)
    }
  }

  fn opening_progress_control_weight(tail_chunks: u32) -> Weight {
    type ControlWeights = crate::weights::pallet_deos_actors::SubstrateWeight<Runtime>;
    // The shared context has no Actor class axis; cover both complete measured owners.
    Self::component_max(
      ControlWeights::scheduler_inner_opening_progress_min(tail_chunks),
      ControlWeights::scheduler_inner_opening_user_progress_min(tail_chunks),
    )
  }

  fn suspended_tail_retry_control_weight(steps: u32, predicates: u32) -> Weight {
    type ControlWeights = crate::weights::pallet_deos_actors::SubstrateWeight<Runtime>;
    Self::component_max(
      ControlWeights::scheduler_inner_suspended_tail_retry(steps, predicates),
      ControlWeights::scheduler_inner_suspended_user_tail_retry(steps, predicates),
    )
  }

  fn suspended_tail_progress_control_weight(steps: u32, predicates: u32) -> Weight {
    type ControlWeights = crate::weights::pallet_deos_actors::SubstrateWeight<Runtime>;
    // Retain the legacy System inclusive upper; the User profile has a pure Control boundary.
    Self::component_max(
      ControlWeights::scheduler_inner_suspended_tail_progress(steps, predicates),
      ControlWeights::scheduler_inner_suspended_user_tail_progress(steps, predicates),
    )
  }

  // Bind each finite User profile, including components hidden by the shared maximum.
  fn production_weight_identity_from_user_profiles(
    user_opening: &[Weight],
    user_progress: &[Weight],
    user_tail_retry: &[Weight],
    user_tail_progress: &[Weight],
  ) -> Option<[u8; 32]> {
    type ControlWeights = crate::weights::pallet_deos_actors::SubstrateWeight<Runtime>;
    let tail_plan = (1..=4)
      .map(ControlWeights::current_step_plan_running_tail)
      .collect::<alloc::vec::Vec<_>>();
    let maximum_opening_tail_chunks = ActorMaxContractSteps::get()
      .saturating_sub(1)
      .div_ceil(pallet_deos_actors::MAX_STEPS_PER_TAIL_CHUNK);
    let opening_failed = (0..=maximum_opening_tail_chunks)
      .map(|tail_chunks| {
        (
          ControlWeights::scheduler_inner_opening_failed_min(tail_chunks),
          ControlWeights::scheduler_inner_opening_failed_max(tail_chunks),
        )
      })
      .collect::<alloc::vec::Vec<_>>();
    let opening_retry = (0..=maximum_opening_tail_chunks)
      .map(|tail_chunks| {
        (
          ControlWeights::scheduler_inner_opening_retry_min(tail_chunks),
          ControlWeights::scheduler_inner_opening_retry_max(tail_chunks),
        )
      })
      .collect::<alloc::vec::Vec<_>>();
    let opening_complete = (0..=maximum_opening_tail_chunks)
      .map(|tail_chunks| {
        (
          ControlWeights::scheduler_inner_opening_complete_min(tail_chunks),
          ControlWeights::scheduler_inner_opening_complete_max(tail_chunks),
        )
      })
      .collect::<alloc::vec::Vec<_>>();
    let opening_progress = (1..=maximum_opening_tail_chunks)
      .map(|tail_chunks| {
        (
          ControlWeights::scheduler_inner_opening_progress_min(tail_chunks),
          ControlWeights::scheduler_inner_opening_progress_max(tail_chunks),
        )
      })
      .collect::<alloc::vec::Vec<_>>();
    let running_complete = (1..=4)
      .flat_map(|steps| {
        (0..=ActorMaxPredicatesPerStep::get()).map(move |predicates| {
          ControlWeights::scheduler_inner_running_complete(steps, predicates)
        })
      })
      .collect::<alloc::vec::Vec<_>>();
    let running_progress = (2..=4)
      .flat_map(|steps| {
        (0..=ActorMaxPredicatesPerStep::get()).map(move |predicates| {
          ControlWeights::scheduler_inner_running_progress(steps, predicates)
        })
      })
      .collect::<alloc::vec::Vec<_>>();
    let suspended_tail_retry = (1..=4)
      .flat_map(|steps| {
        (0..=ActorMaxPredicatesPerStep::get()).map(move |predicates| {
          ControlWeights::scheduler_inner_suspended_tail_retry(steps, predicates)
        })
      })
      .collect::<alloc::vec::Vec<_>>();
    let suspended_tail_complete = (1..=4)
      .flat_map(|steps| {
        (0..=ActorMaxPredicatesPerStep::get()).map(move |predicates| {
          ControlWeights::scheduler_inner_suspended_tail_complete(steps, predicates)
        })
      })
      .collect::<alloc::vec::Vec<_>>();
    let suspended_tail_progress = (2..=4)
      .flat_map(|steps| {
        (0..=ActorMaxPredicatesPerStep::get()).map(move |predicates| {
          ControlWeights::scheduler_inner_suspended_tail_progress(steps, predicates)
        })
      })
      .collect::<alloc::vec::Vec<_>>();
    let maximum_tail_amount_source_entries = ActorMaxContractSteps::get()
      .saturating_sub(1)
      .saturating_mul(2);
    let maximum_current_predicates = ActorMaxPredicatesPerStep::get();
    let maximum_opening_head_current_predicates = maximum_current_predicates.saturating_sub(1);
    let suspended_head_retry = [
      ControlWeights::scheduler_inner_suspended_head_retry(0, 0),
      ControlWeights::scheduler_inner_suspended_head_retry(
        maximum_tail_amount_source_entries,
        maximum_current_predicates,
      ),
    ];
    let suspended_head_complete = [
      ControlWeights::scheduler_inner_suspended_head_complete(0),
      ControlWeights::scheduler_inner_suspended_head_complete(maximum_current_predicates),
    ];
    let suspended_head_progress = [
      ControlWeights::scheduler_inner_suspended_head_progress(0, 0),
      ControlWeights::scheduler_inner_suspended_head_progress(
        maximum_tail_amount_source_entries,
        maximum_current_predicates,
      ),
    ];
    let suspended_head_opening_retry = [
      ControlWeights::scheduler_inner_suspended_head_opening_retry(0, 0),
      ControlWeights::scheduler_inner_suspended_head_opening_retry(
        maximum_tail_amount_source_entries,
        maximum_opening_head_current_predicates,
      ),
    ];
    let suspended_head_opening_complete = [
      ControlWeights::scheduler_inner_suspended_head_opening_complete(0),
      ControlWeights::scheduler_inner_suspended_head_opening_complete(
        maximum_opening_head_current_predicates,
      ),
    ];
    let suspended_head_opening_progress = [
      ControlWeights::scheduler_inner_suspended_head_opening_progress(0, 0),
      ControlWeights::scheduler_inner_suspended_head_opening_progress(
        maximum_tail_amount_source_entries,
        maximum_opening_head_current_predicates,
      ),
    ];
    let opening_tail_chunks = (0..=ActorMaxContractSteps::get()
      .saturating_sub(1)
      .div_ceil(pallet_deos_actors::MAX_STEPS_PER_TAIL_CHUNK))
      .map(ControlWeights::contract_geometry_reconstruct)
      .collect::<alloc::vec::Vec<_>>();
    let current_predicates = (1..=ActorMaxPredicatesPerStep::get())
      .map(|count| {
        (
          ControlWeights::predicate_set_evaluation(count),
          ControlWeights::predicate_asset_evaluation(count),
          (count >= 2).then(|| ControlWeights::predicate_observation_heavy_evaluation(count - 1)),
        )
      })
      .collect::<alloc::vec::Vec<_>>();
    Some(
      (
        *b"DEOS_ACTOR_STEP_CONTROL_WEIGHT",
        *b"DEOS_ACTOR_CONTROL_ACTUAL_V17",
        (
          ControlWeights::service_round_begin_populated(),
          ControlWeights::service_round_probe_eligible(),
          ControlWeights::scheduler_actor_state_probe(),
          ControlWeights::service_round_admit_eligible(),
          ControlWeights::service_member_retire_interior(),
          ControlWeights::service_member_retire_pair_cursor(),
          ControlWeights::service_member_retire_singleton(),
        ),
        (
          ControlWeights::scheduler_inner_zero_step_complete(),
          ControlWeights::scheduler_paged_execute_opening_max(),
          opening_failed,
          opening_retry,
          opening_complete,
          opening_progress,
          user_opening,
          user_progress,
        ),
        ControlWeights::current_step_plan_opening_head(),
        ControlWeights::current_step_plan_suspended_head(),
        tail_plan,
        (
          running_complete,
          running_progress,
          suspended_tail_retry,
          suspended_tail_complete,
          suspended_tail_progress,
          (user_tail_retry, user_tail_progress),
          suspended_head_retry,
          suspended_head_complete,
          suspended_head_progress,
          suspended_head_opening_retry,
          suspended_head_opening_complete,
          suspended_head_opening_progress,
        ),
        opening_tail_chunks,
        current_predicates,
        ControlWeights::run_progress(),
        ControlWeights::run_suspend(),
        ControlWeights::run_complete(),
        (
          ControlWeights::service_member_to_deadline_new_key(),
          ControlWeights::close_actor(),
          ControlWeights::fee_collection(),
          ControlWeights::action_invocation_receipt(),
        ),
      )
        .using_encoded(polkadot_sdk::sp_io::hashing::blake2_256),
    )
  }
}

#[cfg(test)]
#[path = "../tests/actor_control_weight_identity.rs"]
mod control_weight_identity_tests;

impl StepControlWeightProvider<pallet_deos_actors::StepOf<Runtime>> for RuntimeStepControlWeight {
  /// The measured owner covers the maximum policy geometry, which bounds every admitted policy, so
  /// the host price does not depend on the requested context. A context that demands more bytes or
  /// atoms than the configured maxima cannot be admitted, so no separate refusal is needed here.
  fn maximum_behavior_service_inspection_weight(
    _bounds: pallet_deos_actors::BehaviorServiceInspectionWeightContext,
  ) -> Option<polkadot_sdk::sp_weights::Weight> {
    Some(Self::policy_inspection_weight())
  }

  /// Complete current-Step control with a policy: the ordinary measured step control plus the
  /// measured policy authentication load. Both owners are measured and disjoint -- the inspection
  /// owner measures only the policy/monitor load -- so this is a sum of measured work rather than
  /// an inferred surcharge or a coefficient.
  fn maximum_behavior_control_weight(
    context: pallet_deos_actors::StepControlWeightContext,
    step: &pallet_deos_actors::StepOf<Runtime>,
    _behavior: pallet_deos_actors::BehaviorControlWeightContext,
  ) -> Option<polkadot_sdk::sp_weights::Weight> {
    Self::maximum_control_weight(context, step)?.checked_add(&Self::policy_inspection_weight())
  }

  fn actual_behavior_control_weight(
    context: pallet_deos_actors::StepControlWeightContext,
    step: &pallet_deos_actors::StepOf<Runtime>,
    _behavior: pallet_deos_actors::BehaviorControlWeightContext,
    maximum: polkadot_sdk::sp_weights::Weight,
    execution: StepControlExecution,
  ) -> Option<polkadot_sdk::sp_weights::Weight> {
    // The caller hands over the complete reserved control envelope, which already contains the
    // policy authentication load, so the ordinary owner must be bounded by the remainder to keep
    // the actual control work inside the reservation.
    let maximum = maximum.checked_sub(&Self::policy_inspection_weight())?;
    Self::actual_control_weight(context, step, maximum, execution)?
      .checked_add(&Self::policy_inspection_weight())
  }

  /// Complete zero-Step policy control: the measured zero-Step completion owner plus the measured
  /// policy authentication load. Both owners are measured and disjoint, so this is a sum of
  /// measured work rather than an inferred coefficient.
  fn maximum_behavior_zero_step_control_weight(
    _behavior: pallet_deos_actors::BehaviorControlWeightContext,
  ) -> Option<polkadot_sdk::sp_weights::Weight> {
    crate::weights::pallet_deos_actors::SubstrateWeight::<Runtime>::scheduler_inner_zero_step_complete()
      .checked_add(&Self::policy_inspection_weight())
  }

  /// The zero-Step service envelope is the same measured pair: the completion control and the
  /// policy load, with no authored Step to price.
  fn maximum_behavior_zero_step_service_weight(
    _bounds: pallet_deos_actors::BehaviorServiceInspectionWeightContext,
  ) -> Option<polkadot_sdk::sp_weights::Weight> {
    crate::weights::pallet_deos_actors::SubstrateWeight::<Runtime>::scheduler_inner_zero_step_complete()
      .checked_add(&Self::policy_inspection_weight())
  }

  /// The settled zero-Step control is the reserved envelope itself, split so the policy load is
  /// never added twice.
  fn actual_behavior_zero_step_control_weight(
    _behavior: pallet_deos_actors::BehaviorControlWeightContext,
    maximum: polkadot_sdk::sp_weights::Weight,
    _closed: bool,
  ) -> Option<polkadot_sdk::sp_weights::Weight> {
    let plain = maximum.checked_sub(&Self::policy_inspection_weight())?;
    plain.checked_add(&Self::policy_inspection_weight())
  }

  fn production_weight_identity() -> Option<[u8; 32]> {
    let maximum_tail_chunks = ActorMaxContractSteps::get()
      .saturating_sub(1)
      .div_ceil(pallet_deos_actors::MAX_STEPS_PER_TAIL_CHUNK);
    let user_opening = (0..=maximum_tail_chunks)
      .map(Self::user_opening_control_weight)
      .collect::<alloc::vec::Vec<_>>();
    let user_progress = (1..=maximum_tail_chunks)
      .map(crate::weights::pallet_deos_actors::SubstrateWeight::<Runtime>::scheduler_inner_opening_user_progress_min)
      .collect::<alloc::vec::Vec<_>>();
    type ControlWeights = crate::weights::pallet_deos_actors::SubstrateWeight<Runtime>;
    let user_tail_retry = (1..=pallet_deos_actors::MAX_STEPS_PER_TAIL_CHUNK)
      .flat_map(|steps| {
        (0..=ActorMaxPredicatesPerStep::get()).map(move |predicates| {
          ControlWeights::scheduler_inner_suspended_user_tail_retry(steps, predicates)
        })
      })
      .collect::<alloc::vec::Vec<_>>();
    let user_tail_progress = (2..=pallet_deos_actors::MAX_STEPS_PER_TAIL_CHUNK)
      .flat_map(|steps| {
        (0..=ActorMaxPredicatesPerStep::get()).map(move |predicates| {
          ControlWeights::scheduler_inner_suspended_user_tail_progress(steps, predicates)
        })
      })
      .collect::<alloc::vec::Vec<_>>();
    Self::production_weight_identity_from_user_profiles(
      &user_opening,
      &user_progress,
      &user_tail_retry,
      &user_tail_progress,
    )
  }

  fn maximum_control_weight(
    context: pallet_deos_actors::StepControlWeightContext,
    step: &pallet_deos_actors::StepOf<Runtime>,
  ) -> Option<Weight> {
    Self::maximum_control_without_collection(context, step)?
      .checked_add(&Self::action_collection_allowance(step))
  }

  fn actual_control_weight(
    context: pallet_deos_actors::StepControlWeightContext,
    step: &pallet_deos_actors::StepOf<Runtime>,
    maximum: Weight,
    execution: StepControlExecution,
  ) -> Option<Weight> {
    let allowance = Self::action_collection_allowance(step);
    let receipt = Self::action_receipt_allowance(step);
    let invoked = execution.task_effect == pallet_deos_actors::TaskEffectExecution::Invoked;
    if execution.action_fee_collected && (allowance == Weight::zero() || !invoked) {
      return None;
    }
    if execution.phase == StepControlPhase::Opening
      && Self::maximum_control_weight(context, step)? != maximum
    {
      return None;
    }
    let (base, receipt_coverage) =
      Self::base_actual_control_weight(context, step, maximum.checked_sub(&allowance)?, execution)?;
    let receipt = match receipt_coverage {
      InvocationReceiptCoverage::Separate if invoked => receipt,
      InvocationReceiptCoverage::Separate | InvocationReceiptCoverage::Included => Weight::zero(),
    };
    let actual = base
      .checked_add(&receipt)?
      .checked_add(&if execution.action_fee_collected {
        allowance
      } else {
        Weight::zero()
      })?;
    actual.all_lte(maximum).then_some(actual)
  }
}

impl RuntimeStepControlWeight {
  fn action_receipt_allowance(step: &pallet_deos_actors::StepOf<Runtime>) -> Weight {
    if matches!(step.task, Task::StopCycle) && step.precondition.is_none() {
      Weight::zero()
    } else {
      crate::weights::pallet_deos_actors::SubstrateWeight::<Runtime>::action_invocation_receipt()
    }
  }

  fn action_collection_allowance(step: &pallet_deos_actors::StepOf<Runtime>) -> Weight {
    if matches!(step.task, Task::StopCycle) {
      Weight::zero()
    } else {
      crate::weights::pallet_deos_actors::SubstrateWeight::<Runtime>::fee_collection()
    }
  }

  fn maximum_control_without_collection(
    context: pallet_deos_actors::StepControlWeightContext,
    step: &pallet_deos_actors::StepOf<Runtime>,
  ) -> Option<Weight> {
    Self::base_maximum_control_weight(context, step)?
      .checked_add(&Self::action_receipt_allowance(step))
  }

  fn base_maximum_control_weight(
    context: pallet_deos_actors::StepControlWeightContext,
    _: &pallet_deos_actors::StepOf<Runtime>,
  ) -> Option<Weight> {
    type ControlWeights = crate::weights::pallet_deos_actors::SubstrateWeight<Runtime>;
    // Admission and execution both describe only the current Step's predicates. There is no
    // second Opening evaluation axis; doubled predicate contexts cannot come from a Contract.
    let maximum_evaluation_units = ActorMaxPredicatesPerStep::get();
    let maximum_opening_tail_chunks = ActorMaxContractSteps::get()
      .saturating_sub(1)
      .div_ceil(pallet_deos_actors::MAX_STEPS_PER_TAIL_CHUNK);
    if context.predicate_evaluation_units > maximum_evaluation_units
      || context.opening_tail_chunks > maximum_opening_tail_chunks
      || context.cursor > 0 && context.opening_tail_chunks != 0
    {
      return None;
    }
    let plan = if context.cursor == 0 {
      if context.steps_in_fragment != 1 {
        return None;
      }
      Self::component_max(
        ControlWeights::current_step_plan_opening_head(),
        ControlWeights::current_step_plan_suspended_head(),
      )
    } else {
      if context.steps_in_fragment == 0 || context.steps_in_fragment > 4 {
        return None;
      }
      ControlWeights::current_step_plan_running_tail(context.steps_in_fragment)
    };
    let opening_tail = if context.opening_tail_chunks == 0 {
      Weight::zero()
    } else {
      ControlWeights::contract_geometry_reconstruct(context.opening_tail_chunks)
        .checked_sub(&ControlWeights::contract_geometry_reconstruct(0))?
    };
    let current_predicates = Self::current_predicate_weight(context.predicate_evaluation_units);
    let commit = Self::component_max(
      Self::component_max(
        ControlWeights::run_progress(),
        ControlWeights::run_suspend(),
      ),
      ControlWeights::run_complete(),
    );
    let placement = Self::component_max(
      ControlWeights::service_round_admit_eligible(),
      ControlWeights::service_member_to_deadline_new_key(),
    );
    let composed = plan
      .saturating_add(opening_tail)
      .saturating_add(current_predicates)
      .saturating_add(commit)
      .saturating_add(placement);
    let minimal_opening = context.cursor == 0 && context.predicate_evaluation_units == 0;
    let user_completion = Self::user_opening_control_weight(context.opening_tail_chunks);
    let composed = if minimal_opening {
      let non_progress_min = Self::component_max(
        ControlWeights::scheduler_inner_opening_failed_min(context.opening_tail_chunks),
        Self::component_max(
          ControlWeights::scheduler_inner_opening_retry_min(context.opening_tail_chunks),
          Self::component_max(
            ControlWeights::scheduler_inner_opening_complete_min(context.opening_tail_chunks),
            user_completion,
          ),
        ),
      );
      let direct = if context.opening_tail_chunks == 0 {
        non_progress_min
      } else {
        Self::component_max(
          non_progress_min,
          Self::opening_progress_control_weight(context.opening_tail_chunks),
        )
      };
      Self::component_max(composed, direct)
    } else {
      composed
    };
    if context.cursor == 0 {
      let maximum_tail_amount_source_entries = ActorMaxContractSteps::get()
        .saturating_sub(1)
        .saturating_mul(2);
      let maximum_current_predicates = ActorMaxPredicatesPerStep::get();
      let retry = ControlWeights::scheduler_inner_suspended_head_retry(
        maximum_tail_amount_source_entries,
        maximum_current_predicates,
      );
      let complete =
        ControlWeights::scheduler_inner_suspended_head_complete(maximum_current_predicates);
      let progress = ControlWeights::scheduler_inner_suspended_head_progress(
        maximum_tail_amount_source_entries,
        maximum_current_predicates,
      );
      return Some(Self::component_max(
        composed,
        Self::component_max(retry, Self::component_max(complete, progress)),
      ));
    }
    let atomic_complete = ControlWeights::scheduler_inner_running_complete(
      context.steps_in_fragment,
      context.predicate_evaluation_units,
    );
    let atomic = if context.steps_in_fragment >= 2 {
      Self::component_max(
        atomic_complete,
        ControlWeights::scheduler_inner_running_progress(
          context.steps_in_fragment,
          context.predicate_evaluation_units,
        ),
      )
    } else {
      atomic_complete
    };
    let atomic = Self::component_max(
      atomic,
      Self::suspended_tail_retry_control_weight(
        context.steps_in_fragment,
        context.predicate_evaluation_units,
      ),
    );
    let atomic = Self::component_max(
      atomic,
      ControlWeights::scheduler_inner_suspended_tail_complete(
        context.steps_in_fragment,
        context.predicate_evaluation_units,
      ),
    );
    let atomic = if context.steps_in_fragment >= 2 {
      Self::component_max(
        atomic,
        Self::suspended_tail_progress_control_weight(
          context.steps_in_fragment,
          context.predicate_evaluation_units,
        ),
      )
    } else {
      atomic
    };
    Some(Self::component_max(composed, atomic))
  }

  fn base_actual_control_weight(
    context: pallet_deos_actors::StepControlWeightContext,
    step: &pallet_deos_actors::StepOf<Runtime>,
    maximum: Weight,
    execution: StepControlExecution,
  ) -> Option<(Weight, InvocationReceiptCoverage)> {
    type ControlWeights = crate::weights::pallet_deos_actors::SubstrateWeight<Runtime>;
    Self::base_maximum_control_weight(context, step)?;
    let separate = |weight| Some((weight, InvocationReceiptCoverage::Separate));
    let included = |weight| Some((weight, InvocationReceiptCoverage::Included));
    if execution.phase == StepControlPhase::Opening
      && execution.outcome == StepControlOutcome::Failed
      && execution.placement == StepControlPlacement::None
      && context.cursor == 0
      && context.predicate_evaluation_units == 0
    {
      return separate(ControlWeights::scheduler_inner_opening_failed_min(
        context.opening_tail_chunks,
      ));
    }
    if execution.phase == StepControlPhase::Opening
      && execution.outcome == StepControlOutcome::Suspended
      && execution.placement == StepControlPlacement::Wakeup
      && context.cursor == 0
      && context.predicate_evaluation_units == 0
    {
      return separate(ControlWeights::scheduler_inner_opening_retry_min(
        context.opening_tail_chunks,
      ));
    }
    if execution.phase == StepControlPhase::Opening
      && execution.outcome == StepControlOutcome::Completed
      && execution.placement == StepControlPlacement::None
      && context.cursor == 0
      && context.predicate_evaluation_units == 0
    {
      return separate(Self::user_opening_control_weight(
        context.opening_tail_chunks,
      ));
    }
    if execution.phase == StepControlPhase::Opening
      && execution.outcome == StepControlOutcome::Continued
      && execution.placement == StepControlPlacement::Queue
      && context.cursor == 0
      && context.opening_tail_chunks > 0
      && context.predicate_evaluation_units == 0
    {
      return separate(Self::opening_progress_control_weight(
        context.opening_tail_chunks,
      ));
    }
    if execution.phase == StepControlPhase::Running && context.cursor > 0 {
      if execution.outcome == StepControlOutcome::Completed
        && execution.placement == StepControlPlacement::None
      {
        return separate(ControlWeights::scheduler_inner_running_complete(
          context.steps_in_fragment,
          context.predicate_evaluation_units,
        ));
      }
      if execution.outcome == StepControlOutcome::Continued
        && execution.placement == StepControlPlacement::Queue
        && context.steps_in_fragment >= 2
      {
        return separate(ControlWeights::scheduler_inner_running_progress(
          context.steps_in_fragment,
          context.predicate_evaluation_units,
        ));
      }
    }
    if execution.phase == StepControlPhase::Suspended && context.cursor == 0 {
      // The generated head profiles deliberately model coupled retained-source fixtures rather
      // than independent Opening/result/funding axes. Without Actor type and exact profile
      // identity in this context, refund only to the admitted complete envelope.
      return included(maximum);
    }
    if execution.phase == StepControlPhase::Suspended
      && execution.outcome == StepControlOutcome::Completed
      && execution.placement == StepControlPlacement::None
      && context.cursor > 0
    {
      return separate(ControlWeights::scheduler_inner_suspended_tail_complete(
        context.steps_in_fragment,
        context.predicate_evaluation_units,
      ));
    }
    if execution.phase == StepControlPhase::Suspended
      && execution.outcome == StepControlOutcome::Continued
      && execution.placement == StepControlPlacement::Queue
      && context.cursor > 0
      && context.steps_in_fragment >= 2
    {
      return separate(Self::suspended_tail_progress_control_weight(
        context.steps_in_fragment,
        context.predicate_evaluation_units,
      ));
    }
    if execution.phase == StepControlPhase::Suspended
      && execution.outcome == StepControlOutcome::Suspended
      && execution.placement == StepControlPlacement::Wakeup
      && context.cursor > 0
    {
      return separate(Self::suspended_tail_retry_control_weight(
        context.steps_in_fragment,
        context.predicate_evaluation_units,
      ));
    }
    let plan = match execution.phase {
      StepControlPhase::Opening if context.cursor == 0 => {
        ControlWeights::current_step_plan_opening_head()
      }
      StepControlPhase::Suspended if context.cursor == 0 => {
        ControlWeights::current_step_plan_suspended_head()
      }
      StepControlPhase::Running | StepControlPhase::Suspended if context.cursor > 0 => {
        ControlWeights::current_step_plan_running_tail(context.steps_in_fragment)
      }
      _ => return None,
    };
    let opening_tail =
      if execution.phase != StepControlPhase::Opening || context.opening_tail_chunks == 0 {
        Weight::zero()
      } else {
        ControlWeights::contract_geometry_reconstruct(context.opening_tail_chunks)
          .checked_sub(&ControlWeights::contract_geometry_reconstruct(0))?
      };
    let current_predicates = Self::current_predicate_weight(context.predicate_evaluation_units);
    let commit = match execution.outcome {
      StepControlOutcome::Continued => ControlWeights::run_progress(),
      StepControlOutcome::Suspended => ControlWeights::run_suspend(),
      StepControlOutcome::Completed | StepControlOutcome::Failed => ControlWeights::run_complete(),
    };
    let placement = match execution.placement {
      StepControlPlacement::None => Weight::zero(),
      StepControlPlacement::Queue => ControlWeights::service_round_admit_eligible(),
      StepControlPlacement::Wakeup => ControlWeights::service_member_to_deadline_new_key(),
    };
    separate(
      plan
        .saturating_add(opening_tail)
        .saturating_add(current_predicates)
        .saturating_add(commit)
        .saturating_add(placement),
    )
  }
}

pub struct TmctolTaskEffectWeight;

impl TmctolTaskEffectWeight {
  // The Task owner covers Router execution; only the terminal hooks are additional.
  pub(crate) fn swap_in() -> Weight {
    type W = crate::weights::pallet_deos_actors::SubstrateWeight<Runtime>;
    W::task_dex_exact_in()
      .saturating_add(super::deos_router_config::RouterWeights::mint_and_fee_cleanup())
  }

  pub(crate) fn swap_out() -> Weight {
    type W = crate::weights::pallet_deos_actors::SubstrateWeight<Runtime>;
    W::task_dex_exact_out().saturating_add(super::deos_router_config::RouterWeights::fee_cleanup())
  }

  /// One destination can expire inside the adapter, even before a later publication fails.
  /// The sender's lifecycle reservation cannot cover this independent destruction.
  pub(crate) fn transfer() -> Weight {
    type W = crate::weights::pallet_deos_actors::SubstrateWeight<Runtime>;
    W::task_transfer().saturating_add(crate::Actors::close_dispatch_weight_upper())
  }
}

impl<AssetId, Balance, AccountId> TaskEffectWeightProvider<Task<AssetId, Balance, AccountId>>
  for TmctolTaskEffectWeight
{
  fn production_weight_identity() -> Option<[u8; 32]> {
    type EffectWeights = crate::weights::pallet_deos_actors::SubstrateWeight<Runtime>;
    Some(
      (
        *b"DEOS_ACTOR_TASK_EFFECT_WEIGHT",
        *b"DEOS_ACTOR_EFFECT_ACTUAL_V1",
        Self::transfer(),
        Self::swap_in(),
        Self::swap_out(),
        EffectWeights::task_add_liquidity(),
        EffectWeights::task_remove_liquidity(),
        EffectWeights::task_donate_liquidity(),
        EffectWeights::task_burn(),
        EffectWeights::task_mint(),
        EffectWeights::task_stake(),
        EffectWeights::task_unstake(),
        Weight::zero(),
      )
        .using_encoded(polkadot_sdk::sp_io::hashing::blake2_256),
    )
  }

  fn maximum_effect_weight(task: &Task<AssetId, Balance, AccountId>) -> Option<Weight> {
    type EffectWeights = crate::weights::pallet_deos_actors::SubstrateWeight<Runtime>;
    match task {
      Task::Transfer { .. } => Some(Self::transfer()),
      Task::SwapIn { .. } => Some(Self::swap_in()),
      Task::SwapOut { .. } => Some(Self::swap_out()),
      Task::AddLiquidity { .. } => Some(EffectWeights::task_add_liquidity()),
      Task::RemoveLiquidity { .. } => Some(EffectWeights::task_remove_liquidity()),
      Task::Burn { .. } => Some(EffectWeights::task_burn()),
      Task::Mint { .. } => Some(EffectWeights::task_mint()),
      Task::Stake { .. } => Some(EffectWeights::task_stake()),
      Task::DonateLiquidity { .. } => Some(EffectWeights::task_donate_liquidity()),
      Task::Unstake { .. } => Some(EffectWeights::task_unstake()),
      Task::StopCycle => Some(Weight::zero()),
    }
  }

  fn actual_effect_weight(
    task: &Task<AssetId, Balance, AccountId>,
    execution: pallet_deos_actors::TaskEffectExecution,
  ) -> Option<Weight> {
    match execution {
      pallet_deos_actors::TaskEffectExecution::NotInvoked => Some(Weight::zero()),
      pallet_deos_actors::TaskEffectExecution::Invoked => Self::maximum_effect_weight(task),
    }
  }
}

pub struct RuntimeAdmissionCertificateAuthority;

impl RuntimeAdmissionCertificateAuthority {
  pub(crate) fn configured_bounds_with_behavior_limits(
    maximum_clauses: u32,
    maximum_atoms_per_clause: u32,
  ) -> [u8; 32] {
    (
      *b"DEOS_ACTOR_CONFIGURED_BOUNDS",
      (
        ActorMaxContractSteps::get(),
        ActorMaxFundingTrackedAssets::get(),
        ActorMaxPreconditionClauses::get(),
        ActorMaxPredicatesPerClause::get(),
        ActorMaxPredicatesPerStep::get(),
        ActorMaxWhitelistSize::get(),
        ActorMaxParkedBalanceWatches::get(),
      ),
      (
        ActorMaxConsecutiveFailures::get(),
        ActorMaxRetryAttempts::get(),
        ActorMaxAutoCloseNonceHorizon::get(),
        ActorMaxExecutionDelayBlocks::get(),
        ActorMaxTemporalDelayTicks::get(),
        ActorMinWindowLength::get(),
        ActorTargetBlockTime::get(),
      ),
      (
        ActorMaxExecutionsPerBlock::get(),
        ActorMaxQueueLength::get(),
        ActorMaxQueueEntriesScannedPerBlock::get(),
        ActorQueuePageSize::get(),
        ActorWakeupPageSize::get(),
        ActorOnIdleReserve::get(),
      ),
      <Runtime as pallet_deos_actors::Config>::BlockResourceBudget::get(),
      (maximum_clauses, maximum_atoms_per_clause),
    )
      .using_encoded(polkadot_sdk::sp_io::hashing::blake2_256)
  }
}

// The default user_identity_capacity port remains unavailable: no positive full-domain
// sustainable-service ceiling or complete new creation owner is qualified for production.
impl AdmissionCertificateAuthorityProvider for RuntimeAdmissionCertificateAuthority {
  fn current() -> Option<AdmissionCertificateAuthority> {
    type ControlWeights = <Runtime as pallet_deos_actors::Config>::StepControlWeight;
    type EffectWeights = <Runtime as pallet_deos_actors::Config>::TaskEffectWeight;
    let control_identity = <ControlWeights as StepControlWeightProvider<
      pallet_deos_actors::StepOf<Runtime>,
    >>::production_weight_identity()?;
    let effect_identity = <EffectWeights as TaskEffectWeightProvider<
      pallet_deos_actors::TaskOf<Runtime>,
    >>::production_weight_identity()?;
    let configured_bounds_commitment = Self::configured_bounds_with_behavior_limits(
      <Runtime as pallet_deos_actors::Config>::MaxBehaviorClauses::get(),
      <Runtime as pallet_deos_actors::Config>::MaxBehaviorAtomsPerClause::get(),
    );
    type LifecycleWeights = crate::weights::pallet_deos_actors::SubstrateWeight<Runtime>;
    let maximum_lifecycle_weight = [
      LifecycleWeights::create_user_actor(),
      LifecycleWeights::create_user_actor_at_slot(),
      LifecycleWeights::create_system_actor(),
      LifecycleWeights::create_system_actor_at_sovereign_id(),
      LifecycleWeights::create_dormant_system_actor(),
      LifecycleWeights::activate_actor(),
      LifecycleWeights::deactivate_actor(),
      LifecycleWeights::pause_actor(),
      LifecycleWeights::resume_actor(),
      LifecycleWeights::update_contract(),
      LifecycleWeights::close_actor(),
      // The policy-bearing Close owner must participate, otherwise the certificate's lifecycle
      // maximum cannot bound a Contract that authors close_when and admission refuses.
      LifecycleWeights::close_actor_policy_bearing(),
      LifecycleWeights::run_cancel(),
    ]
    .into_iter()
    .fold(Weight::zero(), |maximum, weight| {
      Weight::from_parts(
        maximum.ref_time().max(weight.ref_time()),
        maximum.proof_size().max(weight.proof_size()),
      )
    });
    Some(AdmissionCertificateAuthority {
      runtime_actor_semantics_version: 2,
      production_weight_identity: AdmissionCertificateAuthority::compose_production_weight_identity(
        control_identity,
        effect_identity,
      ),
      body_geometry_version: 1,
      configured_bounds_commitment,
      maximum_lifecycle_weight,
    })
  }
}

/// Explicit model capacity; optional authority supplements additionally require benchmarks.
/// Ordinary policy-bearing Close
/// selects the compiled plain/policy Close owners, not `behavior_close_additional_weight`.
/// Financial waiting still requires independently qualified supplements; these fixture allowances
/// are not production coefficients. Only the explicit scaffolding feature selects this provider;
/// ordinary builds, including plain runtime-benchmarks, retain the ordinary authority.
#[cfg(feature = "benchmark-authority-scaffolding")]
pub struct BenchmarkAdmissionCertificateAuthority;

#[cfg(feature = "benchmark-authority-scaffolding")]
impl AdmissionCertificateAuthorityProvider for BenchmarkAdmissionCertificateAuthority {
  fn user_identity_capacity(authority: AdmissionCertificateAuthority) -> Option<u32> {
    // Explicit fixture capacity only, never a production capacity certificate.
    (Self::current() == Some(authority))
      .then_some(<<Runtime as pallet_deos_actors::Config>::MaxActorIdentities as polkadot_sdk::frame_support::traits::Get<u32>>::get())
  }

  fn current() -> Option<AdmissionCertificateAuthority> {
    RuntimeAdmissionCertificateAuthority::current()
  }

  #[cfg(feature = "runtime-benchmarks")]
  fn behavior_close_additional_weight(
    behavior: pallet_deos_actors::BehaviorControlWeightContext,
  ) -> Option<Weight> {
    Some(Weight::from_parts(
      u64::from(behavior.atoms)
        .saturating_add(u64::from(behavior.metrics))
        .saturating_add(1),
      u64::from(behavior.policy_bytes).saturating_add(u64::from(behavior.monitor_bytes)),
    ))
  }

  #[cfg(feature = "runtime-benchmarks")]
  fn financial_wait_entry_weight(maximum_episode_bytes: u32) -> Option<Weight> {
    Some(Weight::from_parts(100, u64::from(maximum_episode_bytes)))
  }

  #[cfg(feature = "runtime-benchmarks")]
  fn financial_wait_close_additional_weight(maximum_episode_bytes: u32) -> Option<Weight> {
    Some(Weight::from_parts(10, u64::from(maximum_episode_bytes)))
  }

  #[cfg(feature = "runtime-benchmarks")]
  fn financial_wait_due_weight(maximum_episode_bytes: u32) -> Option<Weight> {
    Some(Weight::from_parts(200, u64::from(maximum_episode_bytes)))
  }

  #[cfg(feature = "runtime-benchmarks")]
  fn financial_wait_service_weight(maximum_episode_bytes: u32) -> Option<Weight> {
    Some(Weight::from_parts(300, u64::from(maximum_episode_bytes)))
  }

  #[cfg(feature = "runtime-benchmarks")]
  fn financial_wait_ingress_weight(maximum_episode_bytes: u32) -> Option<Weight> {
    Some(Weight::from_parts(400, u64::from(maximum_episode_bytes)))
  }
}

pub struct TmctolAssetOps;

impl TmctolAssetOps {
  fn bridge_native_staking_ingress(to: &AccountId, amount: Balance) -> Result<(), DispatchError> {
    if amount == 0 {
      return Ok(());
    }
    let native_asset_id = <Runtime as pallet_staking::Config>::NativeStakingAssetId::get();
    if !<pallet_assets::Pallet<Runtime> as FungiblesInspect<AccountId>>::asset_exists(
      native_asset_id,
    ) {
      return Ok(());
    }
    let staking_liquidity_actor = crate::Actors::sovereign_account_id_system(
      primitives::ecosystem::actor_ids::NATIVE_STAKING_LIQUIDITY_ACTOR_ID,
    );
    if to != &staking_liquidity_actor {
      return Ok(());
    }
    let (_, remainder) = <Balances as Currency<AccountId>>::slash(to, amount);
    if remainder > 0 {
      return Err(DispatchError::Token(TokenError::FundsUnavailable));
    }
    <pallet_assets::Pallet<Runtime> as FungiblesMutate<AccountId>>::mint_into(
      native_asset_id,
      to,
      amount,
    )?;
    Ok(())
  }

  pub fn bridge_native_staking_pool_yield() -> Result<(), DispatchError> {
    let native_asset_id = <Runtime as pallet_staking::Config>::NativeStakingAssetId::get();
    if !<pallet_assets::Pallet<Runtime> as FungiblesInspect<AccountId>>::asset_exists(
      native_asset_id,
    ) {
      return Ok(());
    }
    let staking_pool = crate::Staking::pool_account_for(native_asset_id);
    let amount = <Balances as Currency<AccountId>>::free_balance(&staking_pool)
      .saturating_sub(ExistentialDeposit::get());
    if amount == 0 {
      return Ok(());
    }
    polkadot_sdk::frame_support::storage::with_transaction(|| {
      let (_, remainder) = <Balances as Currency<AccountId>>::slash(&staking_pool, amount);
      if remainder > 0 {
        return polkadot_sdk::frame_support::storage::TransactionOutcome::Rollback(Err(
          DispatchError::Token(TokenError::FundsUnavailable),
        ));
      }
      if let Err(error) = <pallet_assets::Pallet<Runtime> as FungiblesMutate<AccountId>>::mint_into(
        native_asset_id,
        &staking_pool,
        amount,
      ) {
        return polkadot_sdk::frame_support::storage::TransactionOutcome::Rollback(Err(error));
      }
      polkadot_sdk::frame_support::storage::TransactionOutcome::Commit(Ok(()))
    })
  }

  /// Private ledger-only native transfer used by `FeeCollector`. It performs one fee-native
  /// ledger movement with no Actors ingress preflight, notification, funding accumulation,
  /// transaction-extension ingress, trigger consequence, or native-staking bridge side effect.
  pub(crate) fn transfer_native_ledger_only(
    from: &AccountId,
    to: &AccountId,
    amount: Balance,
  ) -> Result<(), TaskFailure> {
    polkadot_sdk::frame_support::storage::with_transaction(|| {
      let result = (|| -> Result<(), DispatchError> {
        <Balances as Currency<AccountId>>::transfer(
          from,
          to,
          amount,
          polkadot_sdk::frame_support::traits::ExistenceRequirement::AllowDeath,
        )?;
        Ok(())
      })();
      match result {
        Ok(()) => polkadot_sdk::frame_support::storage::TransactionOutcome::Commit(Ok(())),
        Err(error) => polkadot_sdk::frame_support::storage::TransactionOutcome::Rollback(Err(
          TaskFailure::permanent(error),
        )),
      }
    })
  }
}

impl AssetOps<AccountId, AssetKind, Balance> for TmctolAssetOps {
  fn transfer(
    from: &AccountId,
    to: &AccountId,
    asset: AssetKind,
    amount: Balance,
  ) -> Result<(), TaskFailure> {
    polkadot_sdk::frame_support::storage::with_transaction(|| {
      if let Err(failure) =
        RuntimeAddressEventIngress::preflight_internal_inbound(to, asset, amount, from)
      {
        return polkadot_sdk::frame_support::storage::TransactionOutcome::Rollback(Err(
          failure.into(),
        ));
      }
      let result = (|| -> Result<(), TaskFailure> {
        match asset {
          AssetKind::Native => {
            <Balances as Currency<AccountId>>::transfer(
              from,
              to,
              amount,
              polkadot_sdk::frame_support::traits::ExistenceRequirement::AllowDeath,
            )
            .map_err(TaskFailure::permanent)?;
            if from
              == &crate::Actors::sovereign_account_id_system(
                ecosystem::actor_ids::FEE_SINK_ACTORS_ID,
              )
              && to == &crate::Staking::native_security_reward_account()
            {
              crate::Staking::certify_native_security_reward_funding(
                from,
                crate::Staking::current_security_epoch(),
                amount,
              )
              .map_err(TaskFailure::permanent)?;
            } else {
              Self::bridge_native_staking_ingress(to, amount).map_err(TaskFailure::permanent)?;
            }
          }
          AssetKind::Local(id) | AssetKind::Foreign(id) => {
            <pallet_assets::Pallet<Runtime> as FungiblesMutate<AccountId>>::transfer(
              id,
              from,
              to,
              amount,
              Preservation::Expendable,
            )
            .map_err(TaskFailure::permanent)?;
          }
        }
        // A certified destination ingress consequence keeps its closed retry
        // classification through TaskFailure: recoverable queue/wakeup
        // capacity is Temporary, exhaustion/corruption/invariant failure is
        // Permanent, so the owning task retries rather than aborting.
        RuntimeAddressEventIngress::on_internal_inbound(to, asset, amount, from)
          .map_err(TaskFailure::from)?;
        <crate::Actors as BalanceTransitionIngress<AssetKind>>::note_balance_transition(asset)
          .map_err(TaskFailure::permanent)?;
        Ok(())
      })();
      match result {
        Ok(()) => polkadot_sdk::frame_support::storage::TransactionOutcome::Commit(Ok(())),
        Err(failure) => {
          polkadot_sdk::frame_support::storage::TransactionOutcome::Rollback(Err(failure))
        }
      }
    })
  }

  fn burn(who: &AccountId, asset: AssetKind, amount: Balance) -> Result<(), TaskFailure> {
    polkadot_sdk::frame_support::storage::with_transaction(|| {
      let result = (|| -> Result<(), TaskFailure> {
        match asset {
          AssetKind::Native => {
            let (_, remainder) = <Balances as Currency<AccountId>>::slash(who, amount);
            if remainder > 0 {
              return Err(TaskFailure::permanent(DispatchError::Token(
                TokenError::FundsUnavailable,
              )));
            }
          }
          AssetKind::Local(id) | AssetKind::Foreign(id) => {
            <pallet_assets::Pallet<Runtime> as FungiblesMutate<AccountId>>::burn_from(
              id,
              who,
              amount,
              Preservation::Expendable,
              Precision::Exact,
              Fortitude::Polite,
            )
            .map_err(TaskFailure::permanent)?;
          }
        }
        <crate::Actors as BalanceTransitionIngress<AssetKind>>::note_balance_transition(asset)
          .map_err(TaskFailure::permanent)
      })();
      match result {
        Ok(()) => polkadot_sdk::frame_support::storage::TransactionOutcome::Commit(Ok(())),
        Err(failure) => {
          polkadot_sdk::frame_support::storage::TransactionOutcome::Rollback(Err(failure))
        }
      }
    })
  }

  fn mint(to: &AccountId, asset: AssetKind, amount: Balance) -> Result<(), TaskFailure> {
    polkadot_sdk::frame_support::storage::with_transaction(|| {
      if let Err(failure) =
        RuntimeAddressEventIngress::preflight_inbound_without_source(to, asset, amount)
      {
        return polkadot_sdk::frame_support::storage::TransactionOutcome::Rollback(Err(
          failure.into(),
        ));
      }
      let result = (|| -> Result<(), TaskFailure> {
        match asset {
          AssetKind::Native => {
            <Balances as NativeMutate<AccountId>>::mint_into(to, amount)
              .map_err(TaskFailure::permanent)?;
          }
          AssetKind::Local(id) | AssetKind::Foreign(id) => {
            #[cfg(all(test, not(feature = "runtime-benchmarks")))]
            if super::close_binding::parent_batch::ProtectActorSplit::get() {
              super::xcm_config::admit_independent_mint(asset, || Ok(amount))
                .map_err(TaskFailure::permanent)?;
            }
            <pallet_assets::Pallet<Runtime> as FungiblesMutate<AccountId>>::mint_into(
              id, to, amount,
            )
            .map_err(TaskFailure::permanent)?;
          }
        }
        // Source-less certified Mint keeps the placement classification through
        // TaskFailure so the owning task retries on recoverable capacity.
        RuntimeAddressEventIngress::on_inbound_without_source(to, asset, amount)
          .map_err(TaskFailure::from)?;
        <crate::Actors as BalanceTransitionIngress<AssetKind>>::note_balance_transition(asset)
          .map_err(TaskFailure::permanent)?;
        Ok(())
      })();
      match result {
        Ok(()) => polkadot_sdk::frame_support::storage::TransactionOutcome::Commit(Ok(())),
        Err(failure) => {
          polkadot_sdk::frame_support::storage::TransactionOutcome::Rollback(Err(failure))
        }
      }
    })
  }

  fn balance(who: &AccountId, asset: AssetKind) -> Balance {
    match asset {
      AssetKind::Native => <Balances as NativeInspect<AccountId>>::reducible_balance(
        who,
        Preservation::Expendable,
        Fortitude::Polite,
      ),
      AssetKind::Local(id) | AssetKind::Foreign(id) => {
        <pallet_assets::Pallet<Runtime> as FungiblesInspect<AccountId>>::reducible_balance(
          id,
          who,
          Preservation::Expendable,
          Fortitude::Polite,
        )
      }
    }
  }

  fn total_balance(who: &AccountId, asset: AssetKind) -> Balance {
    match asset {
      AssetKind::Native => <Balances as NativeInspect<AccountId>>::total_balance(who),
      AssetKind::Local(id) | AssetKind::Foreign(id) => {
        <pallet_assets::Pallet<Runtime> as FungiblesInspect<AccountId>>::total_balance(id, who)
      }
    }
  }

  fn minimum_balance(asset: AssetKind) -> Balance {
    match asset {
      AssetKind::Native => <Balances as NativeInspect<AccountId>>::minimum_balance(),
      AssetKind::Local(id) | AssetKind::Foreign(id) => {
        <pallet_assets::Pallet<Runtime> as FungiblesInspect<AccountId>>::minimum_balance(id)
      }
    }
  }

  fn preflight_transfer(
    from: &AccountId,
    to: &AccountId,
    asset: AssetKind,
    amount: Balance,
  ) -> Result<(), TaskFailure> {
    if amount == 0 {
      return Ok(());
    }
    if asset == AssetKind::Native
      && from
        == &crate::Actors::sovereign_account_id_system(ecosystem::actor_ids::FEE_SINK_ACTORS_ID)
      && to == &crate::Staking::native_security_reward_account()
    {
      crate::Staking::preflight_native_security_reward_funding(
        from,
        crate::Staking::current_security_epoch(),
        amount,
      )
      .map_err(TaskFailure::permanent)?;
    }
    let deposit = match asset {
      AssetKind::Native => {
        <Balances as NativeInspect<AccountId>>::can_withdraw(from, amount)
          .into_result(false)
          .map_err(TaskFailure::permanent)?;
        <Balances as NativeInspect<AccountId>>::can_deposit(to, amount, Provenance::Extant)
      }
      AssetKind::Local(id) | AssetKind::Foreign(id) => {
        <pallet_assets::Pallet<Runtime> as FungiblesInspect<AccountId>>::can_withdraw(
          id, from, amount,
        )
        .into_result(false)
        .map_err(TaskFailure::permanent)?;
        <pallet_assets::Pallet<Runtime> as FungiblesInspect<AccountId>>::can_deposit(
          id,
          to,
          amount,
          Provenance::Extant,
        )
      }
    };
    match deposit {
      DepositConsequence::Success => Ok(()),
      DepositConsequence::BelowMinimum
      | DepositConsequence::CannotCreate
      | DepositConsequence::Blocked => Err(TaskFailure::temporary(
        pallet_deos_actors::Error::<Runtime>::RecipientDepositUnavailable,
      )),
      permanent => Err(TaskFailure::permanent(
        permanent
          .into_result()
          .expect_err("non-success deposit consequence has an error"),
      )),
    }
  }
}

pub struct TmctolDexOps;

pub(crate) fn validate_remove_liquidity_output(
  amount_a: Balance,
  amount_b: Balance,
  min_amount_a: Balance,
  min_amount_b: Balance,
) -> Result<(), TaskFailure> {
  if amount_a < min_amount_a || amount_b < min_amount_b {
    return Err(TaskFailure::temporary(DispatchError::Other(
      "MinimumLiquidityOutputNotMet",
    )));
  }
  Ok(())
}

pub(crate) fn classify_remove_liquidity_failure(error: DispatchError) -> TaskFailure {
  let first_minimum: DispatchError =
    pallet_asset_conversion::Error::<Runtime>::AssetOneWithdrawalDidNotMeetMinimum.into();
  let second_minimum: DispatchError =
    pallet_asset_conversion::Error::<Runtime>::AssetTwoWithdrawalDidNotMeetMinimum.into();
  if error == first_minimum || error == second_minimum {
    TaskFailure::temporary(error)
  } else {
    TaskFailure::permanent(error)
  }
}

pub(crate) fn classify_router_failure(error: pallet_deos_router::Error<Runtime>) -> TaskFailure {
  let retry = error.retry_disposition();
  classify_router_retry(retry, error.into())
}

pub(crate) fn classify_router_execution_failure(
  error: pallet_deos_router::ExecutionError<Runtime>,
) -> TaskFailure {
  let retry = error.retry_disposition();
  classify_router_retry(retry, error.into_dispatch_error())
}

fn classify_router_retry(
  retry: pallet_deos_router::RetryDisposition,
  error: DispatchError,
) -> TaskFailure {
  match retry {
    pallet_deos_router::RetryDisposition::Permanent => TaskFailure::permanent(error),
    pallet_deos_router::RetryDisposition::RetryLater => TaskFailure::temporary(error),
  }
}

pub struct TmctolLiquidityOps;

impl DexOps<AccountId, AssetKind, Balance> for TmctolDexOps {
  fn swap_exact_in(
    context: ExecutionContext<'_, AccountId>,
    asset_in: AssetKind,
    asset_out: AssetKind,
    amount_in: Balance,
    slippage_tolerance: polkadot_sdk::sp_runtime::Perbill,
  ) -> Result<DexSwapOutcome<Balance>, TaskFailure> {
    let who = context.actor;
    let quote = pallet_deos_router::Pallet::<Runtime>::quote_exact_input(
      who.clone(),
      asset_in,
      asset_out,
      amount_in,
    )
    .map_err(classify_router_failure)?;
    let min_out =
      (polkadot_sdk::sp_runtime::Perbill::one() - slippage_tolerance).mul_floor(quote.amount_out);
    Self::ensure_system_reference_price(
      &context,
      asset_in,
      asset_out,
      quote.amount_after_fee,
      quote.amount_out,
    )?;
    with_user_action_fee_capacity(&context, TmctolTaskEffectWeight::swap_in(), || {
      pallet_deos_router::Pallet::<Runtime>::execute_swap_for(
        who, asset_in, asset_out, amount_in, min_out, who,
      )
      .map(|outcome| DexSwapOutcome {
        total_amount_in: outcome.total_amount_in,
        recipient_amount_out: outcome.recipient_amount_out,
      })
      .map_err(classify_router_execution_failure)
    })
  }

  fn swap_exact_out(
    context: ExecutionContext<'_, AccountId>,
    asset_in: AssetKind,
    asset_out: AssetKind,
    amount_out: Balance,
    max_amount_in: Balance,
    slippage_tolerance: polkadot_sdk::sp_runtime::Perbill,
  ) -> Result<DexSwapOutcome<Balance>, TaskFailure> {
    let who = context.actor;
    let quote = pallet_deos_router::Pallet::<Runtime>::quote_exact_out(
      who.clone(),
      asset_in,
      asset_out,
      amount_out,
    )
    .map_err(classify_router_failure)?;
    // Tolerance-bound cap with checked widened ceiling arithmetic: no saturation or
    // silent clamp. The ceiling is quote.amount_in + ceil(slippage * quote.amount_in),
    // computed in U256 and narrowed to the balance width; overflow fails closed.
    let quoted_max_in = U256::from(quote.amount_in)
      .checked_add(
        U256::from(quote.amount_in)
          .checked_mul(U256::from(slippage_tolerance.deconstruct()))
          .and_then(|value| value.checked_add(U256::from(1_000_000_000u64 - 1)))
          .map(|value| value / U256::from(1_000_000_000u64))
          .ok_or_else(|| TaskFailure::permanent(DispatchError::Other("ExactOutCapOverflow")))?,
      )
      .ok_or_else(|| TaskFailure::permanent(DispatchError::Other("ExactOutCapOverflow")))?;
    let quoted_max_in: Balance = quoted_max_in
      .try_into()
      .map_err(|_| TaskFailure::permanent(DispatchError::Other("ExactOutCapOverflow")))?;
    // The tolerance-bound cap, not merely the larger preservable balance, bounds the
    // Router exact-output execution boundary.
    let execution_cap = quoted_max_in.min(max_amount_in);
    if quoted_max_in > max_amount_in {
      return Err(TaskFailure::temporary(DispatchError::Other(
        "ExactOutInputCapacityExceeded",
      )));
    }
    Self::ensure_system_reference_price(
      &context,
      asset_in,
      asset_out,
      quote.amount_after_fee,
      quote.amount_out,
    )?;
    with_user_action_fee_capacity(&context, TmctolTaskEffectWeight::swap_out(), || {
      pallet_deos_router::Pallet::<Runtime>::execute_exact_out_for(
        who,
        asset_in,
        asset_out,
        amount_out,
        execution_cap,
        who,
      )
      .map(|outcome| DexSwapOutcome {
        total_amount_in: outcome.total_amount_in,
        recipient_amount_out: outcome.recipient_amount_out,
      })
      .map_err(classify_router_execution_failure)
    })
  }
}

impl LiquidityOps<AccountId, AssetKind, Balance> for TmctolLiquidityOps {
  fn lp_assets(lp_asset: AssetKind) -> Option<(AssetKind, AssetKind)> {
    let AssetKind::Local(lp_id) = lp_asset else {
      return None;
    };
    crate::DeosRouter::lp_pair_by_token_id(lp_id)
  }

  fn add_liquidity(
    who: &AccountId,
    asset_a: AssetKind,
    asset_b: AssetKind,
    amount_a: Balance,
    amount_b: Balance,
    min_lp_out: Balance,
  ) -> Result<(Balance, Balance, Balance), TaskFailure> {
    polkadot_sdk::frame_support::storage::with_transaction(|| {
      use alloc::boxed::Box;
      let result = (|| -> Result<(Balance, Balance, Balance), TaskFailure> {
        let actor_type = active_actor_type(who);
        let preserve_native_anchor = actor_type == Some(ActorType::System)
          && Balances::free_balance(who) >= ExistentialDeposit::get();
        if AssetConversion::get_reserves(asset_a, asset_b).is_err() {
          crate::DeosRouter::create_pool(RuntimeOrigin::signed(who.clone()), asset_a, asset_b)
            .map_err(TaskFailure::permanent)?;
        }
        let lp_before = liquidity_lp_balance(who, asset_a, asset_b);
        let a_before = TmctolAssetOps::balance(who, asset_a);
        let b_before = TmctolAssetOps::balance(who, asset_b);
        AssetConversion::add_liquidity(
          RuntimeOrigin::signed(who.clone()),
          Box::new(asset_a),
          Box::new(asset_b),
          amount_a,
          amount_b,
          0,
          0,
          who.clone(),
        )
        .map_err(TaskFailure::permanent)?;
        let lp_after = liquidity_lp_balance(who, asset_a, asset_b);
        let lp_minted = lp_after.saturating_sub(lp_before);
        // Factual outcomes: measure the actual asset debits and LP output rather than
        // returning the authored caps as if fully consumed.
        let used_a = a_before.saturating_sub(TmctolAssetOps::balance(who, asset_a));
        let used_b = b_before.saturating_sub(TmctolAssetOps::balance(who, asset_b));
        if lp_minted < min_lp_out {
          return Err(TaskFailure::temporary(DispatchError::Other(
            "MinimumLpOutputNotMet",
          )));
        }
        if actor_type == Some(ActorType::User) {
          ensure_user_action_fee_capacity(
            who,
            <crate::weights::pallet_deos_actors::SubstrateWeight<Runtime> as ActorsWeightInfo>::task_add_liquidity(),
          )?;
        }
        // Auxiliary pool deposits must not consume a System Actor's existing free ED.
        if preserve_native_anchor && Balances::free_balance(who) < ExistentialDeposit::get() {
          return Err(TaskFailure::permanent(DispatchError::Token(
            TokenError::FundsUnavailable,
          )));
        }
        Ok((used_a, used_b, lp_minted))
      })();
      match result {
        Ok(value) => polkadot_sdk::frame_support::storage::TransactionOutcome::Commit(Ok(value)),
        Err(error) => {
          polkadot_sdk::frame_support::storage::TransactionOutcome::Rollback(Err(error))
        }
      }
    })
  }

  fn remove_liquidity(
    who: &AccountId,
    lp_asset: AssetKind,
    asset_a: AssetKind,
    asset_b: AssetKind,
    lp_amount: Balance,
    min_amount_a: Balance,
    min_amount_b: Balance,
  ) -> Result<(Balance, Balance), TaskFailure> {
    polkadot_sdk::frame_support::storage::with_transaction(|| {
      use alloc::boxed::Box;
      let result = (|| -> Result<(Balance, Balance), TaskFailure> {
        let lp_id = match lp_asset {
          AssetKind::Local(id) => id,
          _ => {
            return Err(TaskFailure::permanent(DispatchError::Other(
              "LP asset must be Local",
            )));
          }
        };
        let (registry_a, registry_b) =
          crate::DeosRouter::lp_pair_by_token_id(lp_id).ok_or_else(|| {
            TaskFailure::permanent(DispatchError::Other("Pool not found for LP token"))
          })?;
        // The expected ordered pair must match the stable registry binding; an
        // admitted LP token is never silently reinterpreted.
        if (registry_a, registry_b) != (asset_a, asset_b) {
          return Err(TaskFailure::permanent(DispatchError::Other(
            "LiquidityPairBindingMismatch",
          )));
        }
        let before_a = TmctolAssetOps::balance(who, asset_a);
        let before_b = TmctolAssetOps::balance(who, asset_b);
        AssetConversion::remove_liquidity(
          RuntimeOrigin::signed(who.clone()),
          Box::new(asset_a),
          Box::new(asset_b),
          lp_amount,
          min_amount_a,
          min_amount_b,
          who.clone(),
        )
        .map_err(classify_remove_liquidity_failure)?;
        let after_a = TmctolAssetOps::balance(who, asset_a);
        let after_b = TmctolAssetOps::balance(who, asset_b);
        let amount_a = after_a.saturating_sub(before_a);
        let amount_b = after_b.saturating_sub(before_b);
        validate_remove_liquidity_output(amount_a, amount_b, min_amount_a, min_amount_b)?;
        if is_active_user_actor(who) {
          ensure_user_action_fee_capacity(
            who,
            <crate::weights::pallet_deos_actors::SubstrateWeight<Runtime> as ActorsWeightInfo>::task_remove_liquidity(),
          )?;
        }
        Ok((amount_a, amount_b))
      })();
      match result {
        Ok(value) => polkadot_sdk::frame_support::storage::TransactionOutcome::Commit(Ok(value)),
        Err(error) => {
          polkadot_sdk::frame_support::storage::TransactionOutcome::Rollback(Err(error))
        }
      }
    })
  }

  fn donate_liquidity(
    who: &AccountId,
    asset_a: AssetKind,
    asset_b: AssetKind,
    max_amount_a: Balance,
    max_amount_b: Balance,
    max_ratio_error: Perbill,
  ) -> Result<(Balance, Balance), TaskFailure> {
    let native_asset_id = <Runtime as pallet_staking::Config>::NativeStakingAssetId::get();
    let staked_asset_id = crate::Staking::staked_asset_id(native_asset_id)
      .ok_or_else(|| TaskFailure::permanent(DispatchError::Other("StakedAssetUnavailable")))?;
    if asset_a == AssetKind::Local(native_asset_id) && asset_b == AssetKind::Local(staked_asset_id)
    {
      if max_amount_a.is_zero() {
        return Err(TaskFailure::permanent(DispatchError::Other(
          "DonationAmountTooSmall",
        )));
      }
      let effect = || {
        let donation =
          crate::configs::AssetConversionAdapter::donate_native_staking_liquidity_from_ntve(
            who,
            max_amount_a,
            max_amount_b,
            max_ratio_error,
          )?;
        TmctolAssetOps::bridge_native_staking_pool_yield().map_err(TaskFailure::permanent)?;
        Ok(donation)
      };
      return if is_active_user_actor(who) {
        with_user_action_fee_capacity(
          &ExecutionContext::new(who, ActorType::User),
          <crate::weights::pallet_deos_actors::SubstrateWeight<Runtime> as ActorsWeightInfo>::task_donate_liquidity(),
          effect,
        )
      } else {
        effect()
      };
    }
    Err(TaskFailure::permanent(DispatchError::Other(
      "LiquidityDonationUnsupported",
    )))
  }
}

impl TmctolDexOps {
  pub(crate) fn ensure_system_reference_price(
    context: &ExecutionContext<'_, AccountId>,
    asset_in: AssetKind,
    asset_out: AssetKind,
    amount_in: Balance,
    amount_out: Balance,
  ) -> Result<(), TaskFailure> {
    if context.actor_type != ActorType::System {
      return Ok(());
    }
    if amount_in == 0 || amount_out == 0 {
      return Err(TaskFailure::permanent(DispatchError::Other(
        "InvalidSystemMarketQuote",
      )));
    }
    let feed = crate::configs::oracle_config::deos_router_pool_feed(asset_in, asset_out);
    let ema_reference =
      crate::Oracle::observation_state(feed, ActorMaxSystemReferenceAgeBlocks::get())
        .ok()
        .and_then(|state| match state {
          pallet_oracle::ObservationState::Fresh(observation) if observation.value > 0 => {
            Some(observation.value)
          }
          _ => None,
        });
    let reference = ema_reference
      .or_else(|| {
        AssetConversion::get_reserves(asset_in, asset_out)
          .ok()
          .and_then(|(reserve_in, reserve_out)| {
            primitives::checked_scaled_ratio(reserve_out, reserve_in, ecosystem::params::PRECISION)
          })
          .filter(|price| *price > 0)
      })
      .ok_or_else(|| {
        TaskFailure::temporary(DispatchError::Other("SystemReferencePriceUnavailable"))
      })?;
    // Checked cross-multiplication deviation guard: the scaled reference
    // price is ref_out/ref_in * PRECISION; comparing without division requires
    //   abs(exec_out * ref_in - ref_out * exec_in) * ACCURACY
    //     <= deviation * ref_out * exec_in
    // computed with a sufficient widened integer type (U256) and checked narrowing.
    // The products ref_out * exec_in and the deviation product use PRECISION-scaled
    // values consistently; a widening overflow fails closed as Permanent.
    let exec_in = U256::from(amount_in);
    let exec_out = U256::from(amount_out);
    let ref_in = U256::from(ecosystem::params::PRECISION);
    let ref_out = U256::from(reference);
    let a = exec_out
      .checked_mul(ref_in)
      .ok_or_else(|| TaskFailure::permanent(DispatchError::Other("ReferenceGuardOverflow")))?;
    let b = exec_in
      .checked_mul(ref_out)
      .ok_or_else(|| TaskFailure::permanent(DispatchError::Other("ReferenceGuardOverflow")))?;
    let abs_diff = a.max(b) - a.min(b);
    let left = abs_diff
      .checked_mul(U256::from(1_000_000_000u64))
      .ok_or_else(|| TaskFailure::permanent(DispatchError::Other("ReferenceGuardOverflow")))?;
    let right = U256::from(ActorMaxSystemPriceDeviation::get().deconstruct())
      .checked_mul(ref_out)
      .and_then(|value| value.checked_mul(exec_in))
      .ok_or_else(|| TaskFailure::permanent(DispatchError::Other("ReferenceGuardOverflow")))?;
    if left > right {
      return Err(TaskFailure::temporary(DispatchError::Other(
        "SystemPriceDeviationExceeded",
      )));
    }
    Ok(())
  }
}

fn liquidity_lp_balance(who: &AccountId, asset_a: AssetKind, asset_b: AssetKind) -> Balance {
  let pool_id =
    <Runtime as pallet_asset_conversion::Config>::PoolLocator::pool_id(&asset_a, &asset_b).ok();
  let Some(pool_id) = pool_id else {
    return 0;
  };
  let Some(pool_info) = pallet_asset_conversion::Pools::<Runtime>::get(pool_id) else {
    return 0;
  };
  <pallet_assets::Pallet<Runtime> as FungiblesInspect<AccountId>>::balance(pool_info.lp_token, who)
}

/// System Actors genesis initializer for the current DEOS reference runtime.
///
/// Creates well-known System actors at genesis with deterministic `actor_id` values
/// defined in `primitives::ecosystem::actor_ids` (including sparse ranges).
/// The sovereign accounts are derived from `(ActorsPalletId, "system", actor_id)`
/// and can be computed offline for use in other configs.
pub struct TmctolGenesisSystemActors;

const SYSTEM_ACTOR_TOPOLOGY_IDS: [pallet_deos_actors::ActorId; 15] = [
  ecosystem::actor_ids::BURN_ACTOR_ID,
  ecosystem::actor_ids::FEE_SINK_ACTORS_ID,
  ecosystem::actor_ids::LIQUIDITY_ACTOR_ACTORS_ID,
  ecosystem::actor_ids::TOL_BUCKET_A_ACTORS_ID,
  ecosystem::actor_ids::TOL_BUCKET_B_ACTORS_ID,
  ecosystem::actor_ids::TOL_BUCKET_C_ACTORS_ID,
  ecosystem::actor_ids::TOL_BUCKET_D_ACTORS_ID,
  ecosystem::actor_ids::TREASURY_B_ACTORS_ID,
  ecosystem::actor_ids::TREASURY_C_ACTORS_ID,
  ecosystem::actor_ids::TREASURY_D_ACTORS_ID,
  ecosystem::actor_ids::BLDR_SPLITTER_ACTORS_ID,
  ecosystem::actor_ids::BLDR_LIQUIDITY_ACTOR_ID,
  ecosystem::actor_ids::BLDR_ANCHOR_ACTORS_ID,
  ecosystem::actor_ids::BLDR_TREASURY_ACTORS_ID,
  ecosystem::actor_ids::NATIVE_STAKING_LIQUIDITY_ACTOR_ID,
];

const SYSTEM_ACTIVATION_MANIFEST_EDGES: [(
  pallet_deos_actors::ActorId,
  pallet_deos_actors::ActorId,
); 11] = [
  (
    ecosystem::actor_ids::FEE_SINK_ACTORS_ID,
    ecosystem::actor_ids::NATIVE_STAKING_LIQUIDITY_ACTOR_ID,
  ),
  (
    ecosystem::actor_ids::LIQUIDITY_ACTOR_ACTORS_ID,
    ecosystem::actor_ids::TOL_BUCKET_A_ACTORS_ID,
  ),
  (
    ecosystem::actor_ids::LIQUIDITY_ACTOR_ACTORS_ID,
    ecosystem::actor_ids::TOL_BUCKET_B_ACTORS_ID,
  ),
  (
    ecosystem::actor_ids::LIQUIDITY_ACTOR_ACTORS_ID,
    ecosystem::actor_ids::TOL_BUCKET_C_ACTORS_ID,
  ),
  (
    ecosystem::actor_ids::LIQUIDITY_ACTOR_ACTORS_ID,
    ecosystem::actor_ids::TOL_BUCKET_D_ACTORS_ID,
  ),
  (
    ecosystem::actor_ids::TOL_BUCKET_B_ACTORS_ID,
    ecosystem::actor_ids::TREASURY_B_ACTORS_ID,
  ),
  (
    ecosystem::actor_ids::TOL_BUCKET_C_ACTORS_ID,
    ecosystem::actor_ids::TREASURY_C_ACTORS_ID,
  ),
  (
    ecosystem::actor_ids::TOL_BUCKET_D_ACTORS_ID,
    ecosystem::actor_ids::TREASURY_D_ACTORS_ID,
  ),
  (
    ecosystem::actor_ids::BLDR_SPLITTER_ACTORS_ID,
    ecosystem::actor_ids::BLDR_LIQUIDITY_ACTOR_ID,
  ),
  (
    ecosystem::actor_ids::BLDR_SPLITTER_ACTORS_ID,
    ecosystem::actor_ids::BLDR_TREASURY_ACTORS_ID,
  ),
  (
    ecosystem::actor_ids::BLDR_LIQUIDITY_ACTOR_ID,
    ecosystem::actor_ids::BLDR_ANCHOR_ACTORS_ID,
  ),
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SystemActivationEffect {
  CertifiedActorTransfer,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SystemActivationEdge {
  pub source: pallet_deos_actors::ActorId,
  pub target: pallet_deos_actors::ActorId,
  pub effect: SystemActivationEffect,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SystemActivationNode {
  pub actor_id: pallet_deos_actors::ActorId,
  pub rank: u8,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SystemActivationTopology {
  pub nodes: alloc::vec::Vec<SystemActivationNode>,
  pub edges: alloc::vec::Vec<SystemActivationEdge>,
}

pub struct DeosSystemActorContractValidator;

impl DeosSystemActorContractValidator {
  fn known_target(account: &AccountId) -> Option<pallet_deos_actors::ActorId> {
    SYSTEM_ACTOR_TOPOLOGY_IDS
      .into_iter()
      .find(|actor_id| crate::Actors::sovereign_account_id_system(*actor_id) == *account)
  }

  fn declared_targets(
    contract: &pallet_deos_actors::ActorContractOf<Runtime>,
  ) -> alloc::vec::Vec<pallet_deos_actors::ActorId> {
    let mut targets = alloc::vec::Vec::new();
    for step in &contract.steps {
      match &step.task {
        pallet_deos_actors::Task::Transfer { to, .. } => {
          if let Some(target) = Self::known_target(to)
            && !targets.contains(&target)
          {
            targets.push(target);
          }
        }
        _ => {}
      }
    }
    targets
  }

  fn contract_set(
    candidate: Option<(
      pallet_deos_actors::ActorId,
      &pallet_deos_actors::ActorContractOf<Runtime>,
    )>,
  ) -> Result<
    alloc::vec::Vec<(
      pallet_deos_actors::ActorId,
      pallet_deos_actors::ActorContractOf<Runtime>,
    )>,
    DispatchError,
  > {
    let mut contracts = alloc::vec::Vec::new();
    for actor_id in SYSTEM_ACTOR_TOPOLOGY_IDS {
      let contract = candidate
        .filter(|(candidate_id, _)| *candidate_id == actor_id)
        .map(|(_, contract)| contract.clone())
        .or_else(|| crate::Actors::actor_contract(actor_id));
      if let Some(contract) = contract {
        contracts.push((actor_id, contract));
      }
    }
    Ok(contracts)
  }

  fn target_actor(
    account: &AccountId,
    contracts: &[(
      pallet_deos_actors::ActorId,
      pallet_deos_actors::ActorContractOf<Runtime>,
    )],
  ) -> Option<pallet_deos_actors::ActorId> {
    contracts.iter().find_map(|(actor_id, contract)| {
      let target = crate::Actors::sovereign_account_id_system(*actor_id);
      (target == *account
        && matches!(
          contract.trigger,
          pallet_deos_actors::Trigger::AddressEvent { .. }
        ))
      .then_some(*actor_id)
    })
  }

  fn derive_edges(
    contracts: &[(
      pallet_deos_actors::ActorId,
      pallet_deos_actors::ActorContractOf<Runtime>,
    )],
  ) -> alloc::vec::Vec<SystemActivationEdge> {
    let mut edges = alloc::vec::Vec::new();
    for (source, contract) in contracts {
      for step in &contract.steps {
        match &step.task {
          pallet_deos_actors::Task::Transfer { to, .. } => {
            if let Some(target) = Self::target_actor(to, contracts) {
              let edge = SystemActivationEdge {
                source: *source,
                target,
                effect: SystemActivationEffect::CertifiedActorTransfer,
              };
              if !edges.contains(&edge) {
                edges.push(edge);
              }
            }
          }
          _ => {}
        }
      }
    }
    edges
  }

  fn topology_from_contracts(
    contracts: alloc::vec::Vec<(
      pallet_deos_actors::ActorId,
      pallet_deos_actors::ActorContractOf<Runtime>,
    )>,
  ) -> Result<SystemActivationTopology, DispatchError> {
    let edges = Self::derive_edges(&contracts);
    let mut ranks = [0u8; SYSTEM_ACTOR_TOPOLOGY_IDS.len()];
    let mut indegree = [0u8; SYSTEM_ACTOR_TOPOLOGY_IDS.len()];
    let mut present = [false; SYSTEM_ACTOR_TOPOLOGY_IDS.len()];
    for (actor_id, _) in &contracts {
      let index = SYSTEM_ACTOR_TOPOLOGY_IDS
        .iter()
        .position(|known| known == actor_id)
        .ok_or(DispatchError::Other("SystemActorOutsideTopologyManifest"))?;
      present[index] = true;
    }
    for edge in &edges {
      let target = SYSTEM_ACTOR_TOPOLOGY_IDS
        .iter()
        .position(|known| *known == edge.target)
        .ok_or(DispatchError::Other("SystemActivationTargetUnknown"))?;
      indegree[target] = indegree[target]
        .checked_add(1)
        .ok_or(DispatchError::Other("SystemActivationIndegreeOverflow"))?;
    }
    let mut processed = 0usize;
    let mut admitted = [false; SYSTEM_ACTOR_TOPOLOGY_IDS.len()];
    loop {
      let next = (0..SYSTEM_ACTOR_TOPOLOGY_IDS.len())
        .find(|index| present[*index] && !admitted[*index] && indegree[*index] == 0);
      let Some(index) = next else { break };
      admitted[index] = true;
      processed += 1;
      let source = SYSTEM_ACTOR_TOPOLOGY_IDS[index];
      for edge in edges.iter().filter(|edge| edge.source == source) {
        let target = SYSTEM_ACTOR_TOPOLOGY_IDS
          .iter()
          .position(|known| *known == edge.target)
          .ok_or(DispatchError::Other("SystemActivationTargetUnknown"))?;
        indegree[target] = indegree[target]
          .checked_sub(1)
          .ok_or(DispatchError::Other("SystemActivationIndegreeUnderflow"))?;
        ranks[target] = ranks[target].max(
          ranks[index]
            .checked_add(1)
            .ok_or(DispatchError::Other("SystemActivationRankOverflow"))?,
        );
      }
    }
    if processed != contracts.len() {
      return Err(DispatchError::Other("SystemActivationCycle"));
    }
    let nodes = contracts
      .iter()
      .map(|(actor_id, _)| {
        let index = SYSTEM_ACTOR_TOPOLOGY_IDS
          .iter()
          .position(|known| known == actor_id)
          .expect("contract set contains only manifest actors"); // deos-bypass: panic-owner — the bounded manifest admission check above owns membership.
        SystemActivationNode {
          actor_id: *actor_id,
          rank: ranks[index],
        }
      })
      .collect();
    Ok(SystemActivationTopology { nodes, edges })
  }

  pub fn projection() -> Result<SystemActivationTopology, DispatchError> {
    Self::topology_from_contracts(Self::contract_set(None)?)
  }

  pub fn manifest() -> Result<SystemActivationTopology, DispatchError> {
    let nodes = SYSTEM_ACTOR_TOPOLOGY_IDS
      .into_iter()
      .map(|actor_id| SystemActivationNode { actor_id, rank: 0 })
      .collect::<alloc::vec::Vec<_>>();
    let edges = SYSTEM_ACTIVATION_MANIFEST_EDGES
      .into_iter()
      .map(|(source, target)| SystemActivationEdge {
        source,
        target,
        effect: SystemActivationEffect::CertifiedActorTransfer,
      })
      .collect();
    Self::rank_topology(nodes, edges)
  }

  fn rank_topology(
    nodes: alloc::vec::Vec<SystemActivationNode>,
    edges: alloc::vec::Vec<SystemActivationEdge>,
  ) -> Result<SystemActivationTopology, DispatchError> {
    let mut ranked = SystemActivationTopology { nodes, edges };
    let mut ranks = [0u8; SYSTEM_ACTOR_TOPOLOGY_IDS.len()];
    let mut indegree = [0u8; SYSTEM_ACTOR_TOPOLOGY_IDS.len()];
    for edge in &ranked.edges {
      let target = SYSTEM_ACTOR_TOPOLOGY_IDS
        .iter()
        .position(|id| *id == edge.target)
        .ok_or(DispatchError::Other("SystemActivationTargetUnknown"))?;
      indegree[target] = indegree[target]
        .checked_add(1)
        .ok_or(DispatchError::Other("SystemActivationIndegreeOverflow"))?;
    }
    let mut admitted = [false; SYSTEM_ACTOR_TOPOLOGY_IDS.len()];
    let mut processed = 0usize;
    while let Some(index) =
      (0..SYSTEM_ACTOR_TOPOLOGY_IDS.len()).find(|index| !admitted[*index] && indegree[*index] == 0)
    {
      admitted[index] = true;
      processed += 1;
      for edge in ranked
        .edges
        .iter()
        .filter(|edge| edge.source == SYSTEM_ACTOR_TOPOLOGY_IDS[index])
      {
        let target = SYSTEM_ACTOR_TOPOLOGY_IDS
          .iter()
          .position(|id| *id == edge.target)
          .ok_or(DispatchError::Other("SystemActivationTargetUnknown"))?;
        indegree[target] = indegree[target]
          .checked_sub(1)
          .ok_or(DispatchError::Other("SystemActivationIndegreeUnderflow"))?;
        ranks[target] = ranks[target].max(
          ranks[index]
            .checked_add(1)
            .ok_or(DispatchError::Other("SystemActivationRankOverflow"))?,
        );
      }
    }
    if processed != SYSTEM_ACTOR_TOPOLOGY_IDS.len() {
      return Err(DispatchError::Other("SystemActivationCycle"));
    }
    for node in &mut ranked.nodes {
      let index = SYSTEM_ACTOR_TOPOLOGY_IDS
        .iter()
        .position(|id| *id == node.actor_id)
        .ok_or(DispatchError::Other("SystemActorOutsideTopologyManifest"))?;
      node.rank = ranks[index];
    }
    Ok(ranked)
  }

  fn validate_candidate(
    actor_id: pallet_deos_actors::ActorId,
    contract: &pallet_deos_actors::ActorContractOf<Runtime>,
  ) -> DispatchResult {
    Self::manifest()?;
    let targets = Self::declared_targets(contract);
    if !SYSTEM_ACTOR_TOPOLOGY_IDS.contains(&actor_id) {
      return if targets.is_empty() {
        Ok(())
      } else {
        Err(DispatchError::Other("SystemActorOutsideTopologyManifest"))
      };
    }
    for target in targets {
      if !SYSTEM_ACTIVATION_MANIFEST_EDGES.contains(&(actor_id, target)) {
        return Err(DispatchError::Other("SystemActivationEdgeUndeclared"));
      }
    }
    Ok(())
  }
}

impl pallet_deos_actors::SystemActorContractValidator<pallet_deos_actors::ActorContractOf<Runtime>>
  for DeosSystemActorContractValidator
{
  fn validate(
    actor_id: pallet_deos_actors::ActorId,
    contract: &pallet_deos_actors::ActorContractOf<Runtime>,
  ) -> DispatchResult {
    Self::validate_candidate(actor_id, contract)
  }
}

impl TmctolGenesisSystemActors {
  /// Runtime-topology accounts that retain one free native ED so arbitrarily small native ingress
  /// remains admissible under `pallet-balances` semantics.
  pub fn native_flow_anchor_accounts() -> alloc::vec::Vec<AccountId> {
    let mut accounts = (ecosystem::actor_ids::BURN_ACTOR_ID
      ..=ecosystem::actor_ids::NATIVE_STAKING_LIQUIDITY_ACTOR_ID)
      .map(crate::Actors::sovereign_account_id_system)
      .collect::<alloc::vec::Vec<_>>();
    accounts.push(crate::Staking::pool_account_for(
      <Runtime as pallet_staking::Config>::NativeStakingAssetId::get(),
    ));
    accounts.push(crate::Staking::native_security_reward_account());
    accounts
  }

  pub fn resolve_zap_slippage_tolerance(foreign: AssetKind) -> Perbill {
    let Some((native_reserve, _)) = AssetConversion::get_reserves(AssetKind::Native, foreign).ok()
    else {
      return ecosystem::params::LIQUIDITY_ACTOR_MAX_SWAP_SLIPPAGE;
    };
    let min_parts = u128::from(ecosystem::params::LIQUIDITY_ACTOR_MIN_SWAP_SLIPPAGE.deconstruct());
    let max_parts = u128::from(ecosystem::params::LIQUIDITY_ACTOR_MAX_SWAP_SLIPPAGE.deconstruct());
    let reference_depth =
      ecosystem::params::LIQUIDITY_ACTOR_SLIPPAGE_REFERENCE_NATIVE_RESERVE.max(1);
    let scaled_parts = max_parts
      .saturating_mul(reference_depth)
      .saturating_div(native_reserve.max(1));
    let clamped_parts = scaled_parts.clamp(min_parts, max_parts);
    Perbill::from_parts(clamped_parts as u32)
  }
}

impl
  pallet_deos_actors::GenesisSystemActors<AccountId, pallet_deos_actors::ActorContractOf<Runtime>>
  for TmctolGenesisSystemActors
{
  fn system_actors() -> alloc::vec::Vec<(
    pallet_deos_actors::ActorId,
    AccountId,
    pallet_deos_actors::Mutability,
    pallet_deos_actors::ActorContractOf<Runtime>,
  )> {
    use pallet_deos_actors::{ActorContract, FundingSourcePolicy, Mutability, Trigger};
    use polkadot_sdk::sp_runtime::traits::AccountIdConversion;
    let governance: AccountId = ActorsPalletId::get().into_account_truncating();

    // --- Burn Actor (actor_id = 0) ---
    // Omnivorous intake: any verified inbound value signals one bounded pass that
    // swaps configured foreign balances to native and burns available native.
    let burn_trigger = Trigger::address_event(
      pallet_deos_actors::SourceFilter::Any,
      pallet_deos_actors::AssetFilter::Any,
    );
    let dust = ecosystem::params::BURN_ACTOR_DUST_THRESHOLD;
    // Genesis contract_steps: swap known foreign assets → native, then burn.
    // Governance replaces the canonical contract when adding steps for new foreign assets.
    let burn_contract_steps: pallet_deos_actors::ContractSteps<Runtime> =
      Self::build_burn_contract_steps(alloc::vec![], dust);

    // --- Fee Sink (actor_id = 1) ---
    // Collection only grows the ledger buffer; one ordinary cadence owns allocation.
    let fee_sink_trigger = Trigger::cadenced(ecosystem::params::FEE_SINK_CADENCE_TICKS);
    let fee_sink_contract_steps: pallet_deos_actors::ContractSteps<Runtime> =
      Self::build_fee_sink_contract_steps();

    alloc::vec![
      (
        ecosystem::actor_ids::BURN_ACTOR_ID,
        governance.clone(),
        Mutability::Mutable,
        ActorContract {
          trigger: burn_trigger,
          cooldown_blocks: ecosystem::params::SYSTEM_ACTORS_COOLDOWN_BLOCKS,
          window: None,
          steps: burn_contract_steps,
          funding: FundingSourcePolicy::RuntimePolicy,
          on_unfunded: pallet_deos_actors::OnUnfunded::Close,
          close_when: None,
          parked_balance_activation: None,
          auto_close_at_cycle_nonce: None,
        },
      ),
      (
        ecosystem::actor_ids::FEE_SINK_ACTORS_ID,
        governance.clone(),
        Mutability::Mutable,
        ActorContract {
          trigger: fee_sink_trigger,
          cooldown_blocks: 0,
          window: None,
          steps: fee_sink_contract_steps,
          funding: FundingSourcePolicy::RuntimePolicy,
          on_unfunded: pallet_deos_actors::OnUnfunded::Close,
          close_when: None,
          parked_balance_activation: None,
          auto_close_at_cycle_nonce: None,
        },
      ),
      // --- BLDR Splitter (actor_id = 10) ---
      // Receives 66% of TMC-minted $BLDR, splits 50/50 to BLDR liquidity + treasury lanes.
      (
        ecosystem::actor_ids::BLDR_SPLITTER_ACTORS_ID,
        governance,
        Mutability::Mutable,
        ActorContract {
          trigger: Trigger::address_event(
            pallet_deos_actors::SourceFilter::Any,
            pallet_deos_actors::AssetFilter::Any,
          ),
          cooldown_blocks: ecosystem::params::SYSTEM_ACTORS_COOLDOWN_BLOCKS,
          window: None,
          steps: Self::build_bldr_splitter_contract_steps(
            AssetKind::Local(ecosystem::protocol_tokens::BLDR_ASSET_ID),
            dust,
          ),
          funding: FundingSourcePolicy::RuntimePolicy,
          on_unfunded: pallet_deos_actors::OnUnfunded::Close,
          close_when: None,
          parked_balance_activation: None,
          auto_close_at_cycle_nonce: None,
        },
      ),
    ]
  }

  fn dormant_system_actors() -> alloc::vec::Vec<(
    pallet_deos_actors::ActorId,
    AccountId,
    pallet_deos_actors::Mutability,
  )> {
    use pallet_deos_actors::Mutability;
    use polkadot_sdk::sp_runtime::traits::AccountIdConversion;
    let governance: AccountId = ActorsPalletId::get().into_account_truncating();
    alloc::vec![
      (
        ecosystem::actor_ids::TOL_BUCKET_A_ACTORS_ID,
        Mutability::Immutable,
      ),
      (
        ecosystem::actor_ids::LIQUIDITY_ACTOR_ACTORS_ID,
        Mutability::Mutable,
      ),
      (
        ecosystem::actor_ids::TOL_BUCKET_B_ACTORS_ID,
        Mutability::Mutable,
      ),
      (
        ecosystem::actor_ids::TOL_BUCKET_C_ACTORS_ID,
        Mutability::Mutable,
      ),
      (
        ecosystem::actor_ids::TOL_BUCKET_D_ACTORS_ID,
        Mutability::Mutable,
      ),
      (
        ecosystem::actor_ids::TREASURY_B_ACTORS_ID,
        Mutability::Mutable,
      ),
      (
        ecosystem::actor_ids::TREASURY_C_ACTORS_ID,
        Mutability::Mutable,
      ),
      (
        ecosystem::actor_ids::TREASURY_D_ACTORS_ID,
        Mutability::Mutable,
      ),
      (
        ecosystem::actor_ids::BLDR_LIQUIDITY_ACTOR_ID,
        Mutability::Mutable,
      ),
      (
        ecosystem::actor_ids::BLDR_ANCHOR_ACTORS_ID,
        Mutability::Immutable,
      ),
      (
        ecosystem::actor_ids::BLDR_TREASURY_ACTORS_ID,
        Mutability::Mutable,
      ),
      (
        ecosystem::actor_ids::NATIVE_STAKING_LIQUIDITY_ACTOR_ID,
        Mutability::Mutable,
      ),
    ]
    .into_iter()
    .map(|(actor_id, mutability)| (actor_id, governance.clone(), mutability))
    .collect()
  }

  fn integrity_test() {
    use pallet_deos_actors::{AmountResolution, FundingSourcePolicy, Mutability, Task, Trigger};

    use polkadot_sdk::sp_runtime::traits::AccountIdConversion;
    DeosSystemActorContractValidator::manifest()
      .expect("System Actor activation manifest must be acyclic"); // deos-bypass: panic-owner — runtime integrity owns the bounded static catalog.
    for (actor_id, _, _, contract) in Self::system_actors() {
      DeosSystemActorContractValidator::validate_candidate(actor_id, &contract)
        .expect("genesis System Actor effects must fit the activation manifest"); // deos-bypass: panic-owner — runtime integrity owns the bounded genesis catalog.
    }
    let system_control_account: AccountId = ActorsPalletId::get().into_account_truncating();
    for (_, owner, _, _) in Self::system_actors() {
      assert_eq!(
        owner, system_control_account,
        "executable System Actor owner must be the non-signable Actors pallet account",
      );
    }
    for (_, owner, _) in Self::dormant_system_actors() {
      assert_eq!(
        owner, system_control_account,
        "dormant System Actor owner must be the non-signable Actors pallet account",
      );
    }

    let fee_sink_id = ecosystem::actor_ids::FEE_SINK_ACTORS_ID;
    let fee_sink = Self::system_actors()
      .into_iter()
      .find(|(actor_id, _, _, _)| *actor_id == fee_sink_id);
    assert!(fee_sink.is_some(), "Fee Sink System Actor must exist");
    let Some((_, _, mutability, contract)) = fee_sink else {
      return;
    };
    assert_eq!(mutability, Mutability::Mutable, "Fee Sink must be Mutable");
    assert_eq!(
      contract.trigger,
      Trigger::cadenced(ecosystem::params::FEE_SINK_CADENCE_TICKS),
      "Fee Sink must use the canonical timestamp cadence",
    );
    assert_eq!(
      contract.funding,
      FundingSourcePolicy::RuntimePolicy,
      "Fee Sink must accept runtime-certified fee ingress",
    );
    assert_eq!(contract.close_when, None, "Fee Sink must remain persistent",);

    assert!(
      Self::dormant_system_actors()
        .iter()
        .any(|(actor_id, _, _)| {
          *actor_id == ecosystem::actor_ids::NATIVE_STAKING_LIQUIDITY_ACTOR_ID
        }),
      "Fee Sink liquidity ingress must retain its System sovereign locator",
    );
    let staking_pool = crate::Staking::pool_account_for(0);
    let reward_account = crate::Staking::native_security_reward_account();
    let liquidity_actor = crate::Actors::sovereign_account_id_system(
      ecosystem::actor_ids::NATIVE_STAKING_LIQUIDITY_ACTOR_ID,
    );
    let expected_legs = if crate::Staking::native_security_mode()
      == pallet_staking::NativeSecurityMode::LpBackedSelection
    {
      alloc::vec![
        (reward_account.clone(), Perbill::from_percent(34)),
        (staking_pool.clone(), Perbill::from_percent(33)),
        (liquidity_actor.clone(), Perbill::from_percent(33)),
      ]
    } else {
      alloc::vec![
        (staking_pool.clone(), Perbill::from_percent(50)),
        (liquidity_actor.clone(), Perbill::from_percent(50)),
      ]
    };
    assert_eq!(
      contract.steps.len(),
      expected_legs.len(),
      "one Transfer per allocation leg"
    );
    for (index, (step, (to, share))) in contract.steps.iter().zip(expected_legs).enumerate() {
      let expected_amount = if index == 0 {
        AmountResolution::CaptureCycleBalance {
          percent: ecosystem::params::FEE_SINK_BUFFER_PCT,
          share,
        }
      } else {
        AmountResolution::CycleBalancePercent(share)
      };
      assert_eq!(
        step.task,
        Task::Transfer {
          to,
          asset: AssetKind::Native,
          amount: expected_amount
        },
        "Fee Sink allocation topology drifted"
      );
    }

    let fee_sink_account = crate::Actors::sovereign_account_id_system(fee_sink_id);
    assert_eq!(
      <Runtime as pallet_deos_actors::Config>::FeeSink::get(),
      fee_sink_account,
      "fee collection and the Fee Sink actor must share one custody account",
    );
    let distinct_accounts = [
      fee_sink_account.clone(),
      staking_pool.clone(),
      reward_account.clone(),
      liquidity_actor.clone(),
      crate::Staking::native_lp_lock_account(),
      crate::configs::governance_config::governance_vote_power_custody_account(),
    ]
    .into_iter()
    .collect::<alloc::collections::BTreeSet<_>>();
    assert_eq!(
      distinct_accounts.len(),
      6,
      "fee, staking, security, liquidity, LP lock, and governance custody accounts must not alias",
    );
    let anchor_accounts = Self::native_flow_anchor_accounts();
    for account in [
      fee_sink_account,
      staking_pool,
      reward_account,
      liquidity_actor,
    ] {
      assert!(
        anchor_accounts.contains(&account),
        "every arbitrarily small native-flow endpoint must own a genesis ED anchor",
      );
    }
  }
}

impl TmctolGenesisSystemActors {
  fn all_conditions(
    predicates: alloc::vec::Vec<
      pallet_deos_actors::Predicate<AssetKind, Balance, u32, primitives::OracleFeedId>,
    >,
  ) -> Option<pallet_deos_actors::PreconditionOf<Runtime>> {
    let clause = predicates
      .into_iter()
      .collect::<alloc::vec::Vec<_>>()
      .try_into()
      .expect("runtime predicate clause fits MaxPredicatesPerClause");
    Some(pallet_deos_actors::Precondition {
      clauses: alloc::vec![clause]
        .try_into()
        .expect("runtime clause fits MaxPreconditionClauses"),
    })
  }

  fn minimum_base_for_perbill_output(minimum_output: Balance, share: Perbill) -> Balance {
    let parts = u128::from(share.deconstruct());
    assert!(parts > 0, "Fee Sink allocation shares must be nonzero");
    let accuracy = u128::from(Perbill::one().deconstruct());
    let numerator =
      sp_core::U256::from(minimum_output).saturating_mul(sp_core::U256::from(accuracy));
    let rounded = numerator.saturating_add(sp_core::U256::from(parts.saturating_sub(1)))
      / sp_core::U256::from(parts);
    rounded.try_into().unwrap_or(Balance::MAX)
  }

  fn build_distribution_steps(
    asset: AssetKind,
    percent: Perbill,
    recipients: alloc::vec::Vec<(AccountId, Perbill)>,
    precondition: Option<pallet_deos_actors::PreconditionOf<Runtime>>,
  ) -> alloc::vec::Vec<pallet_deos_actors::StepOf<Runtime>> {
    use pallet_deos_actors::{AmountResolution, Step, StepErrorPolicy, Task};
    recipients
      .into_iter()
      .enumerate()
      .map(|(index, (to, share))| Step {
        precondition: if index == 0 {
          precondition.clone()
        } else {
          None
        },
        task: Task::Transfer {
          to,
          asset,
          amount: if index == 0 {
            AmountResolution::CaptureCycleBalance { percent, share }
          } else {
            AmountResolution::CycleBalancePercent(share)
          },
        },
        on_error: StepErrorPolicy::AbortCycle,
      })
      .collect()
  }

  pub fn build_fee_sink_contract_steps() -> pallet_deos_actors::ContractSteps<Runtime> {
    let lp_backed = crate::Staking::native_security_mode()
      == pallet_staking::NativeSecurityMode::LpBackedSelection;
    let legs = if lp_backed {
      alloc::vec![
        (
          crate::Staking::native_security_reward_account(),
          Perbill::from_percent(34)
        ),
        (
          crate::Staking::pool_account_for(0),
          Perbill::from_percent(33)
        ),
        (
          crate::Actors::sovereign_account_id_system(
            ecosystem::actor_ids::NATIVE_STAKING_LIQUIDITY_ACTOR_ID,
          ),
          Perbill::from_percent(33)
        ),
      ]
    } else {
      alloc::vec![
        (
          crate::Staking::pool_account_for(0),
          Perbill::from_percent(50)
        ),
        (
          crate::Actors::sovereign_account_id_system(
            ecosystem::actor_ids::NATIVE_STAKING_LIQUIDITY_ACTOR_ID,
          ),
          Perbill::from_percent(50)
        ),
      ]
    };
    let mut minimum_processed = 0;
    for leg in &legs {
      minimum_processed = minimum_processed.max(Self::minimum_base_for_perbill_output(
        ExistentialDeposit::get(),
        leg.1,
      ));
    }
    assert!(
      minimum_processed > 0,
      "Fee Sink has at least one allocation leg"
    );
    let required_spendable = Self::minimum_base_for_perbill_output(
      minimum_processed,
      ecosystem::params::FEE_SINK_BUFFER_PCT,
    );
    let minimum_balance = ExistentialDeposit::get()
      .saturating_add(required_spendable)
      .saturating_sub(1);
    Self::build_distribution_steps(
      AssetKind::Native,
      ecosystem::params::FEE_SINK_BUFFER_PCT,
      legs,
      Self::all_conditions(alloc::vec![pallet_deos_actors::Predicate::BalanceAbove {
        asset: AssetKind::Native,
        threshold: minimum_balance
      }]),
    )
    .try_into()
    .expect("phase-aware fee-sink contract_steps fits")
  }

  /// Builds the Burn Actor contract_steps: for each known foreign asset, add a
  /// conditional SwapIn step (skip if balance < dust), then a final Burn step.
  pub fn build_burn_contract_steps(
    foreign_assets: alloc::vec::Vec<AssetKind>,
    dust_threshold: Balance,
  ) -> pallet_deos_actors::ContractSteps<Runtime> {
    use pallet_deos_actors::{AmountResolution, Predicate, Step, StepErrorPolicy, Task};
    let dust_guard = |asset: AssetKind| {
      Self::all_conditions(alloc::vec![Predicate::BalanceAbove {
        asset,
        threshold: dust_threshold,
      }])
    };
    let mut steps: alloc::vec::Vec<pallet_deos_actors::StepOf<Runtime>> = alloc::vec::Vec::new();
    for foreign in foreign_assets {
      steps.push(Step {
        precondition: dust_guard(foreign),
        task: Task::SwapIn {
          asset_in: foreign,
          amount_in: AmountResolution::Percent(Perbill::one()),
          asset_out: AssetKind::Native,
          slippage_tolerance: ecosystem::params::SYSTEM_ACTORS_MAX_SWAP_SLIPPAGE,
        },
        on_error: StepErrorPolicy::ContinueNextStep,
      });
    }
    // Final step: burn all accumulated native (only if above dust)
    steps.push(Step {
      precondition: dust_guard(AssetKind::Native),
      task: Task::Burn {
        asset: AssetKind::Native,
        amount: AmountResolution::Percent(Perbill::one()),
      },
      on_error: StepErrorPolicy::AbortCycle,
    });
    steps
      .try_into()
      .expect("burn contract_steps fits within MaxContractSteps")
  }

  /// Builds the Liquidity Actor contract_steps for a specific foreign asset / LP pair.
  ///
  /// Called by governance after pool creation, since LP asset IDs are
  /// pool-specific and unknown at genesis.
  ///
  /// Contract steps:
  /// 1. If Native > dust AND Foreign > dust → AddLiquidity (opportunistic)
  /// 2. If Foreign > dust → SwapIn Foreign→Native with reserve-aware slippage
  /// 3. If LP > dust → Four Transfer Steps distribute LP to TOL buckets (50/16.67/16.67/16.66)
  pub fn build_zap_contract_steps(
    foreign: AssetKind,
    lp_asset: AssetKind,
    dust_threshold: Balance,
  ) -> pallet_deos_actors::ContractSteps<Runtime> {
    use pallet_deos_actors::{AmountResolution, Predicate, Step, StepErrorPolicy, Task};
    let dust_guard = |asset: AssetKind| {
      Self::all_conditions(alloc::vec![Predicate::BalanceAbove {
        asset,
        threshold: dust_threshold,
      }])
    };
    let dual_dust_guard = |asset_a: AssetKind, asset_b: AssetKind| {
      Self::all_conditions(alloc::vec![
        Predicate::BalanceAbove {
          asset: asset_a,
          threshold: dust_threshold,
        },
        Predicate::BalanceAbove {
          asset: asset_b,
          threshold: dust_threshold,
        },
      ])
    };
    let slippage_tolerance = Self::resolve_zap_slippage_tolerance(foreign);
    let mut steps: alloc::vec::Vec<pallet_deos_actors::StepOf<Runtime>> = alloc::vec![
      // Step 1: Opportunistic LP provisioning — add both sides at current pool ratio
      // A 100% current percentage subtracts ED at resolution, safe with Preserve semantics.
      Step {
        precondition: dual_dust_guard(AssetKind::Native, foreign),
        task: Task::AddLiquidity {
          asset_a: AssetKind::Native,
          asset_b: foreign,
          amount_a: AmountResolution::Percent(Perbill::one()),
          amount_b: AmountResolution::Percent(Perbill::one()),
          min_lp_out: 1,
        },
        on_error: StepErrorPolicy::ContinueNextStep,
      },
      // Step 2: Patriotic accumulation — convert leftover Foreign to Native
      Step {
        precondition: dust_guard(foreign),
        task: Task::SwapIn {
          asset_in: foreign,
          amount_in: AmountResolution::Percent(Perbill::one()),
          asset_out: AssetKind::Native,
          slippage_tolerance,
        },
        on_error: StepErrorPolicy::ContinueNextStep,
      },
    ];
    steps.extend(Self::build_distribution_steps(
      lp_asset,
      Perbill::one(),
      alloc::vec![
        (
          pallet_deos_actors::Pallet::<Runtime>::sovereign_account_id_system(
            ecosystem::actor_ids::TOL_BUCKET_A_ACTORS_ID
          ),
          ecosystem::params::TOL_BUCKET_A_ALLOCATION
        ),
        (
          pallet_deos_actors::Pallet::<Runtime>::sovereign_account_id_system(
            ecosystem::actor_ids::TOL_BUCKET_B_ACTORS_ID
          ),
          ecosystem::params::TOL_BUCKET_B_ALLOCATION
        ),
        (
          pallet_deos_actors::Pallet::<Runtime>::sovereign_account_id_system(
            ecosystem::actor_ids::TOL_BUCKET_C_ACTORS_ID
          ),
          ecosystem::params::TOL_BUCKET_C_ALLOCATION
        ),
        (
          pallet_deos_actors::Pallet::<Runtime>::sovereign_account_id_system(
            ecosystem::actor_ids::TOL_BUCKET_D_ACTORS_ID
          ),
          ecosystem::params::TOL_BUCKET_D_ALLOCATION
        ),
      ],
      dust_guard(lp_asset),
    ));
    steps
      .try_into()
      .expect("Liquidity Actor contract_steps fits within MaxContractSteps")
  }

  /// Builds the Bucket-side half of production-admissible LP unwind.
  ///
  /// The Bucket transfers a bounded LP fraction into the paired Treasury sovereign.
  /// The Treasury then removes liquidity in its own independently admitted cycle.
  pub fn build_bucket_lp_transfer_contract_steps(
    lp_asset: AssetKind,
    dust_threshold: Balance,
    unwind_pct: polkadot_sdk::sp_runtime::Perbill,
    treasury_actor_id: u64,
  ) -> pallet_deos_actors::ContractSteps<Runtime> {
    use pallet_deos_actors::{AmountResolution, Predicate, Step, StepErrorPolicy, Task};
    let treasury_account =
      pallet_deos_actors::Pallet::<Runtime>::sovereign_account_id_system(treasury_actor_id);
    alloc::vec![Step {
      precondition: Self::all_conditions(alloc::vec![Predicate::BalanceAbove {
        asset: lp_asset,
        threshold: dust_threshold,
      }]),
      task: Task::Transfer {
        to: treasury_account,
        asset: lp_asset,
        amount: AmountResolution::Percent(unwind_pct),
      },
      on_error: StepErrorPolicy::AbortCycle,
    }]
    .try_into()
    .expect("single-step Bucket LP transfer fits")
  }

  /// Builds the Treasury-side half of production-admissible LP unwind.
  ///
  /// Removing all preservable LP leaves both underlying assets in Treasury custody.
  pub fn build_treasury_lp_unwind_contract_steps(
    lp_asset: AssetKind,
    dust_threshold: Balance,
  ) -> Result<pallet_deos_actors::ContractSteps<Runtime>, DispatchError> {
    use pallet_deos_actors::{AmountResolution, Predicate, Step, StepErrorPolicy, Task};
    let AssetKind::Local(lp_id) = lp_asset else {
      return Err(DispatchError::Other("TreasuryLpUnwindRequiresLocalLpAsset"));
    };
    let (asset_a, asset_b) = crate::DeosRouter::lp_pair_by_token_id(lp_id).ok_or(
      DispatchError::Other("TreasuryLpUnwindRequiresRegisteredLpPair"),
    )?;
    alloc::vec![Step {
      precondition: Self::all_conditions(alloc::vec![Predicate::BalanceAbove {
        asset: lp_asset,
        threshold: dust_threshold,
      }]),
      task: Task::RemoveLiquidity {
        lp_asset,
        asset_a,
        asset_b,
        lp_amount: AmountResolution::Percent(Perbill::one()),
        min_amount_a: 1,
        min_amount_b: 1,
      },
      on_error: StepErrorPolicy::AbortCycle,
    }]
    .try_into()
    .map_err(|_| DispatchError::Other("TreasuryLpUnwindContractStepsOverflow"))
  }

  /// Builds the BLDR Splitter contract_steps.
  ///
  /// Receives the minted $BLDR liquidity share from TMC output and splits it 50/50
  /// between BLDR liquidity and treasury lanes. TMC routes collateral directly to
  /// the BLDR Liquidity Actor.
  pub fn build_bldr_splitter_contract_steps(
    bldr_asset: AssetKind,
    dust_threshold: Balance,
  ) -> pallet_deos_actors::ContractSteps<Runtime> {
    use pallet_deos_actors::Predicate;
    let dust_guard = |asset: AssetKind| {
      Self::all_conditions(alloc::vec![Predicate::BalanceAbove {
        asset,
        threshold: dust_threshold,
      }])
    };
    let bldr_liquidity_account = pallet_deos_actors::Pallet::<Runtime>::sovereign_account_id_system(
      ecosystem::actor_ids::BLDR_LIQUIDITY_ACTOR_ID,
    );
    let bldr_treasury_account = pallet_deos_actors::Pallet::<Runtime>::sovereign_account_id_system(
      ecosystem::actor_ids::BLDR_TREASURY_ACTORS_ID,
    );
    let steps = Self::build_distribution_steps(
      bldr_asset,
      Perbill::one(),
      alloc::vec![
        (
          bldr_liquidity_account,
          ecosystem::params::BLDR_SPLITTER_LIQUIDITY_SHARE
        ),
        (
          bldr_treasury_account,
          ecosystem::params::BLDR_SPLITTER_TREASURY_SHARE
        ),
      ],
      dust_guard(bldr_asset),
    );
    steps
      .try_into()
      .expect("BLDR splitter contract_steps fits within MaxContractSteps")
  }

  /// Builds the BLDR Liquidity Actor contract_steps for NTVE-BLDR provisioning.
  ///
  /// Contract steps:
  /// 1. AddLiquidity(NTVE, BLDR) — opportunistic at current pool ratio
  /// 2. Transfer(LP → BLDR Anchor, 100%)
  pub fn build_bldr_liquidity_contract_steps(
    bldr_asset: AssetKind,
    lp_asset: AssetKind,
    dust_threshold: Balance,
  ) -> pallet_deos_actors::ContractSteps<Runtime> {
    use pallet_deos_actors::{AmountResolution, Predicate, Step, StepErrorPolicy, Task};
    let dust_guard = |asset: AssetKind| {
      Self::all_conditions(alloc::vec![Predicate::BalanceAbove {
        asset,
        threshold: dust_threshold,
      }])
    };
    let dual_dust_guard = |asset_a: AssetKind, asset_b: AssetKind| {
      Self::all_conditions(alloc::vec![
        Predicate::BalanceAbove {
          asset: asset_a,
          threshold: dust_threshold,
        },
        Predicate::BalanceAbove {
          asset: asset_b,
          threshold: dust_threshold,
        },
      ])
    };
    let bldr_anchor = pallet_deos_actors::Pallet::<Runtime>::sovereign_account_id_system(
      ecosystem::actor_ids::BLDR_ANCHOR_ACTORS_ID,
    );
    let steps: alloc::vec::Vec<pallet_deos_actors::StepOf<Runtime>> = alloc::vec![
      Step {
        precondition: dual_dust_guard(AssetKind::Native, bldr_asset),
        task: Task::AddLiquidity {
          asset_a: AssetKind::Native,
          asset_b: bldr_asset,
          amount_a: AmountResolution::Percent(Perbill::one()),
          amount_b: AmountResolution::Percent(Perbill::one()),
          min_lp_out: 1,
        },
        on_error: StepErrorPolicy::ContinueNextStep,
      },
      Step {
        precondition: dust_guard(lp_asset),
        task: Task::Transfer {
          to: bldr_anchor,
          asset: lp_asset,
          amount: AmountResolution::Percent(Perbill::one()),
        },
        on_error: StepErrorPolicy::AbortCycle,
      },
    ];
    steps
      .try_into()
      .expect("BLDR Liquidity Actor contract_steps fits within MaxContractSteps")
  }

  /// Builds and activates the Native Staking Liquidity Actor execution plan.
  ///
  /// Contract steps:
  /// 1. DonateLiquidity — stake the calculated NTVE side and donate balanced reserves
  pub fn activate_native_staking_liquidity_actor(
    dust_threshold: Balance,
  ) -> polkadot_sdk::sp_runtime::DispatchResult {
    Self::ensure_native_staking_liquidity_ready()?;
    let contract_steps = Self::build_native_staking_liquidity_contract_steps(dust_threshold);
    crate::Actors::activate_actor(
      RuntimeOrigin::root(),
      ecosystem::actor_ids::NATIVE_STAKING_LIQUIDITY_ACTOR_ID,
      pallet_deos_actors::ActorContract {
        trigger: pallet_deos_actors::Trigger::address_event(
          pallet_deos_actors::SourceFilter::Any,
          pallet_deos_actors::AssetFilter::Any,
        ),
        cooldown_blocks: ecosystem::params::SYSTEM_ACTORS_COOLDOWN_BLOCKS,
        window: None,
        steps: contract_steps,
        on_unfunded: pallet_deos_actors::OnUnfunded::Close,
        close_when: None,
        parked_balance_activation: None,
        funding: pallet_deos_actors::FundingSourcePolicy::RuntimePolicy,
        auto_close_at_cycle_nonce: None,
      },
    )
  }

  pub fn ensure_native_staking_liquidity_ready() -> polkadot_sdk::sp_runtime::DispatchResult {
    let native_asset_id = <Runtime as pallet_staking::Config>::NativeStakingAssetId::get();
    let staked_asset_id = crate::Staking::staked_asset_id(native_asset_id)
      .ok_or(DispatchError::Other("StakedAssetUnavailable"))?;
    if !<pallet_assets::Pallet<Runtime> as FungiblesInspect<AccountId>>::asset_exists(
      staked_asset_id,
    ) {
      return Err(DispatchError::Other("StakedAssetUnavailable"));
    }
    pallet_staking::Pools::<Runtime>::get(native_asset_id)
      .ok_or(DispatchError::Other("NativeStakingPoolUnavailable"))?;
    let actor_id = ecosystem::actor_ids::NATIVE_STAKING_LIQUIDITY_ACTOR_ID;
    if crate::Actors::active_actor_state(actor_id).is_none()
      && crate::Actors::actor_identities(actor_id).is_none()
    {
      return Err(DispatchError::Other(
        "NativeStakingLiquidityActorUnavailable",
      ));
    }
    let base_asset = AssetKind::Local(native_asset_id);
    let staked_asset = AssetKind::Local(staked_asset_id);
    AssetConversion::get_reserves(base_asset, staked_asset)
      .map_err(|_| DispatchError::Other("NativeStakingAmmUnavailable"))?;
    Ok(())
  }

  pub fn build_native_staking_liquidity_contract_steps(
    dust_threshold: Balance,
  ) -> pallet_deos_actors::ContractSteps<Runtime> {
    use pallet_deos_actors::{AmountResolution, Predicate, Step, StepErrorPolicy, Task};
    let native_staking_asset_id = <Runtime as pallet_staking::Config>::NativeStakingAssetId::get();
    let native_asset = AssetKind::Local(native_staking_asset_id);
    let staked_asset_id = crate::Staking::staked_asset_id(native_staking_asset_id)
      .expect("native staking liquidity activation checks staked asset first");
    let staked_asset = AssetKind::Local(staked_asset_id);
    let native_dust = Self::all_conditions(alloc::vec![Predicate::BalanceAbove {
      asset: native_asset,
      threshold: dust_threshold,
    }]);
    let steps: alloc::vec::Vec<pallet_deos_actors::StepOf<Runtime>> = alloc::vec![Step {
      precondition: native_dust,
      task: Task::DonateLiquidity {
        asset_a: native_asset,
        asset_b: staked_asset,
        max_amount_a: AmountResolution::Percent(Perbill::one()),
        max_ratio_error: ecosystem::params::NATIVE_STAKING_LP_DONATION_MAX_RATIO_ERROR,
      },
      on_error: StepErrorPolicy::AbortCycle,
    }];
    steps
      .try_into()
      .expect("native staking liquidity execution plan fits within MaxContractSteps")
  }

  /// Builds the Treasury B BLDR buyback-and-burn contract_steps.
  ///
  /// Contract steps:
  /// 1. SwapIn(NTVE → target) — amount resolved as % of current NTVE balance
  /// 2. Burn(target, 100% current) — destroy all acquired tokens
  ///
  /// Multiple small buybacks per day create smooth market pressure.
  pub fn build_treasury_b_buyback_contract_steps(
    target_asset: AssetKind,
    buyback_pct: polkadot_sdk::sp_runtime::Perbill,
    dust_threshold: Balance,
    slippage: polkadot_sdk::sp_runtime::Perbill,
  ) -> pallet_deos_actors::ContractSteps<Runtime> {
    use pallet_deos_actors::{AmountResolution, Predicate, Step, StepErrorPolicy, Task};
    let native_dust = Self::all_conditions(alloc::vec![Predicate::BalanceAbove {
      asset: AssetKind::Native,
      threshold: dust_threshold,
    }]);
    let target_dust = Self::all_conditions(alloc::vec![Predicate::BalanceAbove {
      asset: target_asset,
      threshold: dust_threshold,
    }]);
    let steps: alloc::vec::Vec<pallet_deos_actors::StepOf<Runtime>> = alloc::vec![
      // Step 1: Swap NTVE → target (% of current balance)
      Step {
        precondition: native_dust,
        task: Task::SwapIn {
          asset_in: AssetKind::Native,
          amount_in: AmountResolution::Percent(buyback_pct),
          asset_out: target_asset,
          slippage_tolerance: slippage,
        },
        on_error: StepErrorPolicy::AbortCycle,
      },
      // Step 2: Burn all acquired target tokens
      Step {
        precondition: target_dust,
        task: Task::Burn {
          asset: target_asset,
          amount: AmountResolution::Percent(Perbill::one()),
        },
        on_error: StepErrorPolicy::AbortCycle,
      },
    ];
    steps
      .try_into()
      .expect("Treasury B buyback contract_steps fits within MaxContractSteps")
  }
}

pub struct TmctolStakingOps;
impl TmctolStakingOps {
  fn staking_asset_id(asset: AssetKind) -> u32 {
    match asset {
      AssetKind::Native => <Runtime as pallet_staking::Config>::NativeStakingAssetId::get(),
      AssetKind::Foreign(id) | AssetKind::Local(id) => id,
    }
  }
}

impl pallet_deos_actors::adapters::StakingOps<AccountId, AssetKind, Balance> for TmctolStakingOps {
  fn stake(who: &AccountId, asset: AssetKind, amount: Balance) -> Result<(), TaskFailure> {
    let effect = || -> Result<(), TaskFailure> {
      let _ = crate::Staking::stake(
        RuntimeOrigin::signed(who.clone()).into(),
        Self::staking_asset_id(asset),
        amount,
      )
      .map_err(TaskFailure::permanent)?;
      Ok(())
    };
    if is_active_user_actor(who) {
      with_user_action_fee_capacity(
        &ExecutionContext::new(who, ActorType::User),
        <crate::weights::pallet_deos_actors::SubstrateWeight<Runtime> as ActorsWeightInfo>::task_stake(),
        effect,
      )
    } else {
      effect()
    }
  }

  fn unstake(who: &AccountId, asset: AssetKind, shares: Balance) -> Result<(), TaskFailure> {
    let effect = || -> Result<(), TaskFailure> {
      let _ = crate::Staking::unstake(
        RuntimeOrigin::signed(who.clone()).into(),
        Self::staking_asset_id(asset),
        shares,
      )
      .map_err(TaskFailure::permanent)?;
      Ok(())
    };
    if is_active_user_actor(who) {
      with_user_action_fee_capacity(
        &ExecutionContext::new(who, ActorType::User),
        <crate::weights::pallet_deos_actors::SubstrateWeight<Runtime> as ActorsWeightInfo>::task_unstake(),
        effect,
      )
    } else {
      effect()
    }
  }

  fn share_balance(who: &AccountId, asset: AssetKind) -> Balance {
    crate::Staking::effective_share_balance_for_queries(Self::staking_asset_id(asset), who)
      .unwrap_or_default()
  }

  fn share_asset(asset: AssetKind) -> Option<AssetKind> {
    crate::Staking::staked_asset_id_for_queries(Self::staking_asset_id(asset)).map(AssetKind::Local)
  }
}

pub struct DeosFundingAuthority;

impl FundingAuthority<AccountId> for DeosFundingAuthority {
  fn permits(
    _: pallet_deos_actors::ActorId,
    _: &AccountId,
    _: Option<&AccountId>,
    _: Option<&pallet_deos_actors::FundingProvenance>,
  ) -> bool {
    // The reference launch line has no source/actor authorization entries.
    // Downstream runtimes must add explicit pairs rather than inheriting trust
    // from an account-shaped signed, internal-protocol, or XCM identity.
    false
  }
}

pub struct DeosSovereignAccountDeriver;

impl pallet_deos_actors::SovereignAccountDeriver<AccountId> for DeosSovereignAccountDeriver {
  fn user(pallet_id: PalletId, owner: &AccountId, owner_slot: u8) -> AccountId {
    AccountId::new(polkadot_sdk::sp_io::hashing::blake2_256(
      &(pallet_id, b"user", owner, owner_slot).encode(),
    ))
  }

  fn system(pallet_id: PalletId, actor_id: pallet_deos_actors::ActorId) -> AccountId {
    AccountId::new(polkadot_sdk::sp_io::hashing::blake2_256(
      &(pallet_id, b"system", actor_id).encode(),
    ))
  }
}

/// Derived sovereign accounts must never collide with host-reserved identities.
///
/// The reference runtime marks the Fee Sink and the reserved deterministic System Actors custody
/// accounts as reserved so a hashed sovereign derivation can never alias them.
pub struct DeosSovereignAccountPolicy;

impl pallet_deos_actors::adapters::SovereignAccountPolicy<AccountId>
  for DeosSovereignAccountPolicy
{
  fn is_reserved(account: &AccountId) -> bool {
    // The deterministic genesis System Actors custody accounts (including the Fee Sink) are
    // host-reserved; a hashed sovereign derivation can never alias them.
    account == &crate::configs::governance_config::governance_vote_power_custody_account()
      || (primitives::ecosystem::actor_ids::BURN_ACTOR_ID
        ..=primitives::ecosystem::actor_ids::NATIVE_STAKING_LIQUIDITY_ACTOR_ID)
        .any(|id| {
          account == &pallet_deos_actors::Pallet::<Runtime>::sovereign_account_id_system(id)
        })
  }
}

pub struct TmctolObservationProvider;

impl pallet_deos_actors::ObservationProvider<primitives::OracleFeedId, crate::BlockNumber>
  for TmctolObservationProvider
{
  fn current(feed: &primitives::OracleFeedId) -> pallet_deos_actors::CanonicalObservationState {
    let Some(config) = pallet_oracle::Feeds::<Runtime>::get(*feed) else {
      return pallet_deos_actors::CanonicalObservationState::Unavailable;
    };
    if config.lifecycle == pallet_oracle::FeedLifecycle::Deactivated {
      return pallet_deos_actors::CanonicalObservationState::Unavailable;
    }
    match pallet_oracle::Observations::<Runtime>::get(*feed) {
      Some(observation) => pallet_deos_actors::CanonicalObservationState::Available {
        value: observation.value,
        revision: observation.revision,
      },
      None => pallet_deos_actors::CanonicalObservationState::Uninitialized,
    }
  }

  fn observe(
    feed: &primitives::OracleFeedId,
    _now: crate::BlockNumber,
    max_age_blocks: u32,
  ) -> pallet_deos_actors::ScalarObservationState<crate::BlockNumber> {
    match crate::Oracle::observation_state(*feed, max_age_blocks) {
      Ok(pallet_oracle::ObservationState::Fresh(observation)) => {
        pallet_deos_actors::ScalarObservationState::Fresh {
          value: observation.value,
          observed_at: observation.updated_at,
        }
      }
      Ok(pallet_oracle::ObservationState::Uninitialized) => {
        pallet_deos_actors::ScalarObservationState::Uninitialized
      }
      Ok(pallet_oracle::ObservationState::Stale(_)) => {
        pallet_deos_actors::ScalarObservationState::Stale
      }
      Ok(pallet_oracle::ObservationState::Unavailable) | Err(_) => {
        pallet_deos_actors::ScalarObservationState::Unavailable
      }
    }
  }
}

pub struct DeosActorPrepassContext;

impl ActorPrepassContext for DeosActorPrepassContext {
  fn context_ready() -> bool {
    // SDK-bound adapter: Timestamp49 sets this private bool on update and takes it at finalize.
    // Derive its key from public metadata; never duplicate a private hashed storage layout.
    let updated = Timestamp::storage_info()
      .into_iter()
      .find(|item| item.storage_name == b"DidUpdate");
    let Some(updated) = updated.filter(|item| {
      item.max_values == Some(1) && item.max_size == Some(1) && item.prefix.len() == 32
    }) else {
      return false;
    };
    let mut value = [0u8; 1];
    let current_timestamp =
      polkadot_sdk::sp_io::storage::read(&updated.prefix, &mut value, 0) == Some(1) && value == [1];
    current_timestamp
      && polkadot_sdk::cumulus_pallet_parachain_system::ValidationData::<Runtime>::exists()
  }
}

impl pallet_deos_actors::Config for Runtime {
  type PalletId = ActorsPalletId;
  type SystemOrigin = EnsureRoot<AccountId>;
  type AssetId = AssetKind;
  type FeeNativeAssetId = ActorFeeNativeAssetId;
  type Balance = Balance;
  type AssetOps = TmctolAssetOps;
  #[cfg(not(feature = "benchmark-authority-scaffolding"))]
  type AdmissionCertificateAuthority = RuntimeAdmissionCertificateAuthority;
  #[cfg(feature = "benchmark-authority-scaffolding")]
  type AdmissionCertificateAuthority = BenchmarkAdmissionCertificateAuthority;
  type StepControlWeight = RuntimeStepControlWeight;
  type PipelineControlWeight = ();
  type TaskEffectWeight = TmctolTaskEffectWeight;
  type ObservationFeedId = primitives::OracleFeedId;
  type ObservationProvider = TmctolObservationProvider;
  type FundingAuthority = DeosFundingAuthority;
  type SovereignAccountDeriver = DeosSovereignAccountDeriver;
  type SovereignAccountPolicy = DeosSovereignAccountPolicy;
  type DexOps = TmctolDexOps;
  type StakingOps = TmctolStakingOps;
  type LiquidityOps = TmctolLiquidityOps;
  type Time = Timestamp;
  type CadenceTickMillis = ActorCadenceTickMillis;
  type ActorCreationFee = ActorCreationFee;
  type RuntimeHoldReason = RuntimeHoldReason;
  type StateHoldCurrency = Balances;
  type ActorStateHoldBase = ActorStateHoldBase;
  type ActorStateHoldPerByte = ActorStateHoldPerByte;
  type FeeSink = ActorFeeRecipient;
  type FeeCollector = TmctolFeeCollector;
  type FinancialWaitBacking = ();
  type DeclarativeLifecycleGate = ();
  type GenesisSystemActors = TmctolGenesisSystemActors;
  type SystemActorContractValidator = DeosSystemActorContractValidator;
  type GlobalBreakerOrigin = EnsureRoot<AccountId>;
  type MaxActiveActors = ActorMaxActiveActors;
  type MaxActorIdentities = ActorMaxActiveActors;
  type MaxSystemSovereigns = ActorMaxActiveActors;
  type MaxPreconditionClauses = ActorMaxPreconditionClauses;
  type MaxPredicatesPerClause = ActorMaxPredicatesPerClause;
  type MaxPredicatesPerStep = ActorMaxPredicatesPerStep;
  type MaxConsecutiveFailures = ActorMaxConsecutiveFailures;
  type MaxRetryAttempts = ActorMaxRetryAttempts;
  type MaxAutoCloseNonceHorizon = ActorMaxAutoCloseNonceHorizon;
  type TargetBlockTime = ActorTargetBlockTime;
  type MaxExecutionDelayBlocks = ActorMaxExecutionDelayBlocks;
  type MaxTemporalDelayTicks = ActorMaxTemporalDelayTicks;
  type MaxExecutionsPerBlock = ActorMaxExecutionsPerBlock;
  type MaxQueueLength = ActorMaxQueueLength;
  type QueuePageSize = ActorQueuePageSize;
  type WakeupPageSize = ActorWakeupPageSize;
  type MaxQueueEntriesScannedPerBlock = ActorMaxQueueEntriesScannedPerBlock;
  type WakeupWeightLimit = ActorWakeupWeightLimit;
  type MaxWakeupsPerBlock = ActorMaxWakeupsPerBlock;
  type MaxFundingTrackedAssets = ActorMaxFundingTrackedAssets;
  type MaxIdleStarvationBlocks = ActorMaxIdleStarvationBlocks;
  type ActorOnIdleReserve = ActorOnIdleReserve;
  type MaxOwnerSlots = ActorMaxOwnerSlots;
  type MaxContractSteps = ActorMaxContractSteps;
  type MaxParkedBalanceWatches = ActorMaxParkedBalanceWatches;
  // Preparation bounds only; present policies remain unavailable before owner qualification.
  type MaxBehaviorClauses = ConstU32<4>;
  type MaxBehaviorAtomsPerClause = ConstU32<4>;
  type MaxSweepBatch = ActorMaxSweepBatch;
  type MaxWhitelistSize = ActorMaxWhitelistSize;
  type MinUserBalance = ActorMinUserBalanceGuard;
  type MinWindowLength = ActorMinWindowLength;
  type WeightInfo = crate::weights::pallet_deos_actors::SubstrateWeight<Runtime>;
  type BlockResourceBudget = crate::configs::BlockResourceBudgetValue;
  type PrepassContext = DeosActorPrepassContext;
  type WeightToFee = crate::WeightToFee;
  // Runtime binds task upper bounds so fee admission stays chain-specific and auditable
  #[cfg(feature = "runtime-benchmarks")]
  type BenchmarkHelper = RuntimeActorsBenchmarkHelper;
}

#[cfg(feature = "runtime-benchmarks")]
pub struct RuntimeActorsBenchmarkHelper;

#[cfg(feature = "runtime-benchmarks")]
impl RuntimeActorsBenchmarkHelper {
  fn prepare_max_encoded_asset_accounts(owner: &AccountId, assets: &[AssetKind]) -> DispatchResult {
    let depositor: AccountId =
      polkadot_sdk::frame_benchmarking::account("predicate_depositor", 0, 0);
    assert_ne!(&depositor, owner);
    let deposit = <Runtime as pallet_assets::Config>::AssetAccountDeposit::get();
    let funding = deposit
      .checked_mul(assets.len() as Balance)
      .and_then(|amount| amount.checked_add(EXISTENTIAL_DEPOSIT))
      .ok_or(DispatchError::Other("BenchmarkPredicateDepositOverflow"))?;
    let _ = <Balances as Currency<AccountId>>::deposit_creating(&depositor, funding);
    for asset in assets {
      if let AssetKind::Local(id) = asset {
        crate::Assets::touch_other(
          RuntimeOrigin::signed(depositor.clone()),
          *id,
          polkadot_sdk::sp_runtime::MultiAddress::Id(owner.clone()),
        )?;
      }
    }
    Self::check_max_encoded_asset_accounts(owner, assets)
  }

  fn check_max_encoded_asset_accounts(owner: &AccountId, assets: &[AssetKind]) -> DispatchResult {
    use codec::MaxEncodedLen;
    for asset in assets {
      if let AssetKind::Local(id) = asset {
        let details = pallet_assets::Asset::<Runtime>::get(id)
          .ok_or(DispatchError::Other("BenchmarkPredicateAssetMissing"))?;
        let account = pallet_assets::Account::<Runtime>::get(id, owner)
          .ok_or(DispatchError::Other("BenchmarkPredicateAccountMissing"))?;
        assert_eq!(
          details.encoded_size(),
          pallet_assets::AssetDetails::<Balance, AccountId, Balance>::max_encoded_len()
        );
        assert_eq!(
          account.encoded_size(),
          pallet_assets::AssetAccount::<Balance, Balance, (), AccountId>::max_encoded_len()
        );
      }
    }
    Ok(())
  }

  fn ensure_local_asset(asset_id: u32, owner: &AccountId) -> Result<(), DispatchError> {
    if !<pallet_assets::Pallet<Runtime> as FungiblesInspect<AccountId>>::asset_exists(asset_id) {
      pallet_assets::Pallet::<Runtime>::force_create(
        RuntimeOrigin::root(),
        asset_id,
        polkadot_sdk::sp_runtime::MultiAddress::Id(owner.clone()),
        true,
        1,
      )?;
    }
    Ok(())
  }

  /// Adds a thin direct pool for a non-Native pair so Router quotes both the direct XYK candidate
  /// and the Native-anchored path. Liquidity stays three orders below the Native pools, so the
  /// multi-hop route still wins execution while the extra candidate is still enumerated, which is
  /// the worst case for route selection.
  fn ensure_thin_direct_pool(
    owner: &AccountId,
    asset_a: AssetKind,
    asset_b: AssetKind,
    liquidity: Balance,
  ) -> Result<(), DispatchError> {
    crate::DeosRouter::create_pool(RuntimeOrigin::signed(owner.clone()), asset_a, asset_b)
      .map_err(|_| DispatchError::Other("CreateDirectPoolForBenchmarkFailed"))?;
    let pool_account =
      <Runtime as pallet_asset_conversion::Config>::PoolLocator::pool_address(&asset_a, &asset_b)
        .map_err(|_| DispatchError::Other("DirectPoolAddressUnavailable"))?;
    let _ = <Balances as Currency<AccountId>>::deposit_creating(&pool_account, EXISTENTIAL_DEPOSIT);
    let pool_id =
      <Runtime as pallet_asset_conversion::Config>::PoolLocator::pool_id(&asset_a, &asset_b)
        .map_err(|_| DispatchError::Other("DirectPoolIdUnavailable"))?;
    let pool_info = pallet_asset_conversion::Pools::<Runtime>::get(pool_id)
      .ok_or(DispatchError::Other("DirectPoolNotCreated"))?;
    if <pallet_assets::Pallet<Runtime> as polkadot_sdk::frame_support::traits::AccountTouch<
      u32,
      AccountId,
    >>::should_touch(pool_info.lp_token, owner)
      && <pallet_assets::Pallet<Runtime> as polkadot_sdk::frame_support::traits::AccountTouch<
        u32,
        AccountId,
      >>::touch(pool_info.lp_token, owner, owner)
      .is_err()
    {
      return Err(DispatchError::Other("TouchDirectLpAccountFailed"));
    }
    AssetConversion::add_liquidity(
      RuntimeOrigin::signed(owner.clone()),
      alloc::boxed::Box::new(asset_a),
      alloc::boxed::Box::new(asset_b),
      liquidity,
      liquidity,
      0,
      0,
      owner.clone(),
    )
    .map_err(|_| DispatchError::Other("AddDirectPoolLiquidityFailed"))?;
    Ok(())
  }

  /// Registers a TMC curve on the swap target so Router enumerates its third candidate family
  /// alongside direct XYK and the Native-anchored path. The curve is priced so minting loses to
  /// XYK, which keeps the multi-hop route executing while every candidate is still quoted.
  fn ensure_losing_tmc_curve(
    token_asset: AssetKind,
    collateral_asset: AssetKind,
  ) -> Result<(), DispatchError> {
    if pallet_tmc::Pallet::<Runtime>::has_curve(token_asset) {
      return Ok(());
    }
    pallet_tmc::Pallet::<Runtime>::create_curve(
      RuntimeOrigin::root(),
      token_asset,
      collateral_asset,
      ecosystem::params::PRECISION,
      0,
    )
  }

  /// Publishes the Router pool reference a System swap consults, so `ensure_system_reference_price`
  /// measures its full Oracle-plus-reserves read path instead of missing early. Both benchmark
  /// pools carry equal liquidity, so the pair prices 1:1 at `PRECISION` and a two-leg fee of about
  /// one percent stays well inside `MAX_SYSTEM_PRICE_DEVIATION`.
  fn publish_system_reference_price(
    asset_in: AssetKind,
    asset_out: AssetKind,
  ) -> Result<(), DispatchError> {
    let producer = crate::DeosRouter::account_id();
    crate::configs::oracle_config::ensure_deos_router_pool_feeds(asset_in, asset_out)?;
    let feed = crate::configs::oracle_config::deos_router_pool_feed(asset_in, asset_out);
    crate::Oracle::publish(
      RuntimeOrigin::signed(producer),
      feed,
      ecosystem::params::PRECISION,
    )?;
    Ok(())
  }
}

#[cfg(feature = "runtime-benchmarks")]
impl pallet_deos_actors::BenchmarkHelper<AccountId, AssetKind, Balance, primitives::OracleFeedId>
  for RuntimeActorsBenchmarkHelper
{
  fn setup_close_currency_peer(owner: &AccountId) -> Result<bool, DispatchError> {
    use polkadot_sdk::frame_support::traits::fungible::InspectHold;
    let actor_reason = RuntimeHoldReason::Actors(pallet_deos_actors::HoldReason::ActorState);
    assert_eq!(Balances::balance_on_hold(&actor_reason, owner), 0);
    crate::Preimage::note_preimage(RuntimeOrigin::signed(owner.clone()), alloc::vec![0xa5; 64])
      .map_err(|error| error.error)?;
    Self::assert_close_currency_peer(owner)?;
    Ok(true)
  }

  fn assert_close_currency_peer(owner: &AccountId) -> DispatchResult {
    use polkadot_sdk::frame_support::traits::fungible::InspectHold;
    use polkadot_sdk::sp_runtime::traits::Hash;
    let bytes = alloc::vec![0xa5; 64];
    let hash = <Runtime as polkadot_sdk::frame_system::Config>::Hashing::hash(&bytes);
    let reason = RuntimeHoldReason::Preimage(pallet_preimage::HoldReason::Preimage);
    let amount = crate::configs::preimage_config::PreimageBaseDeposit::get()
      + crate::configs::preimage_config::PreimageByteDeposit::get() * 64;
    assert!(amount > 0);
    assert_eq!(Balances::balance_on_hold(&reason, owner), amount);
    assert_eq!(
      pallet_preimage::PreimageFor::<Runtime>::get((hash, 64))
        .ok_or(DispatchError::Other("BenchmarkClosePreimageMissing"))?
        .to_vec(),
      bytes
    );
    match pallet_preimage::RequestStatusFor::<Runtime>::get(hash)
      .ok_or(DispatchError::Other("BenchmarkClosePreimageStatusMissing"))?
    {
      pallet_preimage::RequestStatus::Unrequested {
        ticket: (depositor, _),
        len,
      } => {
        assert_eq!(&depositor, owner);
        assert_eq!(len, 64);
      }
      _ => return Err(DispatchError::Other("BenchmarkClosePreimageDepositChanged")),
    }
    let holds = pallet_balances::Holds::<Runtime>::get(owner);
    assert_eq!(holds[0].id, reason);
    let actor_reason = RuntimeHoldReason::Actors(pallet_deos_actors::HoldReason::ActorState);
    let actor_amount = Balances::balance_on_hold(&actor_reason, owner);
    if actor_amount == 0 {
      assert_eq!(holds.len(), 1);
    } else {
      assert_eq!(holds.len(), 2);
      assert_eq!(holds[1].id, actor_reason);
      assert_eq!(holds[1].amount, actor_amount);
    }
    Ok(())
  }

  fn setup_add_liquidity(
    owner: &AccountId,
  ) -> Result<(AssetKind, AssetKind, Balance, Balance), DispatchError> {
    let lp_namespace_start = primitives::assets::TYPE_LP | 1;
    let current_next_lp = pallet_asset_conversion::NextPoolAssetId::<Runtime>::get().unwrap_or(0);
    if current_next_lp < lp_namespace_start {
      pallet_asset_conversion::NextPoolAssetId::<Runtime>::put(lp_namespace_start);
    }
    let local_asset_id = 300_000;
    let asset_a = AssetKind::Native;
    let asset_b = AssetKind::Local(local_asset_id);
    Self::ensure_local_asset(local_asset_id, owner)?;
    let amount: Balance = 1_000_000_000_000;
    let _ = <Balances as Currency<AccountId>>::deposit_creating(owner, amount.saturating_mul(2));
    <pallet_assets::Pallet<Runtime> as FungiblesMutate<AccountId>>::mint_into(
      local_asset_id,
      owner,
      amount.saturating_add(1),
    )?;
    let pool_id =
      <Runtime as pallet_asset_conversion::Config>::PoolLocator::pool_id(&asset_a, &asset_b)
        .map_err(|_| DispatchError::Other("PoolIdUnavailable"))?;
    if pallet_asset_conversion::Pools::<Runtime>::contains_key(pool_id) {
      return Err(DispatchError::Other("AddLiquidityPoolAlreadyExists"));
    }
    Ok((asset_a, asset_b, amount, amount))
  }

  fn setup_add_liquidity_deposit_accounts(
    owner: &AccountId,
  ) -> Result<Option<(AssetKind, AssetKind, Balance, Balance)>, DispatchError> {
    let lp_namespace_start = primitives::assets::TYPE_LP | 1;
    let current_next_lp = pallet_asset_conversion::NextPoolAssetId::<Runtime>::get().unwrap_or(0);
    if current_next_lp < lp_namespace_start {
      pallet_asset_conversion::NextPoolAssetId::<Runtime>::put(lp_namespace_start);
    }
    let assets = [300_101, 300_102];
    let amount = Balance::MAX / 4;
    for asset in assets {
      crate::Assets::force_create(
        RuntimeOrigin::root(),
        asset,
        polkadot_sdk::sp_runtime::MultiAddress::Id(owner.clone()),
        false,
        1,
      )?;
      <pallet_assets::Pallet<Runtime> as FungiblesMutate<AccountId>>::mint_into(
        asset,
        owner,
        amount + 1,
      )?;
    }
    let asset_a = AssetKind::Local(assets[0]);
    let asset_b = AssetKind::Local(assets[1]);
    let pool_id =
      <Runtime as pallet_asset_conversion::Config>::PoolLocator::pool_id(&asset_a, &asset_b)
        .map_err(|_| DispatchError::Other("PoolIdUnavailable"))?;
    if pallet_asset_conversion::Pools::<Runtime>::contains_key(pool_id) {
      return Err(DispatchError::Other("AddLiquidityPoolAlreadyExists"));
    }
    Ok(Some((asset_a, asset_b, amount, amount)))
  }

  fn setup_system_add_liquidity_deposits(
    owner: &AccountId,
    anchor_backed: bool,
  ) -> Result<Option<(AssetKind, AssetKind, Balance, Balance, AssetKind, Balance)>, DispatchError>
  {
    let deposit = <Runtime as pallet_assets::Config>::AssetAccountDeposit::get();
    let funding = 3 * deposit
      + if anchor_backed {
        EXISTENTIAL_DEPOSIT
      } else {
        0
      };
    let _ = <Balances as Currency<AccountId>>::deposit_creating(owner, funding);
    assert_eq!(Balances::free_balance(owner), funding);
    let Some((asset_a, asset_b, amount_a, amount_b)) =
      Self::setup_add_liquidity_deposit_accounts(owner)?
    else {
      return Ok(None);
    };
    let lp = pallet_asset_conversion::NextPoolAssetId::<Runtime>::get()
      .ok_or(DispatchError::Other("LpAssetUnavailable"))?;
    let expected_lp =
      amount_a - <Runtime as pallet_asset_conversion::Config>::MintMinLiquidity::get();
    Ok(Some((
      asset_a,
      asset_b,
      amount_a,
      amount_b,
      AssetKind::Local(lp),
      expected_lp,
    )))
  }

  fn setup_system_add_liquidity_existing_pool(
    owner: &AccountId,
  ) -> Result<Option<(AssetKind, AssetKind, Balance, Balance, AssetKind, Balance)>, DispatchError>
  {
    let lp_namespace_start = primitives::assets::TYPE_LP | 1;
    if pallet_asset_conversion::NextPoolAssetId::<Runtime>::get().unwrap_or(0) < lp_namespace_start
    {
      pallet_asset_conversion::NextPoolAssetId::<Runtime>::put(lp_namespace_start);
    }
    let provider: AccountId =
      polkadot_sdk::frame_benchmarking::account("system-liquidity-provider", 0, 0);
    let _ =
      <Balances as Currency<AccountId>>::deposit_creating(&provider, EXISTENTIAL_DEPOSIT * 100);
    let assets = [300_103, 300_104];
    let amount: Balance = 1_000_000;
    for asset in assets {
      Self::ensure_local_asset(asset, &provider)?;
      <pallet_assets::Pallet<Runtime> as FungiblesMutate<AccountId>>::mint_into(
        asset,
        &provider,
        amount + 1,
      )?;
      <pallet_assets::Pallet<Runtime> as FungiblesMutate<AccountId>>::mint_into(
        asset,
        owner,
        amount + 1,
      )?;
    }
    let asset_a = AssetKind::Local(assets[0]);
    let asset_b = AssetKind::Local(assets[1]);
    crate::DeosRouter::create_pool(RuntimeOrigin::signed(provider.clone()), asset_a, asset_b)?;
    AssetConversion::add_liquidity(
      RuntimeOrigin::signed(provider.clone()),
      alloc::boxed::Box::new(asset_a),
      alloc::boxed::Box::new(asset_b),
      amount,
      amount,
      0,
      0,
      provider.clone(),
    )?;
    let pool_id =
      <Runtime as pallet_asset_conversion::Config>::PoolLocator::pool_id(&asset_a, &asset_b)
        .map_err(|_| DispatchError::Other("PoolIdUnavailable"))?;
    let lp = pallet_asset_conversion::Pools::<Runtime>::get(pool_id)
      .ok_or(DispatchError::Other("PoolNotCreated"))?
      .lp_token;
    crate::Assets::touch_other(
      RuntimeOrigin::signed(provider),
      lp,
      polkadot_sdk::sp_runtime::MultiAddress::Id(owner.clone()),
    )?;
    assert_eq!(Balances::free_balance(owner), 0);
    assert_eq!(Balances::reserved_balance(owner), 0);
    Ok(Some((
      asset_a,
      asset_b,
      amount,
      amount,
      AssetKind::Local(lp),
      amount,
    )))
  }

  fn setup_donate_liquidity(
    owner: &AccountId,
  ) -> Result<(AssetKind, AssetKind, Balance, Balance, Balance), DispatchError> {
    let asset_id = <Runtime as pallet_staking::Config>::NativeStakingAssetId::get();
    Self::ensure_local_asset(asset_id, owner)?;
    let liquidity: Balance = 1_000_000_000;
    let _ = <Balances as Currency<AccountId>>::deposit_creating(
      owner,
      EXISTENTIAL_DEPOSIT.saturating_mul(100),
    );
    <pallet_assets::Pallet<Runtime> as FungiblesMutate<AccountId>>::mint_into(
      asset_id,
      owner,
      liquidity.saturating_mul(3),
    )?;
    if !pallet_staking::Pools::<Runtime>::contains_key(asset_id) {
      crate::Staking::register_staking_asset(RuntimeOrigin::root(), asset_id)?;
    }
    crate::Staking::stake(RuntimeOrigin::signed(owner.clone()), asset_id, liquidity)?;
    let staked_asset_id = crate::Staking::staked_asset_id(asset_id)
      .ok_or(DispatchError::Other("StakedAssetUnavailable"))?;
    let asset_a = AssetKind::Local(asset_id);
    let asset_b = AssetKind::Local(staked_asset_id);
    crate::DeosRouter::create_pool(RuntimeOrigin::signed(owner.clone()), asset_a, asset_b)?;
    let pool_id =
      <Runtime as pallet_asset_conversion::Config>::PoolLocator::pool_id(&asset_a, &asset_b)
        .map_err(|_| DispatchError::Other("PoolIdUnavailable"))?;
    let pool_info = pallet_asset_conversion::Pools::<Runtime>::get(pool_id)
      .ok_or(DispatchError::Other("PoolNotCreated"))?;
    if <pallet_assets::Pallet<Runtime> as polkadot_sdk::frame_support::traits::AccountTouch<
      u32,
      AccountId,
    >>::should_touch(pool_info.lp_token, owner)
    {
      <pallet_assets::Pallet<Runtime> as polkadot_sdk::frame_support::traits::AccountTouch<
        u32,
        AccountId,
      >>::touch(pool_info.lp_token, owner, owner)?;
    }
    AssetConversion::add_liquidity(
      RuntimeOrigin::signed(owner.clone()),
      alloc::boxed::Box::new(asset_a),
      alloc::boxed::Box::new(asset_b),
      liquidity / 2,
      liquidity / 2,
      0,
      0,
      owner.clone(),
    )?;
    // This fixture establishes equal reserves and 1:1 staking conversion. The reference
    // operation stakes half of the input and donates the other half plus the new receipts.
    let input = liquidity / 10;
    let pool = pallet_staking::Pools::<Runtime>::get(asset_id)
      .ok_or(DispatchError::Other("NativeStakingPoolUnavailable"))?;
    if pool.accounted_balance != pool.total_shares {
      return Err(DispatchError::Other(
        "BenchmarkDonationConversionNotOneToOne",
      ));
    }
    Ok((asset_a, asset_b, input, input / 2, input / 2))
  }

  fn setup_native_conversion_ingress(
    owner: &AccountId,
    refusal: bool,
  ) -> Result<
    Option<(
      AccountId,
      AccountId,
      AssetKind,
      pallet_deos_actors::ActorId,
      Balance,
      TaskFailure,
    )>,
    DispatchError,
  > {
    super::staking_config::prepare_benchmark_native_security_mode(
      pallet_staking::NativeSecurityMode::TrustedSet,
    );
    Self::setup_donate_liquidity(owner)?;
    let next_tick = crate::Timestamp::get()
      .checked_div(ActorCadenceTickMillis::get())
      .and_then(|tick| tick.checked_add(1))
      .ok_or(DispatchError::Other("BenchmarkClockOverflow"))?;
    if crate::Timestamp::get() > 0 {
      Self::finalize_scheduler_clock()?;
    }
    Self::advance_to_scheduler_tick(next_tick)?;
    TmctolGenesisSystemActors::activate_native_staking_liquidity_actor(1)?;
    let native_asset_id = <Runtime as pallet_staking::Config>::NativeStakingAssetId::get();
    let actor_id = ecosystem::actor_ids::NATIVE_STAKING_LIQUIDITY_ACTOR_ID;
    if crate::Actors::active_actor_state(actor_id).is_none() {
      return Err(DispatchError::Other("NativeStakingLiquidityActorNotActive"));
    }
    let sink_id = ecosystem::actor_ids::FEE_SINK_ACTORS_ID;
    let sink = crate::Actors::active_actor_state(sink_id)
      .ok_or(DispatchError::Other("BenchmarkFeeSinkNotActive"))?;
    polkadot_sdk::frame_support::ensure!(
      sink.contract.steps == TmctolGenesisSystemActors::build_fee_sink_contract_steps(),
      DispatchError::Other("BenchmarkFeeSinkPlanMismatch")
    );
    let source = crate::Actors::sovereign_account_id_system(sink_id);
    TmctolAssetOps::mint(
      &source,
      AssetKind::Native,
      EXISTENTIAL_DEPOSIT.saturating_mul(100),
    )
    .map_err(|failure| failure.error)?;
    let total = ecosystem::params::FEE_SINK_BUFFER_PCT.mul_floor(
      TmctolAssetOps::balance(&source, AssetKind::Native).saturating_sub(EXISTENTIAL_DEPOSIT),
    );
    polkadot_sdk::frame_support::ensure!(
      Perbill::from_percent(50).mul_floor(total) >= EXISTENTIAL_DEPOSIT,
      DispatchError::Other("BenchmarkFeeSinkAllocationTooSmall")
    );
    if refusal {
      let freezer = pallet_assets::Asset::<Runtime>::get(native_asset_id)
        .ok_or(DispatchError::Other("BenchmarkNativeAssetUnavailable"))?
        .freezer;
      crate::Assets::freeze_asset(RuntimeOrigin::signed(freezer), native_asset_id)?;
    }
    Ok(Some((
      crate::Staking::pool_account_for(native_asset_id),
      crate::Actors::sovereign_account_id_system(actor_id),
      AssetKind::Local(native_asset_id),
      actor_id,
      total,
      TaskFailure::permanent(pallet_assets::Error::<Runtime>::AssetNotLive),
    )))
  }

  fn setup_remove_liquidity(
    owner: &AccountId,
  ) -> Result<(AssetKind, AssetKind, AssetKind, Balance), DispatchError> {
    let pool_count = 2u32;
    let lp_namespace_start = primitives::assets::TYPE_LP | 1;
    let current_next_lp = pallet_asset_conversion::NextPoolAssetId::<Runtime>::get().unwrap_or(0);
    if current_next_lp < lp_namespace_start {
      pallet_asset_conversion::NextPoolAssetId::<Runtime>::put(lp_namespace_start);
    }
    let liquidity = 1_000_000_000_000u128;
    let native_seed = liquidity.saturating_mul(pool_count.saturating_add(1) as u128);
    let _ = <Balances as Currency<AccountId>>::deposit_creating(owner, native_seed);
    let mut target_lp: Option<(AssetKind, AssetKind, AssetKind, Balance)> = None;
    for i in 0..pool_count {
      let local_asset_id = 100_000u32.saturating_add(i);
      if Self::ensure_local_asset(local_asset_id, owner).is_err() {
        return Err(DispatchError::Other("EnsureLocalAssetFailed"));
      }
      if <pallet_assets::Pallet<Runtime> as FungiblesMutate<AccountId>>::mint_into(
        local_asset_id,
        owner,
        liquidity.saturating_add(1_000_000_000),
      )
      .is_err()
      {
        return Err(DispatchError::Other("MintLocalForBenchmarkFailed"));
      }
      let asset_a = AssetKind::Native;
      let asset_b = AssetKind::Local(local_asset_id);
      if crate::DeosRouter::create_pool(RuntimeOrigin::signed(owner.clone()), asset_a, asset_b)
        .is_err()
      {
        return Err(DispatchError::Other("CreatePoolForBenchmarkFailed"));
      }
      let pool_account =
        <Runtime as pallet_asset_conversion::Config>::PoolLocator::pool_address(&asset_a, &asset_b)
          .map_err(|_| DispatchError::Other("PoolAddressUnavailable"))?;
      let _ =
        <Balances as Currency<AccountId>>::deposit_creating(&pool_account, EXISTENTIAL_DEPOSIT);
      let pool_id =
        <Runtime as pallet_asset_conversion::Config>::PoolLocator::pool_id(&asset_a, &asset_b)
          .map_err(|_| DispatchError::Other("PoolIdUnavailable"))?;
      let pool_info = pallet_asset_conversion::Pools::<Runtime>::get(pool_id)
        .ok_or(DispatchError::Other("PoolNotCreated"))?;
      if <pallet_assets::Pallet<Runtime> as polkadot_sdk::frame_support::traits::AccountTouch<
        u32,
        AccountId,
      >>::should_touch(pool_info.lp_token, owner)
        && <pallet_assets::Pallet<Runtime> as polkadot_sdk::frame_support::traits::AccountTouch<
          u32,
          AccountId,
        >>::touch(pool_info.lp_token, owner, owner)
        .is_err()
      {
        return Err(DispatchError::Other("TouchLpAccountForBenchmarkFailed"));
      }
      if AssetConversion::add_liquidity(
        RuntimeOrigin::signed(owner.clone()),
        alloc::boxed::Box::new(asset_a),
        alloc::boxed::Box::new(asset_b),
        liquidity,
        liquidity,
        0,
        0,
        owner.clone(),
      )
      .is_err()
      {
        return Err(DispatchError::Other("AddLiquidityForBenchmarkFailed"));
      }
      if i.saturating_add(1) == pool_count {
        let lp_amount = <pallet_assets::Pallet<Runtime> as FungiblesInspect<AccountId>>::balance(
          pool_info.lp_token,
          owner,
        );
        let min_native_reserve = <Balances as NativeInspect<AccountId>>::minimum_balance();
        let benchmark_lp_amount = lp_amount.saturating_sub(min_native_reserve);
        if benchmark_lp_amount == 0 {
          return Err(DispatchError::Other("LpAmountTooSmallForBenchmark"));
        }
        target_lp = Some((
          AssetKind::Local(pool_info.lp_token),
          asset_a,
          asset_b,
          benchmark_lp_amount,
        ));
      }
    }
    target_lp.ok_or(DispatchError::Other("TargetLpMissing"))
  }

  fn setup_remove_liquidity_consumer_outputs(
    owner: &AccountId,
  ) -> Result<Option<(AssetKind, AssetKind, AssetKind, Balance)>, DispatchError> {
    let provider: AccountId =
      polkadot_sdk::frame_benchmarking::account("remove-liquidity-provider", 0, 0);
    assert_ne!(&provider, owner);
    let output_ids = [300_301, 300_302];
    let pair = (
      AssetKind::Local(output_ids[0]),
      AssetKind::Local(output_ids[1]),
    );
    let liquidity = 3_000_000_000_000u128;
    let lp_amount = 1_000_000;
    let lp_namespace_start = primitives::assets::TYPE_LP | 1;
    if pallet_asset_conversion::NextPoolAssetId::<Runtime>::get().unwrap_or(0) < lp_namespace_start
    {
      pallet_asset_conversion::NextPoolAssetId::<Runtime>::put(lp_namespace_start);
    }
    <Balances as NativeMutate<AccountId>>::mint_into(&provider, liquidity)?;
    for asset_id in output_ids {
      crate::Assets::force_create(
        RuntimeOrigin::root(),
        asset_id,
        provider.clone().into(),
        false,
        1,
      )?;
      <pallet_assets::Pallet<Runtime> as FungiblesMutate<AccountId>>::mint_into(
        asset_id,
        &provider,
        liquidity + 1,
      )?;
    }
    crate::DeosRouter::create_pool(RuntimeOrigin::signed(provider.clone()), pair.0, pair.1)?;
    let pool_account =
      <Runtime as pallet_asset_conversion::Config>::PoolLocator::pool_address(&pair.0, &pair.1)
        .map_err(|_| DispatchError::Other("PoolAddressUnavailable"))?;
    <Balances as NativeMutate<AccountId>>::mint_into(&pool_account, EXISTENTIAL_DEPOSIT)?;
    let pool_id =
      <Runtime as pallet_asset_conversion::Config>::PoolLocator::pool_id(&pair.0, &pair.1)
        .map_err(|_| DispatchError::Other("PoolIdUnavailable"))?;
    let lp_id = pallet_asset_conversion::Pools::<Runtime>::get(pool_id)
      .ok_or(DispatchError::Other("PoolNotCreated"))?
      .lp_token;
    if <pallet_assets::Pallet<Runtime> as polkadot_sdk::frame_support::traits::AccountTouch<
      u32,
      AccountId,
    >>::should_touch(lp_id, &provider)
    {
      <pallet_assets::Pallet<Runtime> as polkadot_sdk::frame_support::traits::AccountTouch<
        u32,
        AccountId,
      >>::touch(lp_id, &provider, &provider)?;
    }
    AssetConversion::add_liquidity(
      RuntimeOrigin::signed(provider.clone()),
      alloc::boxed::Box::new(pair.0),
      alloc::boxed::Box::new(pair.1),
      liquidity,
      liquidity,
      0,
      0,
      provider.clone(),
    )?;
    crate::Assets::touch_other(
      RuntimeOrigin::signed(provider.clone()),
      lp_id,
      owner.clone().into(),
    )?;
    crate::Assets::transfer(
      RuntimeOrigin::signed(provider),
      lp_id,
      owner.clone().into(),
      lp_amount + 1,
    )?;
    if output_ids
      .iter()
      .any(|asset| crate::Assets::balance(*asset, owner) != 0)
      || crate::System::account(owner).consumers != 0
    {
      return Err(DispatchError::Other("RemoveLiquidityOutputAccountRetained"));
    }
    Ok(Some((AssetKind::Local(lp_id), pair.0, pair.1, lp_amount)))
  }

  fn setup_stake(owner: &AccountId) -> Result<(AssetKind, Balance), DispatchError> {
    let asset_id = 200_000;
    let amount: Balance = 1_000_000;
    Self::ensure_local_asset(asset_id, owner)?;
    <pallet_assets::Pallet<Runtime> as FungiblesMutate<AccountId>>::mint_into(
      asset_id,
      owner,
      amount.saturating_add(1),
    )?;
    crate::Staking::register_staking_asset(RuntimeOrigin::root(), asset_id)?;
    Ok((AssetKind::Local(asset_id), amount))
  }

  fn setup_unstake(owner: &AccountId) -> Result<(AssetKind, Balance), DispatchError> {
    let (asset, amount) = Self::setup_stake(owner)?;
    <TmctolStakingOps as pallet_deos_actors::adapters::StakingOps<AccountId, AssetKind, Balance>>::stake(
      owner, asset, amount,
    )
    .map_err(|failure| failure.error)?;
    let shares = <TmctolStakingOps as pallet_deos_actors::adapters::StakingOps<
      AccountId,
      AssetKind,
      Balance,
    >>::share_balance(owner, asset);
    if shares == 0 {
      return Err(DispatchError::Other("UnstakeSharesMissing"));
    }
    Ok((asset, shares))
  }

  fn setup_stake_consumer_receipt(
    owner: &AccountId,
  ) -> Result<Option<(AssetKind, Balance)>, DispatchError> {
    let asset_id = 200_101;
    let amount = Balance::MAX / 4;
    Self::ensure_local_asset(asset_id, owner)?;
    <pallet_assets::Pallet<Runtime> as FungiblesMutate<AccountId>>::mint_into(
      asset_id,
      owner,
      amount + 1,
    )?;
    crate::Staking::register_staking_asset(RuntimeOrigin::root(), asset_id)?;
    let receipt = crate::Staking::staked_asset_id_for_queries(asset_id)
      .ok_or(DispatchError::Other("StakingReceiptMissing"))?;
    let details = pallet_assets::Asset::<Runtime>::get(receipt)
      .ok_or(DispatchError::Other("StakingReceiptMissing"))?;
    crate::Assets::force_asset_status(
      RuntimeOrigin::root(),
      receipt,
      details.owner.into(),
      details.issuer.into(),
      details.admin.into(),
      details.freezer.into(),
      details.min_balance,
      false,
      false,
    )?;
    if crate::System::account(owner).consumers != 0 {
      return Err(DispatchError::Other("StakingConsumerAlreadyPresent"));
    }
    Ok(Some((AssetKind::Local(asset_id), amount)))
  }

  fn setup_unstake_consumer_output(
    owner: &AccountId,
  ) -> Result<Option<(AssetKind, Balance)>, DispatchError> {
    let asset_id = 200_102;
    let amount = Balance::MAX / 4;
    crate::Assets::force_create(
      RuntimeOrigin::root(),
      asset_id,
      polkadot_sdk::sp_runtime::MultiAddress::Id(owner.clone()),
      false,
      1,
    )?;
    <pallet_assets::Pallet<Runtime> as FungiblesMutate<AccountId>>::mint_into(
      asset_id,
      owner,
      amount + 1,
    )?;
    crate::Staking::register_staking_asset(RuntimeOrigin::root(), asset_id)?;
    let pool_account = crate::Staking::pool_account_for(asset_id);
    <Balances as NativeMutate<AccountId>>::mint_into(&pool_account, EXISTENTIAL_DEPOSIT)?;
    crate::Staking::stake(RuntimeOrigin::signed(owner.clone()), asset_id, amount)?;
    TmctolAssetOps::burn(owner, AssetKind::Local(asset_id), 1).map_err(|failure| failure.error)?;
    if crate::Assets::balance(asset_id, owner) != 0 || crate::System::account(owner).consumers != 0
    {
      return Err(DispatchError::Other("UnstakeOutputAccountRetained"));
    }
    Ok(Some((AssetKind::Local(asset_id), amount)))
  }

  fn liquidity_snapshot(
    who: &AccountId,
    asset_a: AssetKind,
    asset_b: AssetKind,
  ) -> Result<pallet_deos_actors::BenchmarkLiquiditySnapshot<AssetKind, Balance>, DispatchError> {
    let id = <Runtime as pallet_asset_conversion::Config>::PoolLocator::pool_id(&asset_a, &asset_b)
      .map_err(|_| DispatchError::Other("PoolIdUnavailable"))?;
    let pool = pallet_asset_conversion::Pools::<Runtime>::get(id)
      .map(|info| -> Result<_, DispatchError> {
        let lp_asset = AssetKind::Local(info.lp_token);
        Ok(pallet_deos_actors::BenchmarkLiquidityPool {
          lp_asset,
          lp_balance: TmctolAssetOps::total_balance(who, lp_asset),
          reserves: AssetConversion::get_reserves(asset_a, asset_b)?,
        })
      })
      .transpose()?;
    Ok(pallet_deos_actors::BenchmarkLiquiditySnapshot {
      input_balances: (
        TmctolAssetOps::total_balance(who, asset_a),
        TmctolAssetOps::total_balance(who, asset_b),
      ),
      native_free: Balances::free_balance(who),
      native_reserved: Balances::reserved_balance(who),
      pool,
    })
  }

  fn asset_account_exists(who: &AccountId, asset: AssetKind) -> Option<bool> {
    match asset {
      AssetKind::Local(id) => Some(pallet_assets::Account::<Runtime>::contains_key(id, who)),
      _ => None,
    }
  }

  fn set_asset_account_frozen(
    owner: &AccountId,
    who: &AccountId,
    asset: AssetKind,
    frozen: bool,
  ) -> DispatchResult {
    let AssetKind::Local(id) = asset else {
      return Err(DispatchError::Other("UnsupportedAccountFreezeAsset"));
    };
    let balance = crate::Assets::balance(id, who);
    let issuance =
      <pallet_assets::Pallet<Runtime> as FungiblesInspect<AccountId>>::total_issuance(id);
    polkadot_sdk::frame_support::storage::with_transaction(|| {
      let result = (|| -> DispatchResult {
        if frozen {
          crate::Assets::freeze(RuntimeOrigin::signed(owner.clone()), id, who.clone().into())?;
        } else {
          crate::Assets::thaw(RuntimeOrigin::signed(owner.clone()), id, who.clone().into())?;
        }
        if crate::Assets::balance(id, who) != balance
          || <pallet_assets::Pallet<Runtime> as FungiblesInspect<AccountId>>::total_issuance(id)
            != issuance
        {
          return Err(DispatchError::Other("AccountFreezeChangedCustody"));
        }
        if frozen && TmctolAssetOps::balance(who, asset) != 0 {
          return Err(DispatchError::Other("FrozenAssetStillSpendable"));
        }
        Ok(())
      })();
      match result {
        Ok(()) => polkadot_sdk::frame_support::storage::TransactionOutcome::Commit(Ok(())),
        Err(error) => {
          polkadot_sdk::frame_support::storage::TransactionOutcome::Rollback(Err(error))
        }
      }
    })
  }

  fn remove_empty_staking_receipt(owner: &AccountId, asset: AssetKind) -> DispatchResult {
    if !matches!(asset, AssetKind::Native | AssetKind::Local(_)) {
      return Err(DispatchError::Other("UnsupportedStakingReceiptAsset"));
    }
    let share_asset = || {
      <TmctolStakingOps as pallet_deos_actors::adapters::StakingOps<
        AccountId,
        AssetKind,
        Balance,
      >>::share_asset(asset)
    };
    let Some(AssetKind::Local(receipt)) = share_asset() else {
      return Err(DispatchError::Other("LiveStakingReceiptMissing"));
    };
    if <pallet_assets::Pallet<Runtime> as FungiblesInspect<AccountId>>::total_issuance(receipt) != 0
    {
      return Err(DispatchError::Other("StakingReceiptNotEmpty"));
    }
    polkadot_sdk::frame_support::storage::with_transaction(|| {
      let result = (|| -> DispatchResult {
        crate::Assets::start_destroy(RuntimeOrigin::root(), receipt)?;
        crate::Assets::finish_destroy(RuntimeOrigin::signed(owner.clone()), receipt)?;
        if share_asset().is_some() {
          return Err(DispatchError::Other("StakingReceiptMappingRemains"));
        }
        Ok(())
      })();
      match result {
        Ok(()) => polkadot_sdk::frame_support::storage::TransactionOutcome::Commit(Ok(())),
        Err(error) => {
          polkadot_sdk::frame_support::storage::TransactionOutcome::Rollback(Err(error))
        }
      }
    })
  }

  fn setup_swap_exact_in(
    owner: &AccountId,
  ) -> Result<(AssetKind, AssetKind, Balance), DispatchError> {
    let _ = Self::setup_remove_liquidity(owner)?;
    let _ = <Balances as Currency<AccountId>>::deposit_creating(
      &BurnActorAccount::get(),
      EXISTENTIAL_DEPOSIT,
    );
    let asset_in = AssetKind::Local(100_000);
    let asset_out = AssetKind::Local(100_001);
    Self::ensure_thin_direct_pool(owner, asset_in, asset_out, 1_000_000_00)?;
    Self::ensure_losing_tmc_curve(asset_out, asset_in)?;
    Self::publish_system_reference_price(asset_in, asset_out)?;
    Ok((asset_in, asset_out, 1_000_000))
  }

  fn setup_swap_exact_out(
    owner: &AccountId,
  ) -> Result<(AssetKind, AssetKind, Balance, Balance), DispatchError> {
    let _ = Self::setup_remove_liquidity(owner)?;
    let _ = <Balances as Currency<AccountId>>::deposit_creating(
      &BurnActorAccount::get(),
      EXISTENTIAL_DEPOSIT,
    );
    let asset_in = AssetKind::Local(100_000);
    let asset_out = AssetKind::Local(100_001);
    Self::ensure_thin_direct_pool(owner, asset_in, asset_out, 1_000_000_00)?;
    Self::ensure_losing_tmc_curve(asset_out, asset_in)?;
    Self::publish_system_reference_price(asset_in, asset_out)?;
    Ok((asset_in, asset_out, 100_000, 1_000_000_000))
  }

  fn setup_swap_consumer_output(
    owner: &AccountId,
  ) -> Result<Option<(AssetKind, AssetKind, Balance, Balance)>, DispatchError> {
    let provider: AccountId =
      polkadot_sdk::frame_benchmarking::account("swap-liquidity-provider", 0, 0);
    assert_ne!(&provider, owner);
    let output_id = 300_201;
    let asset_in = AssetKind::Native;
    let asset_out = AssetKind::Local(output_id);
    let liquidity = 3_000_000_000_000u128;
    let amount_out = 1_000_000;
    let lp_namespace_start = primitives::assets::TYPE_LP | 1;
    if pallet_asset_conversion::NextPoolAssetId::<Runtime>::get().unwrap_or(0) < lp_namespace_start
    {
      pallet_asset_conversion::NextPoolAssetId::<Runtime>::put(lp_namespace_start);
    }
    <Balances as NativeMutate<AccountId>>::mint_into(&provider, liquidity * 2)?;
    crate::Assets::force_create(
      RuntimeOrigin::root(),
      output_id,
      provider.clone().into(),
      false,
      1,
    )?;
    <pallet_assets::Pallet<Runtime> as FungiblesMutate<AccountId>>::mint_into(
      output_id,
      &provider,
      liquidity + 1,
    )?;
    crate::DeosRouter::create_pool(RuntimeOrigin::signed(provider.clone()), asset_in, asset_out)?;
    let pool_account = <Runtime as pallet_asset_conversion::Config>::PoolLocator::pool_address(
      &asset_in, &asset_out,
    )
    .map_err(|_| DispatchError::Other("PoolAddressUnavailable"))?;
    <Balances as NativeMutate<AccountId>>::mint_into(&pool_account, EXISTENTIAL_DEPOSIT)?;
    let pool_id =
      <Runtime as pallet_asset_conversion::Config>::PoolLocator::pool_id(&asset_in, &asset_out)
        .map_err(|_| DispatchError::Other("PoolIdUnavailable"))?;
    let pool_info = pallet_asset_conversion::Pools::<Runtime>::get(pool_id)
      .ok_or(DispatchError::Other("PoolNotCreated"))?;
    if <pallet_assets::Pallet<Runtime> as polkadot_sdk::frame_support::traits::AccountTouch<
      u32,
      AccountId,
    >>::should_touch(pool_info.lp_token, &provider)
    {
      <pallet_assets::Pallet<Runtime> as polkadot_sdk::frame_support::traits::AccountTouch<
        u32,
        AccountId,
      >>::touch(pool_info.lp_token, &provider, &provider)?;
    }
    AssetConversion::add_liquidity(
      RuntimeOrigin::signed(provider.clone()),
      alloc::boxed::Box::new(asset_in),
      alloc::boxed::Box::new(asset_out),
      liquidity,
      liquidity,
      0,
      0,
      provider,
    )?;
    <Balances as NativeMutate<AccountId>>::mint_into(
      &BurnActorAccount::get(),
      EXISTENTIAL_DEPOSIT,
    )?;
    let input_cap =
      crate::DeosRouter::quote_exact_out(owner.clone(), asset_in, asset_out, amount_out)?.amount_in;
    if crate::Assets::balance(output_id, owner) != 0 || crate::System::account(owner).consumers != 0
    {
      return Err(DispatchError::Other("SwapOutputAccountRetained"));
    }
    Ok(Some((asset_in, asset_out, input_cap, amount_out)))
  }

  fn funding_assets(max: u32) -> alloc::vec::Vec<AssetKind> {
    (0..max)
      .map(|index| {
        if index == 0 {
          AssetKind::Native
        } else {
          AssetKind::Local(index)
        }
      })
      .collect()
  }

  fn transfer_signed(
    source: &AccountId,
    recipient: &AccountId,
    asset: AssetKind,
    amount: Balance,
  ) -> DispatchResult {
    use crate::configs::address_event_ingress::AddressEventIngressExtension;
    use polkadot_sdk::frame_support::{dispatch::GetDispatchInfo, storage::TransactionOutcome};
    use polkadot_sdk::sp_runtime::traits::{Dispatchable, TransactionExtension};

    let call = match asset {
      AssetKind::Native => {
        crate::RuntimeCall::Balances(pallet_balances::Call::transfer_allow_death {
          dest: crate::Address::Id(recipient.clone()),
          value: amount,
        })
      }
      AssetKind::Local(id) | AssetKind::Foreign(id) => {
        crate::RuntimeCall::Assets(pallet_assets::Call::transfer {
          id,
          target: crate::Address::Id(recipient.clone()),
          amount,
        })
      }
    };
    polkadot_sdk::frame_support::storage::with_transaction(|| {
      let result = (|| {
        let origin = RuntimeOrigin::signed(source.clone());
        let info = call.get_dispatch_info();
        let pre = AddressEventIngressExtension
          .prepare((), &origin, &call, &info, 0)
          .map_err(|_| DispatchError::Other("BenchmarkSignedTransferPreflight"))?;
        let (post_info, result) = match call.dispatch(origin) {
          Ok(post_info) => (post_info, Ok(())),
          Err(error) => (error.post_info, Err(error.error)),
        };
        AddressEventIngressExtension::post_dispatch_details(pre, &info, &post_info, 0, &result)
          .map_err(|_| DispatchError::Other("BenchmarkSignedTransferConsequence"))?;
        result
      })();
      if result.is_ok() {
        TransactionOutcome::Commit(result)
      } else {
        TransactionOutcome::Rollback(result)
      }
    })
  }

  fn setup_temporary_transfer(
    owner: &AccountId,
    actor: &AccountId,
  ) -> Result<(AssetKind, Balance, AccountId), DispatchError> {
    let id = 0x3008_0000;
    let asset = AssetKind::Local(id);
    let recipient = polkadot_sdk::frame_benchmarking::account("temporary-transfer-recipient", 0, 0);
    polkadot_sdk::frame_support::ensure!(
      !<pallet_assets::Pallet<Runtime> as FungiblesInspect<AccountId>>::asset_exists(id),
      DispatchError::Other("TemporaryTransferAssetAlreadyExists")
    );
    pallet_assets::Pallet::<Runtime>::force_create(
      RuntimeOrigin::root(),
      id,
      polkadot_sdk::sp_runtime::MultiAddress::Id(owner.clone()),
      true,
      2,
    )?;
    polkadot_sdk::frame_support::ensure!(
      TmctolAssetOps::balance(&recipient, asset) == 0,
      DispatchError::Other("RecipientNotEmpty")
    );
    TmctolAssetOps::mint(owner, asset, 2).map_err(|failure| failure.error)?;
    TmctolAssetOps::mint(actor, asset, 4).map_err(|failure| failure.error)?;
    Ok((asset, 1, recipient))
  }

  fn setup_predicate_assets(
    owner: &AccountId,
    max: u32,
  ) -> Result<alloc::vec::Vec<AssetKind>, DispatchError> {
    let assets = Self::funding_assets(max);
    for asset in &assets {
      if let AssetKind::Local(asset_id) = asset {
        Self::ensure_local_asset(*asset_id, owner)?;
      }
    }
    Ok(assets)
  }

  fn setup_max_encoded_predicate_assets(
    owner: &AccountId,
    max: u32,
  ) -> Result<alloc::vec::Vec<AssetKind>, DispatchError> {
    let assets = Self::setup_predicate_assets(owner, max)?;
    Self::prepare_max_encoded_asset_accounts(owner, &assets)?;
    Ok(assets)
  }

  fn setup_observation_feeds(
    max: u32,
  ) -> Result<alloc::vec::Vec<primitives::OracleFeedId>, DispatchError> {
    let producer = crate::DeosRouter::account_id();
    let mut feeds = alloc::vec::Vec::with_capacity(max as usize);
    for index in 1..=max {
      let asset_in = AssetKind::Local(0x3000_0000u32.saturating_add(index));
      let asset_out = AssetKind::Native;
      crate::configs::oracle_config::ensure_deos_router_pool_feeds(asset_in, asset_out)?;
      let feed = crate::configs::oracle_config::deos_router_pool_feed(asset_in, asset_out);
      crate::Oracle::publish(RuntimeOrigin::signed(producer.clone()), feed, 1)?;
      feeds.push(feed);
    }
    Ok(feeds)
  }

  fn setup_max_encoded_observation_feeds(
    max: u32,
  ) -> Result<alloc::vec::Vec<primitives::OracleFeedId>, DispatchError> {
    use codec::MaxEncodedLen;
    let producer = crate::DeosRouter::account_id();
    let mut feeds = alloc::vec::Vec::with_capacity(max as usize);
    for index in 1..=max {
      let asset_in = AssetKind::Local(0x3000_0000u32.saturating_add(index));
      let asset_out = AssetKind::Local(0x3001_0000u32.saturating_add(index));
      crate::configs::oracle_config::ensure_deos_router_pool_feeds(asset_in, asset_out)?;
      let feed = crate::configs::oracle_config::deos_router_pool_feed(asset_in, asset_out);
      crate::Oracle::publish(RuntimeOrigin::signed(producer.clone()), feed, 1)?;
      let config = pallet_oracle::Feeds::<Runtime>::get(feed)
        .ok_or(DispatchError::Other("BenchmarkCaptureFeedMissing"))?;
      let observation = pallet_oracle::Observations::<Runtime>::get(feed)
        .ok_or(DispatchError::Other("BenchmarkCaptureObservationMissing"))?;
      assert_eq!(
        feed.encoded_size(),
        primitives::OracleFeedId::max_encoded_len()
      );
      assert_eq!(
        config.encoded_size(),
        pallet_oracle::FeedConfigOf::<Runtime>::max_encoded_len()
      );
      assert_eq!(
        observation.encoded_size(),
        pallet_oracle::ObservationOf::<Runtime>::max_encoded_len()
      );
      feeds.push(feed);
    }
    Ok(feeds)
  }

  fn setup_observation_read_state(
    max: u32,
    state: pallet_deos_actors::BenchmarkObservationReadState,
    max_age_blocks: u32,
  ) -> Result<alloc::vec::Vec<primitives::OracleFeedId>, DispatchError> {
    use codec::MaxEncodedLen;
    use pallet_deos_actors::BenchmarkObservationReadState;
    let mut feeds = Self::setup_max_encoded_observation_feeds(max)?;
    match state {
      BenchmarkObservationReadState::Missing => {
        feeds = (1..=max)
          .map(|index| {
            crate::configs::oracle_config::deos_router_pool_feed(
              AssetKind::Local(0x3002_0000u32.saturating_add(index)),
              AssetKind::Local(0x3003_0000u32.saturating_add(index)),
            )
          })
          .collect();
        for feed in &feeds {
          assert_eq!(
            feed.encoded_size(),
            primitives::OracleFeedId::max_encoded_len()
          );
          assert!(!pallet_oracle::Feeds::<Runtime>::contains_key(feed));
        }
      }
      BenchmarkObservationReadState::Deactivated => {
        for feed in &feeds {
          Self::deactivate_observation_feed(*feed)?;
        }
      }
      BenchmarkObservationReadState::Uninitialized => {
        for feed in &mut feeds {
          *feed = feed.reverse();
          let config = pallet_oracle::Feeds::<Runtime>::get(*feed)
            .ok_or(DispatchError::Other("BenchmarkCaptureReverseFeedMissing"))?;
          assert_eq!(
            config.encoded_size(),
            pallet_oracle::FeedConfigOf::<Runtime>::max_encoded_len()
          );
          assert!(!pallet_oracle::Observations::<Runtime>::contains_key(*feed));
        }
      }
      BenchmarkObservationReadState::Stale => {
        let block = crate::System::block_number()
          .checked_add(max_age_blocks)
          .and_then(|block| block.checked_add(1))
          .ok_or(DispatchError::Other("BenchmarkObservationAgeOverflow"))?;
        crate::System::set_block_number(block);
      }
      BenchmarkObservationReadState::Fresh => {}
    }
    Ok(feeds)
  }

  fn contract_head_observation_feed() -> Result<primitives::OracleFeedId, DispatchError> {
    Ok(primitives::OracleFeedId::directional_local_pool_price(
      AssetKind::Local(1),
      AssetKind::Local(2),
      primitives::LocalPoolObservationMethod::PreExecutionSpot,
      primitives::OracleAggregationId::Ema {
        half_life_blocks: 1,
      },
      8,
    ))
  }

  fn advance_to_scheduler_tick(tick: u64) -> DispatchResult {
    let moment = tick
      .checked_mul(ActorCadenceTickMillis::get())
      .ok_or(DispatchError::Other("BenchmarkClockOverflow"))?;
    let slot = moment / crate::Aura::slot_duration();
    let block = crate::System::block_number()
      .checked_add(1)
      .ok_or(DispatchError::Other("BenchmarkBlockOverflow"))?;
    let digest = polkadot_sdk::sp_runtime::Digest {
      logs: alloc::vec![polkadot_sdk::sp_runtime::DigestItem::PreRuntime(
        polkadot_sdk::sp_consensus_aura::AURA_ENGINE_ID,
        slot.encode(),
      )],
    };
    // Initialize the block-header input; Aura's hook remains the CurrentSlot owner.
    crate::System::initialize(&block, &crate::System::parent_hash(), &digest);
    let _ = <crate::Aura as frame_support::traits::Hooks<crate::BlockNumber>>::on_initialize(
      crate::System::block_number(),
    );
    crate::Timestamp::set(polkadot_sdk::frame_system::RawOrigin::None.into(), moment)
  }

  fn prepare_actor_prepass_context() -> DispatchResult {
    polkadot_sdk::cumulus_pallet_parachain_system::ValidationData::<Runtime>::put(
      polkadot_sdk::cumulus_primitives_core::PersistedValidationData {
        parent_head: polkadot_sdk::polkadot_parachain_primitives::primitives::HeadData(Vec::new()),
        relay_parent_number: 0,
        relay_parent_storage_root: Default::default(),
        max_pov_size: 0,
      },
    );
    Ok(())
  }

  fn finalize_scheduler_clock() -> DispatchResult {
    <crate::Timestamp as frame_support::traits::Hooks<crate::BlockNumber>>::on_finalize(
      crate::System::block_number(),
    );
    Ok(())
  }

  fn publish_observation(feed: primitives::OracleFeedId, sample: u128) -> DispatchResult {
    crate::Oracle::publish(
      RuntimeOrigin::signed(crate::DeosRouter::account_id()),
      feed,
      sample,
    )
  }

  fn deactivate_observation_feed(feed: primitives::OracleFeedId) -> DispatchResult {
    crate::Oracle::deactivate_feed(RuntimeOrigin::root(), feed)
  }

  fn setup_address_event_ingress(
    recipient: &AccountId,
    source: &AccountId,
    amount: Balance,
  ) -> DispatchResult {
    let transferred = amount.max(EXISTENTIAL_DEPOSIT);
    let _ = <Balances as Currency<AccountId>>::deposit_creating(
      source,
      transferred.saturating_add(EXISTENTIAL_DEPOSIT),
    );
    let _ = (recipient, transferred);
    Ok(())
  }

  fn run_address_event_ingress(recipient: &AccountId, source: &AccountId, amount: Balance) -> bool {
    // The benchmark mirrors the extension's resolved-match semantics: an absent
    // sovereign is not a producer event at all.
    if crate::Actors::sovereign_index(recipient).is_none() {
      return false;
    }
    let event = pallet_deos_actors::AddressEvent {
      destination: recipient.clone(),
      source: Some(source.clone()),
      asset: AssetKind::Native,
      amount,
      provenance: Some(pallet_deos_actors::FundingProvenance::Signed),
    };
    <crate::configs::RuntimeAddressEventIngress as pallet_deos_actors::AddressEventIngress<
      AccountId,
      AssetKind,
      Balance,
    >>::notify(&event)
    .is_ok()
  }

  fn setup_xcm_asset_deposit() -> DispatchResult {
    crate::configs::xcm_config::setup_benchmark_foreign_asset()
  }

  fn run_xcm_asset_deposit(
    recipient: &AccountId,
    source: &AccountId,
    amount: Balance,
  ) -> DispatchResult {
    crate::configs::xcm_config::benchmark_foreign_asset_deposit(recipient, source, amount)
  }

  type MaximumContextInherent = (
    cumulus_pallet_parachain_system::parachain_inherent::BasicParachainInherentData,
    cumulus_pallet_parachain_system::parachain_inherent::InboundMessagesData,
  );

  fn prepare_maximum_context_inherent() -> Self::MaximumContextInherent {
    use polkadot_sdk::frame_support::traits::BuildGenesisConfig;
    parachain_info::GenesisConfig::<Runtime> {
      parachain_id: 100u32.into(),
      _config: Default::default(),
    }
    .build();
    use alloc::{collections::BTreeMap, vec};
    use codec::Decode;
    use cumulus_pallet_parachain_system::parachain_inherent::{
      InboundDownwardMessages, InboundHrmpMessages, InboundMessagesData,
    };
    use polkadot_sdk::cumulus_primitives_core::{
      InboundDownwardMessage, InboundHrmpMessage, ParaId,
    };

    let downward_messages = (0..MaxInboundDownwardMessagesPerContext::get())
      .map(|_| InboundDownwardMessage {
        sent_at: 1,
        msg: vec![0; 65_536],
      })
      .collect::<Vec<_>>();
    let mut horizontal_messages = BTreeMap::new();
    let channels = MaxInboundHorizontalChannelsPerContext::get();
    for message_index in 0..MaxInboundHorizontalMessagesPerContext::get() {
      let sender = ParaId::from(message_index % channels + 1);
      horizontal_messages
        .entry(sender)
        .or_insert_with(Vec::new)
        .push(InboundHrmpMessage {
          sent_at: 1,
          data: vec![0],
        });
    }
    let data =
      cumulus_pallet_parachain_system::parachain_inherent::BasicParachainInherentData::decode(
        &mut &include_bytes!("../../fixtures/maximum-context-basic.scale")[..],
      )
      .expect("validated maximum-context BasicParachainInherentData fixture must decode"); // deos-bypass: panic-owner — fixture hash 720062c34020ad38b5c56e7772befd24a38775a7b3dff547c4b5b28dac97ae17 passed the actual maximum-context dispatch test.
    let collection_size_limit = (RuntimeBlockWeights::get().max_block.proof_size() / 6) as usize;
    let mut size_limit = collection_size_limit;
    let downward = InboundDownwardMessages::new(downward_messages).into_abridged(&mut size_limit);
    size_limit = size_limit.saturating_add(collection_size_limit);
    let horizontal =
      InboundHrmpMessages::from_map(horizontal_messages).into_abridged(&mut size_limit);
    (data, InboundMessagesData::new(downward, horizontal))
  }

  fn execute_maximum_context_inherent(
    (data, inbound): Self::MaximumContextInherent,
  ) -> DispatchResult {
    crate::ParachainSystem::set_validation_data(
      polkadot_sdk::frame_system::RawOrigin::None.into(),
      data,
      inbound,
    )
  }

  fn verify_maximum_context_inherent() {
    let collection_size_limit = RuntimeBlockWeights::get().max_block.proof_size() / 6;
    let expected =
      (collection_size_limit / 65_536).min(u64::from(MaxInboundDownwardMessagesPerContext::get()));
    assert_eq!(
      u64::from(
        polkadot_sdk::cumulus_pallet_parachain_system::ProcessedDownwardMessages::<Runtime>::get()
      ),
      expected
    );
  }

  fn prepare_maximum_xcm_version_discovery() {
    use codec::Encode;
    use xcm::{VersionedLocation, latest::prelude::*};

    let queue = (0..<Runtime as polkadot_sdk::pallet_xcm::Config>::VERSION_DISCOVERY_QUEUE_SIZE)
      .map(|index| {
        (
          VersionedLocation::from(Location::new(0, [GeneralIndex(u128::from(index))])),
          index,
        )
      })
      .collect::<Vec<_>>();
    let queue_key = polkadot_sdk::frame_support::storage::storage_prefix(
      b"PolkadotXcm",
      b"VersionDiscoveryQueue",
    );
    let migration_key =
      polkadot_sdk::frame_support::storage::storage_prefix(b"PolkadotXcm", b"CurrentMigration");
    polkadot_sdk::sp_io::storage::set(&queue_key, &queue.encode());
    polkadot_sdk::sp_io::storage::clear(&migration_key);
    // The complete hook owner includes the queue excluded by pallet-xcm's global whitelist.
    polkadot_sdk::frame_benchmarking::benchmarking::remove_from_whitelist(queue_key.to_vec());
  }

  fn execute_maximum_xcm_version_discovery() {
    use polkadot_sdk::frame_support::traits::Hooks;
    let _ = crate::PolkadotXcm::on_initialize(1);
  }

  fn verify_maximum_xcm_version_discovery() {
    use codec::Decode;

    let queue_key = polkadot_sdk::frame_support::storage::storage_prefix(
      b"PolkadotXcm",
      b"VersionDiscoveryQueue",
    );
    assert!(
      !polkadot_sdk::frame_benchmarking::benchmarking::get_whitelist()
        .iter()
        .any(|key| key.key == queue_key)
    );
    let encoded = polkadot_sdk::sp_io::storage::get(&queue_key)
      .expect("XCM discovery queue must be rewritten after traversal"); // deos-bypass: panic-owner — benchmark setup writes the exact storage key and on_initialize always rewrites the taken queue.
    let remaining = Vec::<(xcm::VersionedLocation, u32)>::decode(&mut &encoded[..])
      .expect("rewritten XCM discovery queue must decode"); // deos-bypass: panic-owner — pallet_xcm owns the same bounded queue SCALE type used by setup.
    assert!(remaining.is_empty());
  }

  fn prepare_block_resource_meter_extension() {
    use polkadot_sdk::sp_runtime::traits::One;

    let measured_block = crate::System::block_number().saturating_add(One::one());
    let mut state = pallet_deos_actors::BlockResourceState::new(measured_block);
    state
      .begin_prepass(BlockResourceBudgetValue::get())
      .and_then(|()| state.open_external_phase())
      .expect("benchmark state must enter ExternalPhase"); // deos-bypass: panic-owner — fresh state has no reservations and follows the canonical transition.
    pallet_deos_actors::CurrentBlockResourceState::<Runtime>::put(state);
  }

  fn execute_block_resource_meter_extension() {
    use polkadot_sdk::frame_support::dispatch::{GetDispatchInfo, Pays, PostDispatchInfo};
    use polkadot_sdk::sp_runtime::traits::TransactionExtension;

    let extension = crate::configs::resource_meter::BlockResourceMeterExtension;
    let call = crate::RuntimeCall::System(frame_system::Call::remark { remark: Vec::new() });
    let mut info = call.get_dispatch_info();
    info.extension_weight = extension.weight(&call);
    let origin = crate::RuntimeOrigin::none();
    let reservation = extension
      .prepare((), &origin, &call, &info, 0)
      .expect("prepared benchmark resource state must admit one remark"); // deos-bypass: panic-owner — benchmark setup opens the exact current-block ExternalPhase budget.
    let post_info = PostDispatchInfo {
      actual_weight: Some(info.total_weight()),
      pays_fee: Pays::Yes,
    };
    let _ = crate::configs::resource_meter::BlockResourceMeterExtension::post_dispatch_details(
      reservation,
      &info,
      &post_info,
      0,
      &Ok(()),
    )
    .expect("valid benchmark reservation must settle"); // deos-bypass: panic-owner — actual equals the exact reserved maximum.
  }

  fn verify_block_resource_meter_extension() {
    let state = crate::Actors::block_resource_state()
      .expect("resource extension benchmark must retain current state"); // deos-bypass: panic-owner — setup creates and execution mutates the authoritative state.
    assert_eq!(state.outstanding_reservations(), 0);
    assert!(state.usage().user_dispatch_used() != Weight::zero());
  }
}
