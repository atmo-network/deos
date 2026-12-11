use crate::{
  ActorType, AttemptDisposition, CloseReason, CycleResult, DeclarativeBoundaryDecision,
  DeclarativeBoundaryInput, DeclarativeFundingMonitor, DeclarativeLifecycleError,
  DeclarativeLifecyclePolicy, DeclarativeLifecycleState, DeclarativeTerminalReason, Mutability,
  OnUnfunded, attempt_disposition_qualifies_for_cycle_limit, compose_declarative_cycle_fee_upper,
  cycle_result_qualifies_for_cycle_limit, declarative_preservable_fee_native,
  reduce_declarative_boundary,
};
use codec::{Decode, Encode, MaxEncodedLen};

#[test]
fn policy_validation_enforces_mutable_user_exclusivity_and_positive_bounds() {
  let default_policy = DeclarativeLifecyclePolicy::<u128>::default();
  assert_eq!(
    default_policy,
    DeclarativeLifecyclePolicy {
      funding_threshold: None,
      max_cycles: None,
    }
  );
  assert_eq!(
    default_policy.validate(
      ActorType::User,
      Mutability::Mutable,
      OnUnfunded::Close,
      false,
      false,
      10,
      100,
    ),
    Ok(None)
  );

  // System and Immutable Actors are rejected.
  assert_eq!(
    default_policy.validate(
      ActorType::System,
      Mutability::Mutable,
      OnUnfunded::Close,
      false,
      false,
      0,
      100,
    ),
    Err(DeclarativeLifecycleError::MutableUserRequired)
  );
  assert_eq!(
    default_policy.validate(
      ActorType::User,
      Mutability::Immutable,
      OnUnfunded::Close,
      false,
      false,
      0,
      100,
    ),
    Err(DeclarativeLifecycleError::MutableUserRequired)
  );

  // Legacy close_when, AwaitFunding, and ParkedBalance cannot mix with the declarative profile.
  assert_eq!(
    default_policy.validate(
      ActorType::User,
      Mutability::Mutable,
      OnUnfunded::AwaitFunding,
      false,
      false,
      0,
      100,
    ),
    Err(DeclarativeLifecycleError::LegacyPolicyConflict)
  );
  assert_eq!(
    default_policy.validate(
      ActorType::User,
      Mutability::Mutable,
      OnUnfunded::Close,
      true,
      false,
      0,
      100,
    ),
    Err(DeclarativeLifecycleError::LegacyPolicyConflict)
  );
  assert_eq!(
    default_policy.validate(
      ActorType::User,
      Mutability::Mutable,
      OnUnfunded::Close,
      false,
      true,
      0,
      100,
    ),
    Err(DeclarativeLifecycleError::LegacyPolicyConflict)
  );

  // Zero threshold or zero max_cycles fail closed; horizon overflow fails closed.
  let zero_threshold = DeclarativeLifecyclePolicy {
    funding_threshold: Some(0u128),
    max_cycles: None,
  };
  assert_eq!(
    zero_threshold.validate(
      ActorType::User,
      Mutability::Mutable,
      OnUnfunded::Close,
      false,
      false,
      0,
      100,
    ),
    Err(DeclarativeLifecycleError::ZeroFundingThreshold)
  );
  let zero_cycles = DeclarativeLifecyclePolicy {
    funding_threshold: Some(500u128),
    max_cycles: Some(0),
  };
  assert_eq!(
    zero_cycles.validate(
      ActorType::User,
      Mutability::Mutable,
      OnUnfunded::Close,
      false,
      false,
      0,
      100,
    ),
    Err(DeclarativeLifecycleError::ZeroMaxCycles)
  );
  let valid = DeclarativeLifecyclePolicy {
    funding_threshold: Some(500u128),
    max_cycles: Some(5),
  };
  assert_eq!(
    valid.validate(
      ActorType::User,
      Mutability::Mutable,
      OnUnfunded::Close,
      false,
      false,
      40,
      100,
    ),
    Ok(Some(45))
  );
  assert_eq!(
    valid.validate(
      ActorType::User,
      Mutability::Mutable,
      OnUnfunded::Close,
      false,
      false,
      u64::MAX - 2,
      100,
    ),
    Err(DeclarativeLifecycleError::CycleHorizonExceeded)
  );
  assert_eq!(
    valid.validate(
      ActorType::User,
      Mutability::Mutable,
      OnUnfunded::Close,
      false,
      false,
      0,
      4,
    ),
    Err(DeclarativeLifecycleError::CycleHorizonExceeded)
  );
}

#[test]
fn funding_monitor_distinguishes_baseline_below_t_equality_rearm_and_true_downward_crossing() {
  let threshold = 1_000u128;

  // Baseline below T installs unarmed without triggering close; staying below T does not cross.
  let m0 = DeclarativeFundingMonitor::install_baseline(999, threshold);
  assert!(!m0.previous_at_or_above_threshold);
  let (m1, crossed1) = m0.sample_inter_cycle(500, threshold);
  assert!(!crossed1);
  assert!(!m1.previous_at_or_above_threshold);

  // Reaching exact equality T is NOT low and re-arms the monitor.
  let (m2, crossed2) = m1.sample_inter_cycle(threshold, threshold);
  assert!(!crossed2);
  assert!(m2.previous_at_or_above_threshold);

  // Staying at T does not cross; dropping 1 unit below T fires downward crossing once.
  let (m3, crossed3) = m2.sample_inter_cycle(threshold, threshold);
  assert!(!crossed3);
  assert!(m3.previous_at_or_above_threshold);
  let (m4, crossed4) = m3.sample_inter_cycle(threshold - 1, threshold);
  assert!(crossed4);
  assert!(!m4.previous_at_or_above_threshold);

  // Subsequent sample while still below T does not double-fire until re-armed >= T.
  let (m5, crossed5) = m4.sample_inter_cycle(0, threshold);
  assert!(!crossed5);
  assert!(!m5.previous_at_or_above_threshold);
}

#[test]
fn boundary_reducer_enforces_exact_precedence_and_crossing_beats_opening_insolvency() {
  // Already committed Closing cannot be displaced by anything.
  assert_eq!(
    reduce_declarative_boundary(DeclarativeBoundaryInput {
      existing_closing: Some(DeclarativeTerminalReason::FundingThresholdCrossed),
      window_expired: true,
      owner_close_requested: true,
      independent_safety_terminal: Some(CloseReason::ConsecutiveFailures),
      cycle_limit_reached: true,
      funding_threshold_crossed: true,
      opening_cycle_affordable: false,
    }),
    DeclarativeBoundaryDecision::EnterClosing(DeclarativeTerminalReason::FundingThresholdCrossed)
  );

  // WindowExpired beats OwnerInitiated, Safety, CycleLimit, FundingCrossing, and Park.
  assert_eq!(
    reduce_declarative_boundary(DeclarativeBoundaryInput {
      window_expired: true,
      owner_close_requested: true,
      independent_safety_terminal: Some(CloseReason::CycleNonceExhausted),
      cycle_limit_reached: true,
      funding_threshold_crossed: true,
      opening_cycle_affordable: false,
      ..Default::default()
    }),
    DeclarativeBoundaryDecision::EnterClosing(DeclarativeTerminalReason::WindowExpired)
  );

  // OwnerInitiated beats Safety, CycleLimit, FundingCrossing, and Park.
  assert_eq!(
    reduce_declarative_boundary(DeclarativeBoundaryInput {
      owner_close_requested: true,
      independent_safety_terminal: Some(CloseReason::ConsecutiveFailures),
      cycle_limit_reached: true,
      funding_threshold_crossed: true,
      opening_cycle_affordable: false,
      ..Default::default()
    }),
    DeclarativeBoundaryDecision::EnterClosing(DeclarativeTerminalReason::OwnerInitiated)
  );

  // Safety beats CycleLimit and FundingCrossing.
  assert_eq!(
    reduce_declarative_boundary(DeclarativeBoundaryInput {
      independent_safety_terminal: Some(CloseReason::SchedulerIndexExhausted),
      cycle_limit_reached: true,
      funding_threshold_crossed: true,
      opening_cycle_affordable: false,
      ..Default::default()
    }),
    DeclarativeBoundaryDecision::EnterClosing(DeclarativeTerminalReason::Safety(
      CloseReason::SchedulerIndexExhausted
    ))
  );

  // CycleLimit beats FundingCrossing and Opening insolvency.
  assert_eq!(
    reduce_declarative_boundary(DeclarativeBoundaryInput {
      cycle_limit_reached: true,
      funding_threshold_crossed: true,
      opening_cycle_affordable: false,
      ..Default::default()
    }),
    DeclarativeBoundaryDecision::EnterClosing(DeclarativeTerminalReason::AutoCloseNonceReached)
  );

  // True downward crossing beats simultaneous Opening insolvency.
  assert_eq!(
    reduce_declarative_boundary(DeclarativeBoundaryInput {
      funding_threshold_crossed: true,
      opening_cycle_affordable: false,
      ..Default::default()
    }),
    DeclarativeBoundaryDecision::EnterClosing(DeclarativeTerminalReason::FundingThresholdCrossed)
  );

  // Without a winning terminal, insufficient Cycle backing parks before Opening.
  assert_eq!(
    reduce_declarative_boundary(DeclarativeBoundaryInput {
      opening_cycle_affordable: false,
      ..Default::default()
    }),
    DeclarativeBoundaryDecision::ParkPreOpening
  );

  // Affordable with no winning terminal admits Opening.
  assert_eq!(
    reduce_declarative_boundary(DeclarativeBoundaryInput {
      opening_cycle_affordable: true,
      ..Default::default()
    }),
    DeclarativeBoundaryDecision::AdmitOpening
  );
}

#[test]
fn cycle_reservation_settles_retries_releases_unused_suffix_and_protects_close_backing() {
  // Pipeline upper 200 + Step0 (max 100, 1 attempt) + Step1 RetryLater (max 150, 3 attempts)
  // + Step2 unused suffix (max 300, 1 attempt) = 200 + 100 + 450 + 300 = 1_050.
  let upper = compose_declarative_cycle_fee_upper(200u128, &[(100, 1), (150, 3), (300, 1)])
    .expect("upper fits");
  assert_eq!(upper, 1_050);

  // Overflow fails closed.
  assert_eq!(
    compose_declarative_cycle_fee_upper(u128::MAX, &[(1, 1)]),
    Err(DeclarativeLifecycleError::ArithmeticOverflow)
  );

  let close_backing = 400u128;
  let protected_min = 100u128;
  // Sovereign account holds exactly protected_min + close_backing + cycle_upper (zero surplus).
  let mut balance = protected_min + close_backing + upper;
  let initial_preservable =
    declarative_preservable_fee_native(balance, protected_min, 0, close_backing);
  assert_eq!(initial_preservable, upper);

  let mut state = DeclarativeLifecycleState::<u128, u32>::new(
    DeclarativeLifecyclePolicy {
      funding_threshold: Some(500),
      max_cycles: Some(2),
    },
    close_backing,
    initial_preservable,
  );

  // Opening reserves full upper and settles Pipeline fee (180 <= 200) once.
  let rem_after_open = state
    .open_cycle_and_settle_pipeline(upper, 180)
    .expect("opening settles pipeline");
  balance -= 180;
  assert_eq!(rem_after_open, 870);
  // While Cycle is open, preservable excludes remaining reservation (870) and close_backing (400)
  // exactly once: balance(1370) - 870 - 400 - 100 = 0 (Tasks cannot borrow from reservation!).
  assert_eq!(state.preservable_fee_native(balance, protected_min), 0);

  // Step 0 Action settles 90 out of 100; unused 10 stays in reservation.
  let rem_after_s0 = state.settle_action_fee(100, 90).expect("step0 settles");
  balance -= 90;
  assert_eq!(rem_after_s0, 780);

  // Step 1 Attempt 1 fails temporarily (settled actual 120 out of 150), Attempt 2 succeeds (140).
  let rem_after_s1_a1 = state.settle_action_fee(150, 120).expect("retry1 settles");
  balance -= 120;
  assert_eq!(rem_after_s1_a1, 660);
  let rem_after_s1_a2 = state.settle_action_fee(150, 140).expect("retry2 settles");
  balance -= 140;
  assert_eq!(rem_after_s1_a2, 520);

  // Attempting an unsupported fee above remaining fails as invariant refusal, NOT FundingUnavailable.
  assert_eq!(
    state.check_action_attempt_upper(521),
    Err(DeclarativeLifecycleError::RemainingReservationInsufficient)
  );
  // Settling actual > max fails closed.
  assert_eq!(
    state.settle_action_fee(100, 101),
    Err(DeclarativeLifecycleError::InvalidFeeSettlement)
  );

  // Early StopCycle exits before Step 2: releases entire unused 520 while Close backing stays 400.
  let released = state.release_cycle_reservation_on_exit();
  assert_eq!(released, 520);
  assert_eq!(state.cycle_fee_reservation, 0);
  assert_eq!(state.close_backing_reserve, close_backing);
  // Preservable immediately reflects released backing: 1020 - 0 - 400 - 100 = 520 >= threshold 500.
  assert_eq!(state.preservable_fee_native(balance, protected_min), 520);
  assert_eq!(
    state.sample_funding_threshold_inter_cycle(balance, protected_min),
    Ok(false)
  );
}

#[test]
fn logical_cycle_counting_and_irreversible_closing_service_invariants() {
  assert!(!attempt_disposition_qualifies_for_cycle_limit(
    AttemptDisposition::Continued
  ));
  assert!(!attempt_disposition_qualifies_for_cycle_limit(
    AttemptDisposition::Suspended
  ));
  assert!(attempt_disposition_qualifies_for_cycle_limit(
    AttemptDisposition::Completed
  ));
  assert!(attempt_disposition_qualifies_for_cycle_limit(
    AttemptDisposition::Failed
  ));
  assert!(attempt_disposition_qualifies_for_cycle_limit(
    AttemptDisposition::Closed(CloseReason::OwnerInitiated)
  ));
  assert!(cycle_result_qualifies_for_cycle_limit(
    CycleResult::Completed
  ));
  assert!(cycle_result_qualifies_for_cycle_limit(CycleResult::Failed));
  assert!(cycle_result_qualifies_for_cycle_limit(
    CycleResult::Cancelled
  ));

  let mut state =
    DeclarativeLifecycleState::<u128, u32>::new(DeclarativeLifecyclePolicy::default(), 250, 1_000);
  // Pre-Opening park is generation-bound and rejects stale generation hints.
  state.park_pre_opening(7, Some(42)).expect("parks cleanly");
  assert_eq!(
    state.consume_park_rearm(6),
    Err(DeclarativeLifecycleError::StaleGeneration)
  );
  state.consume_park_rearm(7).expect("current gen re-arms");
  assert_eq!(
    state.consume_park_rearm(7),
    Err(DeclarativeLifecycleError::NotParked)
  );

  // Open a Cycle, then commit Closing: releases Cycle backing, clears park, keeps Close backing.
  state
    .open_cycle_and_settle_pipeline(300, 100)
    .expect("opens cycle");
  let released = state
    .commit_closing_intent(DeclarativeTerminalReason::OwnerInitiated)
    .expect("commits closing");
  assert_eq!(released, 200);
  assert_eq!(state.cycle_fee_reservation, 0);
  assert_eq!(state.close_backing_reserve, 250);
  assert_eq!(
    state.closing_intent,
    Some(DeclarativeTerminalReason::OwnerInitiated)
  );

  // Closing is strictly irreversible: no re-entry, no Steps, no park, no re-arm, no second Close.
  assert_eq!(
    state.open_cycle_and_settle_pipeline(100, 50),
    Err(DeclarativeLifecycleError::ClosingInProgress)
  );
  assert_eq!(
    state.check_action_attempt_upper(10),
    Err(DeclarativeLifecycleError::ClosingInProgress)
  );
  assert_eq!(
    state.park_pre_opening(8, None),
    Err(DeclarativeLifecycleError::ClosingInProgress)
  );
  assert_eq!(
    state.commit_closing_intent(DeclarativeTerminalReason::WindowExpired),
    Err(DeclarativeLifecycleError::ClosingInProgress)
  );

  // Final cleanup alone retires close_backing_reserve.
  let (reason, retired) = state.finalize_closing().expect("finalizes closing");
  assert_eq!(reason, DeclarativeTerminalReason::OwnerInitiated);
  assert_eq!(retired, 250);
  assert_eq!(state.close_backing_reserve, 0);

  // Codec round-trip and MaxEncodedLen bound.
  let encoded = state.encode();
  assert!(encoded.len() <= DeclarativeLifecycleState::<u128, u32>::max_encoded_len());
  let decoded = DeclarativeLifecycleState::<u128, u32>::decode(&mut &encoded[..]).expect("decodes");
  assert_eq!(decoded, state);
}
