use super::{
  ActorGeneration, ActorType, AttemptDisposition, CloseReason, CycleResult, Mutability, OnUnfunded,
};
use frame::prelude::*;
use polkadot_sdk::sp_runtime::traits::{CheckedAdd, CheckedMul, CheckedSub, Saturating, Zero};

/// Explicit opt-in lifecycle policy for Mutable User Actors under the declarative profile.
///
/// An absent policy or legacy `OnUnfunded::Close` / `AwaitFunding` / `close_when` must never be
/// decoded as this profile. Default disables both automatic Cycle limits and funding thresholds
/// while selecting pre-Opening park on Cycle-backing insolvency.
#[derive(
  Clone,
  Copy,
  Debug,
  Decode,
  DecodeWithMemTracking,
  Default,
  Encode,
  Eq,
  PartialEq,
  TypeInfo,
  MaxEncodedLen,
)]
pub struct DeclarativeLifecyclePolicy<Balance> {
  /// Optional positive fee-native threshold `T` for downward-crossing termination at admitted
  /// inter-Cycle boundaries.
  pub funding_threshold: Option<Balance>,
  /// Optional positive logical Cycle limit `N`, counted once per committed terminal `CycleSummary`.
  pub max_cycles: Option<u64>,
}

/// Validation errors for declarative lifecycle policy admission and state transitions.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DeclarativeLifecycleError {
  /// Declarative lifecycle covers only Mutable User Actors.
  MutableUserRequired,
  /// Legacy policy fields (`close_when`, `AwaitFunding`, `ParkedBalance`) cannot be mixed with
  /// the declarative profile.
  LegacyPolicyConflict,
  /// `funding_threshold`, when present, must be strictly positive.
  ZeroFundingThreshold,
  /// `max_cycles`, when present, must be strictly positive.
  ZeroMaxCycles,
  /// Checked nonce horizon (`latest_terminated_nonce + max_cycles`) overflowed or exceeded limit.
  CycleHorizonExceeded,
  /// Checked fee or reservation arithmetic overflowed.
  ArithmeticOverflow,
  /// Actual settled fee exceeded its admitted maximum or remaining Cycle reservation.
  InvalidFeeSettlement,
  /// Remaining Cycle reservation cannot cover the admitted Action maximum (invariant refusal,
  /// never `FundingUnavailable`).
  RemainingReservationInsufficient,
  /// Actor already committed terminal `Closing`; re-entry, Steps, hints, and mutation are forbidden.
  ClosingInProgress,
  /// Actor is not currently in `Closing`.
  NotClosing,
  /// Actor is not currently parked for pre-Opening funding.
  NotParked,
  /// A policy change or close intent cannot run while an admitted Cycle still owns its reservation.
  OpenRunPresent,
  /// Hint or review generation does not match the current Active generation.
  StaleGeneration,
}

impl<Balance: Copy + PartialOrd + Zero> DeclarativeLifecyclePolicy<Balance> {
  /// Installation and later Contract replacement must enforce the same exclusivity.
  pub(crate) fn accepts_contract(
    on_unfunded: OnUnfunded,
    has_close_when: bool,
    has_parked_balance_activation: bool,
  ) -> bool {
    !has_close_when && !has_parked_balance_activation && on_unfunded == OnUnfunded::Close
  }

  /// Validates policy bounds and exclusivity against actor class, mutability, and legacy fields.
  pub fn validate(
    self,
    actor_type: ActorType,
    mutability: Mutability,
    on_unfunded: OnUnfunded,
    has_close_when: bool,
    has_parked_balance_activation: bool,
    latest_terminated_nonce: u64,
    max_auto_close_nonce_horizon: u64,
  ) -> Result<Option<u64>, DeclarativeLifecycleError> {
    if actor_type != ActorType::User || mutability != Mutability::Mutable {
      return Err(DeclarativeLifecycleError::MutableUserRequired);
    }
    if !Self::accepts_contract(on_unfunded, has_close_when, has_parked_balance_activation) {
      return Err(DeclarativeLifecycleError::LegacyPolicyConflict);
    }
    if let Some(threshold) = self.funding_threshold
      && threshold <= Balance::zero()
    {
      return Err(DeclarativeLifecycleError::ZeroFundingThreshold);
    }
    match self.max_cycles {
      Some(0) => Err(DeclarativeLifecycleError::ZeroMaxCycles),
      Some(max_cycles) => {
        if max_cycles > max_auto_close_nonce_horizon {
          return Err(DeclarativeLifecycleError::CycleHorizonExceeded);
        }
        let target = latest_terminated_nonce
          .checked_add(max_cycles)
          .ok_or(DeclarativeLifecycleError::CycleHorizonExceeded)?;
        Ok(Some(target))
      }
      None => Ok(None),
    }
  }
}

/// Downward-crossing state for an optional positive fee-native threshold `T`.
///
/// Tracks whether the previous admitted inter-Cycle sample was `>= T`. Installation establishes a
/// baseline without firing even if the baseline is `< T`. Equality (`sample == T`) is not low and
/// re-arms the detector.
#[derive(
  Clone,
  Copy,
  Debug,
  Decode,
  DecodeWithMemTracking,
  Default,
  Encode,
  Eq,
  PartialEq,
  TypeInfo,
  MaxEncodedLen,
)]
pub struct DeclarativeFundingMonitor {
  pub previous_at_or_above_threshold: bool,
}

impl DeclarativeFundingMonitor {
  /// Installs the baseline after creation/replacement fees and holds settle. Never triggers close.
  pub fn install_baseline<Balance: PartialOrd>(preservable: Balance, threshold: Balance) -> Self {
    Self {
      previous_at_or_above_threshold: preservable >= threshold,
    }
  }

  /// Evaluates an admitted inter-Cycle sample, returning `(next_monitor, crossed)`.
  ///
  /// Freeze, capacity refusal, and rolled-back transitions must discard the returned monitor.
  pub fn sample_inter_cycle<Balance: PartialOrd>(
    self,
    preservable: Balance,
    threshold: Balance,
  ) -> (Self, bool) {
    let current_at_or_above = preservable >= threshold;
    let crossed = self.previous_at_or_above_threshold && !current_at_or_above;
    (
      Self {
        previous_at_or_above_threshold: current_at_or_above,
      },
      crossed,
    )
  }
}

/// Computes fee-native preservable balance under §11.4, excluding Cycle reservation and distinct
/// Close backing exactly once before applying the protected minimum.
pub fn declarative_preservable_fee_native<Balance: Copy + Saturating>(
  balance: Balance,
  protected_minimum: Balance,
  cycle_fee_reservation: Balance,
  close_backing_reserve: Balance,
) -> Balance {
  balance
    .saturating_sub(cycle_fee_reservation)
    .saturating_sub(close_backing_reserve)
    .saturating_sub(protected_minimum)
}

/// Computes the checked Cycle-fee reservation upper bound from the Pipeline Machine fee upper
/// bound plus every reachable Action attempt's `(max_action_fee, max_total_attempts)` pair.
pub fn compose_declarative_cycle_fee_upper<Balance>(
  pipeline_machine_fee_upper: Balance,
  step_action_bounds: &[(Balance, u32)],
) -> Result<Balance, DeclarativeLifecycleError>
where
  Balance: Copy + CheckedAdd + CheckedMul + From<u32>,
{
  let mut total = pipeline_machine_fee_upper;
  for &(max_action_fee, max_total_attempts) in step_action_bounds {
    let step_bound = max_action_fee
      .checked_mul(&Balance::from(max_total_attempts))
      .ok_or(DeclarativeLifecycleError::ArithmeticOverflow)?;
    total = total
      .checked_add(&step_bound)
      .ok_or(DeclarativeLifecycleError::ArithmeticOverflow)?;
  }
  Ok(total)
}

/// Terminal reason owned by the declarative lifecycle reducer.
#[derive(
  Clone, Copy, Debug, Decode, DecodeWithMemTracking, Encode, Eq, PartialEq, TypeInfo, MaxEncodedLen,
)]
pub enum DeclarativeTerminalReason {
  WindowExpired,
  OwnerInitiated,
  Safety(CloseReason),
  AutoCloseNonceReached,
  FundingThresholdCrossed,
}

impl DeclarativeTerminalReason {
  /// Canonical `CloseReason` reported by `ActorClosed` for this declarative terminal.
  pub fn close_reason(self) -> CloseReason {
    match self {
      Self::WindowExpired => CloseReason::WindowExpired,
      Self::OwnerInitiated => CloseReason::OwnerInitiated,
      Self::Safety(reason) => reason,
      Self::AutoCloseNonceReached => CloseReason::AutoCloseNonceReached,
      Self::FundingThresholdCrossed => CloseReason::FundingThresholdCrossed,
    }
  }
}

/// Outcome of the pre-Opening / inter-Cycle declarative lifecycle reducer.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DeclarativeBoundaryDecision {
  /// Commit irreversible cleanup-only `Closing` with this winning reason.
  EnterClosing(DeclarativeTerminalReason),
  /// Retain already-paid readiness in pre-Opening park with zero Run, zero reserve, and no debt.
  ParkPreOpening,
  /// Proceed with Opening and full Cycle-fee reservation.
  AdmitOpening,
}

/// Complete candidate inputs at an unfrozen pre-Opening or inter-Cycle boundary.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct DeclarativeBoundaryInput {
  pub existing_closing: Option<DeclarativeTerminalReason>,
  pub window_expired: bool,
  pub owner_close_requested: bool,
  pub independent_safety_terminal: Option<CloseReason>,
  pub cycle_limit_reached: bool,
  pub funding_threshold_crossed: bool,
  pub opening_cycle_affordable: bool,
}

/// Pure terminal-precedence reducer (§10.2).
///
/// Order:
/// 1. Already-committed `Closing` (immutable, never replaced),
/// 2. Expired schedule Window,
/// 3. Valid owner Close,
/// 4. Independent safety terminal,
/// 5. Logical Cycle limit `N`,
/// 6. Opt-in downward funding crossing (beats simultaneous Opening insolvency),
/// 7. Opening affordability (`false` -> pre-Opening park; `true` -> admit Opening).
pub fn reduce_declarative_boundary(input: DeclarativeBoundaryInput) -> DeclarativeBoundaryDecision {
  if let Some(committed) = input.existing_closing {
    return DeclarativeBoundaryDecision::EnterClosing(committed);
  }
  if input.window_expired {
    return DeclarativeBoundaryDecision::EnterClosing(DeclarativeTerminalReason::WindowExpired);
  }
  if input.owner_close_requested {
    return DeclarativeBoundaryDecision::EnterClosing(DeclarativeTerminalReason::OwnerInitiated);
  }
  if let Some(safety) = input.independent_safety_terminal {
    return DeclarativeBoundaryDecision::EnterClosing(DeclarativeTerminalReason::Safety(safety));
  }
  if input.cycle_limit_reached {
    return DeclarativeBoundaryDecision::EnterClosing(
      DeclarativeTerminalReason::AutoCloseNonceReached,
    );
  }
  if input.funding_threshold_crossed {
    return DeclarativeBoundaryDecision::EnterClosing(
      DeclarativeTerminalReason::FundingThresholdCrossed,
    );
  }
  if !input.opening_cycle_affordable {
    return DeclarativeBoundaryDecision::ParkPreOpening;
  }
  DeclarativeBoundaryDecision::AdmitOpening
}

/// Returns `true` iff this attempt disposition closes a logical Cycle and therefore qualifies to
/// count once toward `max_cycles`.
pub fn attempt_disposition_qualifies_for_cycle_limit(disposition: AttemptDisposition) -> bool {
  matches!(
    disposition,
    AttemptDisposition::Completed | AttemptDisposition::Failed | AttemptDisposition::Closed(_)
  )
}

/// Returns `true` for every committed terminal `CycleResult` (`Completed`, `Failed`, `Cancelled`).
pub fn cycle_result_qualifies_for_cycle_limit(_result: CycleResult) -> bool {
  true
}

/// Compact sidecar state stored ONLY for Mutable User Actors that explicitly opt into the
/// declarative lifecycle profile. Non-declarative, System, and Immutable Actors pay zero reads.
#[derive(
  Clone, Copy, Debug, Decode, DecodeWithMemTracking, Encode, Eq, PartialEq, TypeInfo, MaxEncodedLen,
)]
pub struct DeclarativeLifecycleState<Balance, BlockNumber> {
  pub policy: DeclarativeLifecyclePolicy<Balance>,
  /// Absolute target bound at installation, not a second counter. Keep the authored N intact.
  pub cycle_limit_nonce: Option<u64>,
  pub funding_monitor: Option<DeclarativeFundingMonitor>,
  /// Remaining reserved Cycle fee backing; strictly `0` when Idle, Parked, or Closing.
  pub cycle_fee_reservation: Balance,
  /// Separate Creation-backed Close reserve; untouched by Cycle release and retired only at final
  /// `ActorClosed`.
  pub close_backing_reserve: Balance,
  /// Committed irreversible cleanup-only terminal intent.
  pub closing_intent: Option<DeclarativeTerminalReason>,
  /// Generation-bound pre-Opening park marker, paired with optional bounded review block.
  pub parked_generation: Option<ActorGeneration>,
  pub park_review_at: Option<BlockNumber>,
}

impl<Balance, BlockNumber> DeclarativeLifecycleState<Balance, BlockNumber>
where
  Balance: Copy + PartialOrd + Zero + CheckedAdd + CheckedSub + Saturating,
  BlockNumber: Copy,
{
  /// Initializes a fresh (nonce zero) model. The pallet binds the target to the authenticated
  /// terminated nonce on installation or replacement, never to a caller-supplied target.
  pub fn new(
    policy: DeclarativeLifecyclePolicy<Balance>,
    close_backing_reserve: Balance,
    initial_preservable_fee_native: Balance,
  ) -> Self {
    let funding_monitor = policy
      .funding_threshold
      .map(|t| DeclarativeFundingMonitor::install_baseline(initial_preservable_fee_native, t));
    Self {
      policy,
      cycle_limit_nonce: policy.max_cycles,
      funding_monitor,
      cycle_fee_reservation: Balance::zero(),
      close_backing_reserve,
      closing_intent: None,
      parked_generation: None,
      park_review_at: None,
    }
  }

  /// Preservable fee-native balance available to authored Tasks and funding-threshold sampling.
  pub fn preservable_fee_native(&self, balance: Balance, protected_minimum: Balance) -> Balance {
    declarative_preservable_fee_native(
      balance,
      protected_minimum,
      self.cycle_fee_reservation,
      self.close_backing_reserve,
    )
  }

  /// Samples the optional opt-in funding threshold at an admitted inter-Cycle boundary.
  /// Returns `true` iff a downward crossing occurred (`prev >= T && curr < T`).
  pub fn sample_funding_threshold_inter_cycle(
    &mut self,
    balance: Balance,
    protected_minimum: Balance,
  ) -> Result<bool, DeclarativeLifecycleError> {
    if self.closing_intent.is_some() {
      return Err(DeclarativeLifecycleError::ClosingInProgress);
    }
    let Some(threshold) = self.policy.funding_threshold else {
      return Ok(false);
    };
    let preservable = self.preservable_fee_native(balance, protected_minimum);
    let monitor = self
      .funding_monitor
      .unwrap_or_else(|| DeclarativeFundingMonitor::install_baseline(preservable, threshold));
    let (next_monitor, crossed) = monitor.sample_inter_cycle(preservable, threshold);
    self.funding_monitor = Some(next_monitor);
    Ok(crossed)
  }

  /// Reserves the complete Cycle fee upper bound at Opening and settles the Pipeline Machine fee
  /// once from that reservation.
  pub fn open_cycle_and_settle_pipeline(
    &mut self,
    cycle_fee_upper: Balance,
    actual_pipeline_fee: Balance,
  ) -> Result<Balance, DeclarativeLifecycleError> {
    if self.closing_intent.is_some() {
      return Err(DeclarativeLifecycleError::ClosingInProgress);
    }
    if !self.cycle_fee_reservation.is_zero() {
      return Err(DeclarativeLifecycleError::InvalidFeeSettlement);
    }
    if actual_pipeline_fee > cycle_fee_upper {
      return Err(DeclarativeLifecycleError::InvalidFeeSettlement);
    }
    let remaining = cycle_fee_upper
      .checked_sub(&actual_pipeline_fee)
      .ok_or(DeclarativeLifecycleError::InvalidFeeSettlement)?;
    self.cycle_fee_reservation = remaining;
    self.parked_generation = None;
    self.park_review_at = None;
    Ok(remaining)
  }

  /// Pre-invocation check for an Action-bearing Attempt (including retries): verifies remaining
  /// Cycle reservation covers `max_action_fee`. Failure is an invariant refusal, not insolvency.
  pub fn check_action_attempt_upper(
    &self,
    max_action_fee: Balance,
  ) -> Result<(), DeclarativeLifecycleError> {
    if self.closing_intent.is_some() {
      return Err(DeclarativeLifecycleError::ClosingInProgress);
    }
    if self.cycle_fee_reservation < max_action_fee {
      return Err(DeclarativeLifecycleError::RemainingReservationInsufficient);
    }
    Ok(())
  }

  /// Settles one committed invoked Action's actual fee from the remaining Cycle reservation.
  /// Unused allowance stays reserved while the Cycle continues or is suspended.
  pub fn settle_action_fee(
    &mut self,
    max_action_fee: Balance,
    actual_action_fee: Balance,
  ) -> Result<Balance, DeclarativeLifecycleError> {
    self.check_action_attempt_upper(max_action_fee)?;
    if actual_action_fee > max_action_fee {
      return Err(DeclarativeLifecycleError::InvalidFeeSettlement);
    }
    let remaining = self
      .cycle_fee_reservation
      .checked_sub(&actual_action_fee)
      .ok_or(DeclarativeLifecycleError::InvalidFeeSettlement)?;
    self.cycle_fee_reservation = remaining;
    Ok(remaining)
  }

  /// Releases the entire unspent Cycle reservation on any committed Cycle exit.
  /// Close backing remains untouched.
  pub fn release_cycle_reservation_on_exit(&mut self) -> Balance {
    let released = self.cycle_fee_reservation;
    self.cycle_fee_reservation = Balance::zero();
    released
  }

  /// Enters pre-Opening park with zero Run, zero Cycle reservation, and optional bounded review.
  pub fn park_pre_opening(
    &mut self,
    generation: ActorGeneration,
    review_at: Option<BlockNumber>,
  ) -> Result<(), DeclarativeLifecycleError> {
    if self.closing_intent.is_some() {
      return Err(DeclarativeLifecycleError::ClosingInProgress);
    }
    if !self.cycle_fee_reservation.is_zero() {
      return Err(DeclarativeLifecycleError::InvalidFeeSettlement);
    }
    self.parked_generation = Some(generation);
    self.park_review_at = review_at;
    Ok(())
  }

  /// Validates and consumes a generation-bound funding hint or owner re-arm for a parked Actor.
  pub fn consume_park_rearm(
    &mut self,
    generation: ActorGeneration,
  ) -> Result<(), DeclarativeLifecycleError> {
    if self.closing_intent.is_some() {
      return Err(DeclarativeLifecycleError::ClosingInProgress);
    }
    let Some(parked_gen) = self.parked_generation else {
      return Err(DeclarativeLifecycleError::NotParked);
    };
    if parked_gen != generation {
      return Err(DeclarativeLifecycleError::StaleGeneration);
    }
    self.parked_generation = None;
    self.park_review_at = None;
    Ok(())
  }

  /// Commits irreversible cleanup-only `Closing`, releasing all unspent Cycle backing while
  /// preserving `close_backing_reserve` until final `ActorClosed`.
  pub fn commit_closing_intent(
    &mut self,
    reason: DeclarativeTerminalReason,
  ) -> Result<Balance, DeclarativeLifecycleError> {
    if self.closing_intent.is_some() {
      return Err(DeclarativeLifecycleError::ClosingInProgress);
    }
    let released_cycle_reservation = self.release_cycle_reservation_on_exit();
    self.parked_generation = None;
    self.park_review_at = None;
    self.closing_intent = Some(reason);
    Ok(released_cycle_reservation)
  }

  /// Typed negative-check reason this sidecar reports while it owns a pre-Opening park obligation.
  ///
  /// The canonical process residence is installed by the Service/dependency owner; this sidecar
  /// remains the authority for `generation`, `review_at` and the profile's distinct reason.
  pub fn park_negative_reason(&self) -> Option<super::ParkNegativeReason> {
    self
      .parked_generation
      .map(|_| super::ParkNegativeReason::OpeningFundingInsufficient)
  }

  /// Final `Closing` cleanup, retiring the protected Close reserve and returning
  /// `(reason, retired_close_backing)`.
  pub fn finalize_closing(
    &mut self,
  ) -> Result<(DeclarativeTerminalReason, Balance), DeclarativeLifecycleError> {
    let Some(reason) = self.closing_intent else {
      return Err(DeclarativeLifecycleError::NotClosing);
    };
    if !self.cycle_fee_reservation.is_zero() {
      return Err(DeclarativeLifecycleError::InvalidFeeSettlement);
    }
    let retired_close_backing = self.close_backing_reserve;
    self.close_backing_reserve = Balance::zero();
    Ok((reason, retired_close_backing))
  }
}
