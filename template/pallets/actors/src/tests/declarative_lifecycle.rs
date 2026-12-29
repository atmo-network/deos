use crate::{
  ActorType, AttemptDisposition, CloseReason, CycleResult, DeclarativeBoundaryDecision,
  DeclarativeBoundaryInput, DeclarativeFundingMonitor, DeclarativeLifecycleError,
  DeclarativeLifecyclePolicy, DeclarativeLifecycleState, DeclarativeTerminalReason, Mutability,
  OnUnfunded, ParkNegativeReason, ServiceResidenceKind,
  attempt_disposition_qualifies_for_cycle_limit, compose_declarative_cycle_fee_upper,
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

#[test]
fn lifecycle_sidecar_scale_ceiling_includes_the_resolved_nonce_and_review_clock() {
  // Structural maximum only: Park and Closing cannot coexist in an admitted state.
  let value = DeclarativeLifecycleState::<u128, u32> {
    policy: DeclarativeLifecyclePolicy {
      funding_threshold: Some(u128::MAX),
      max_cycles: Some(u64::MAX),
    },
    cycle_limit_nonce: Some(u64::MAX),
    funding_monitor: Some(DeclarativeFundingMonitor::default()),
    cycle_fee_reservation: u128::MAX,
    close_backing_reserve: u128::MAX,
    closing_intent: Some(DeclarativeTerminalReason::Safety(
      CloseReason::WindowExpired,
    )),
    parked_generation: Some(u64::MAX),
    park_review_at: Some(u32::MAX),
  };
  let bytes = value.encode();
  assert_eq!(bytes.len(), 86);
  assert_eq!(
    bytes.len(),
    DeclarativeLifecycleState::<u128, u32>::max_encoded_len()
  );
  let mut input = &bytes[..];
  assert_eq!(
    DeclarativeLifecycleState::<u128, u32>::decode(&mut input).unwrap(),
    value
  );
  assert!(input.is_empty());
}

// --- Host gate, sidecar storage and try_state ownership ---

use super::*;

fn declarative_state(
  policy: DeclarativeLifecyclePolicy<Balance>,
  close_backing: Balance,
) -> crate::DeclarativeLifecycleStateOf<Test> {
  crate::DeclarativeLifecycleState::<Balance, frame::prelude::BlockNumberFor<Test>>::new(
    policy,
    close_backing,
    0,
  )
}

fn fixture_storage_root() -> Vec<u8> {
  polkadot_sdk::sp_io::storage::root(polkadot_sdk::sp_runtime::StateVersion::V1)
}

#[test]
fn declarative_gate_refuses_sidecar_before_any_mutation() {
  new_test_ext().execute_with(|| {
    let actor_id = create_user_with(
      ALICE,
      Mutability::Mutable,
      manual_schedule(),
      None,
      inert_contract_steps(),
    );
    let before = fixture_storage_root();
    set_declarative_lifecycle_gate(false);

    assert_noop!(
      Actors::put_declarative_lifecycle_state(
        actor_id,
        declarative_state(DeclarativeLifecyclePolicy::default(), 0)
      ),
      Error::<Test>::DeclarativeLifecycleUnavailable
    );
    assert_eq!(
      fixture_storage_root(),
      before,
      "refused declarative write must not mutate any storage"
    );
    assert_eq!(Actors::actor_declarative_lifecycle(actor_id), None);

    // Removal refuses symmetrically, so a disabled host cannot silently drop qualified state.
    set_declarative_lifecycle_gate(true);
    assert_ok!(Actors::put_declarative_lifecycle_state(
      actor_id,
      declarative_state(DeclarativeLifecyclePolicy::default(), 0)
    ));
    set_declarative_lifecycle_gate(false);
    assert_noop!(
      Actors::remove_declarative_lifecycle_state(actor_id),
      Error::<Test>::DeclarativeLifecycleUnavailable
    );
    assert!(
      Actors::actor_declarative_lifecycle(actor_id).is_some(),
      "refused removal must retain the sidecar"
    );
  });
}

#[test]
fn declarative_sidecar_round_trips_on_admitted_mutable_user_and_removes_cleanly() {
  new_test_ext().execute_with(|| {
    let actor_id = create_user_with(
      ALICE,
      Mutability::Mutable,
      manual_schedule(),
      None,
      inert_contract_steps(),
    );
    // The common path owns no companion key at all.
    assert_eq!(Actors::actor_declarative_lifecycle(actor_id), None);

    let policy = DeclarativeLifecyclePolicy {
      funding_threshold: Some(500),
      max_cycles: Some(3),
    };
    let state = declarative_state(policy, 250);
    assert_ok!(Actors::put_declarative_lifecycle_state(actor_id, state));
    assert_eq!(Actors::actor_declarative_lifecycle(actor_id), Some(state));

    assert_ok!(Actors::remove_declarative_lifecycle_state(actor_id));
    assert_eq!(Actors::actor_declarative_lifecycle(actor_id), None);
  });
}

#[test]
fn declarative_sidecar_refuses_system_and_immutable_owners() {
  new_test_ext().execute_with(|| {
    let system_id = create_system_with(CHARLIE, manual_schedule(), None, inert_contract_steps());
    assert_noop!(
      Actors::put_declarative_lifecycle_state(
        system_id,
        declarative_state(DeclarativeLifecyclePolicy::default(), 0)
      ),
      Error::<Test>::DeclarativeLifecycleInvariant
    );
    assert_eq!(Actors::actor_declarative_lifecycle(system_id), None);

    let immutable_id = create_user_with(
      BOB,
      Mutability::Immutable,
      manual_schedule(),
      None,
      inert_contract_steps(),
    );
    assert_noop!(
      Actors::put_declarative_lifecycle_state(
        immutable_id,
        declarative_state(DeclarativeLifecyclePolicy::default(), 0)
      ),
      Error::<Test>::DeclarativeLifecycleInvariant
    );
    assert_eq!(Actors::actor_declarative_lifecycle(immutable_id), None);

    // An unknown Actor owns no declarative authority either.
    assert_noop!(
      Actors::put_declarative_lifecycle_state(
        9_999,
        declarative_state(DeclarativeLifecyclePolicy::default(), 0)
      ),
      Error::<Test>::DeclarativeLifecycleInvariant
    );
  });
}

#[test]
fn declarative_sidecar_refuses_overlapping_lifecycle_authority() {
  new_test_ext().execute_with(|| {
    let actor_id = create_user_with(
      ALICE,
      Mutability::Mutable,
      manual_schedule(),
      None,
      inert_contract_steps(),
    );
    let before = fixture_storage_root();

    // A committed Closing intent releases the whole Cycle reservation; carrying both is refused.
    let mut closing_with_reservation = declarative_state(DeclarativeLifecyclePolicy::default(), 0);
    closing_with_reservation.cycle_fee_reservation = 100;
    closing_with_reservation.closing_intent = Some(DeclarativeTerminalReason::OwnerInitiated);
    assert_noop!(
      Actors::put_declarative_lifecycle_state(actor_id, closing_with_reservation),
      Error::<Test>::DeclarativeLifecycleInvariant
    );

    // Pre-Opening park retains no Run and therefore no Cycle reservation.
    let mut parked_with_reservation = declarative_state(DeclarativeLifecyclePolicy::default(), 0);
    parked_with_reservation.cycle_fee_reservation = 100;
    parked_with_reservation.parked_generation = Some(1);
    assert_noop!(
      Actors::put_declarative_lifecycle_state(actor_id, parked_with_reservation),
      Error::<Test>::DeclarativeLifecycleInvariant
    );

    // Park and Closing are mutually exclusive residencies.
    let mut parked_and_closing = declarative_state(DeclarativeLifecyclePolicy::default(), 0);
    parked_and_closing.parked_generation = Some(1);
    parked_and_closing.closing_intent = Some(DeclarativeTerminalReason::WindowExpired);
    assert_noop!(
      Actors::put_declarative_lifecycle_state(actor_id, parked_and_closing),
      Error::<Test>::DeclarativeLifecycleInvariant
    );

    assert_eq!(
      fixture_storage_root(),
      before,
      "every refused declarative shape must be storage-neutral"
    );
    assert_eq!(Actors::actor_declarative_lifecycle(actor_id), None);
  });
}

#[cfg(feature = "try-runtime")]
mod try_state_ownership {
  use super::*;

  #[test]
  fn try_state_rejects_sidecar_while_host_gate_refuses_the_profile() {
    new_test_ext().execute_with(|| {
      let actor_id = create_user_with(
        ALICE,
        Mutability::Mutable,
        manual_schedule(),
        None,
        inert_contract_steps(),
      );
      assert_ok!(Actors::do_try_state());
      set_declarative_lifecycle_gate(false);
      crate::ActorDeclarativeLifecycles::<Test>::insert(
        actor_id,
        declarative_state(DeclarativeLifecyclePolicy::default(), 0),
      );
      assert_eq!(
        Actors::do_try_state(),
        Err(polkadot_sdk::sp_runtime::TryRuntimeError::Other(
          "declarative lifecycle sidecar exists while the host gate refuses the profile"
        ))
      );
    });
  }

  #[test]
  fn try_state_rejects_sidecar_without_active_mutable_user_owner() {
    new_test_ext().execute_with(|| {
      let system_id = create_system_with(CHARLIE, manual_schedule(), None, inert_contract_steps());
      let user_id = create_user_with(
        ALICE,
        Mutability::Mutable,
        manual_schedule(),
        None,
        inert_contract_steps(),
      );
      assert_ok!(Actors::do_try_state());

      // A directly planted sidecar bypasses the gate-checked writer, which is exactly what
      // `try_state` must refuse.
      crate::ActorDeclarativeLifecycles::<Test>::insert(
        system_id,
        declarative_state(DeclarativeLifecyclePolicy::default(), 0),
      );
      assert!(Actors::do_try_state().is_err());
      crate::ActorDeclarativeLifecycles::<Test>::remove(system_id);

      let mut overlapping = declarative_state(DeclarativeLifecyclePolicy::default(), 0);
      overlapping.cycle_fee_reservation = 7;
      overlapping.closing_intent = Some(DeclarativeTerminalReason::OwnerInitiated);
      crate::ActorDeclarativeLifecycles::<Test>::insert(user_id, overlapping);
      assert!(Actors::do_try_state().is_err());
      crate::ActorDeclarativeLifecycles::<Test>::remove(user_id);

      assert_ok!(Actors::do_try_state());
    });
  }
}

// --- Cohort 3: variant indices, hold accounting, admission/update/close wiring ---

fn hold_breakdown(actor_id: ActorId) -> crate::ActorStateHoldBreakdownOf<Test> {
  Actors::actor_state_hold(actor_id)
    .expect("admitted User Actor owns a state hold")
    .breakdown
}

fn hold_total(breakdown: &crate::ActorStateHoldBreakdownOf<Test>) -> Balance {
  breakdown.identity
    + breakdown.contract_head
    + breakdown.contract_body
    + breakdown.detector
    + breakdown.run
    + breakdown.declarative_lifecycle
}

fn declarative_policy() -> DeclarativeLifecyclePolicy<Balance> {
  DeclarativeLifecyclePolicy {
    funding_threshold: None,
    max_cycles: None,
  }
}

/// Installs one canonical Live Service membership so a cleanup-only rewrite has a real owner.
/// This publishes the exact process residence and ring node the scheduler itself would create.
fn publish_live_service(actor_id: ActorId) {
  let mut process = Actors::actor_processes(actor_id).expect("fixture Actor owns a process");
  process.status = crate::ProcessStatus::Serving;
  process.residence = Some(crate::ProcessResidence::Service(ServiceResidenceKind::Live));
  let generation = process.generation;
  crate::ActorProcesses::<Test>::insert(actor_id, process);
  let now = frame_system::Pallet::<Test>::block_number();
  let outcome: Result<(), crate::ServiceRingMutationError> =
    polkadot_sdk::frame_support::storage::with_transaction_unchecked(|| {
      let result = Actors::insert_service_member(
        crate::ActorRef {
          actor_id,
          generation,
        },
        ServiceResidenceKind::Live,
        now,
      );
      match result {
        Ok(()) => polkadot_sdk::frame_support::storage::TransactionOutcome::Commit(Ok(())),
        Err(error) => {
          polkadot_sdk::frame_support::storage::TransactionOutcome::Rollback(Err(error))
        }
      }
    });
  outcome.expect("fixture installs one Live Service membership");
}

#[test]
fn appended_variants_preserve_every_preexisting_scale_index() {
  use codec::Encode;
  // Service residence: Live/Pending keep 0/1; Closing is appended.
  // Dispatch errors share a SCALE namespace with all existing pallet failures.
  for (error, index) in [
    (Error::<Test>::AwaitFundingUnavailable, 21),
    (Error::<Test>::InvalidCloseWhen, 22),
    (Error::<Test>::InvalidAutoCloseNonce, 31),
    (Error::<Test>::NotOwner, 40),
    (Error::<Test>::PrepassContextIncomplete, 71),
    (Error::<Test>::DeclarativeLifecycleUnavailable, 72),
    (Error::<Test>::DeclarativeLifecycleInvariant, 73),
  ] {
    assert_eq!(error.encode(), vec![index], "{error:?}");
  }
  assert_eq!(ServiceResidenceKind::Live.encode(), vec![0]);
  assert_eq!(ServiceResidenceKind::Pending.encode(), vec![1]);
  assert_eq!(ServiceResidenceKind::Closing.encode(), vec![2]);
  assert!(!ServiceResidenceKind::Live.is_cleanup_only());
  assert!(!ServiceResidenceKind::Pending.is_cleanup_only());
  assert!(ServiceResidenceKind::Closing.is_cleanup_only());

  // Park reason: the stock negative check keeps 0; the declarative reason is appended.
  assert_eq!(
    ParkNegativeReason::ParkedBalanceBelowThreshold.encode(),
    vec![0]
  );
  assert_eq!(
    ParkNegativeReason::OpeningFundingInsufficient.encode(),
    vec![1]
  );

  // Close reasons 0..=10 keep their exact indices; the declarative terminal is appended at 11.
  let stock = [
    CloseReason::OwnerInitiated,
    CloseReason::CycleAdmissionInsufficient,
    CloseReason::TriggerAdmissionInsufficient,
    CloseReason::ConsecutiveFailures,
    CloseReason::WindowExpired,
    CloseReason::CycleNonceExhausted,
    CloseReason::AutoCloseNonceReached,
    CloseReason::RetryAttemptsExhausted,
    CloseReason::BehaviorPolicySatisfied,
    CloseReason::FundingGraceExpired,
    CloseReason::SchedulerIndexExhausted,
  ];
  for (index, reason) in stock.into_iter().enumerate() {
    assert_eq!(reason.encode(), vec![index as u8], "{reason:?}");
  }
  assert_eq!(CloseReason::FundingThresholdCrossed.encode(), vec![11]);

  // Every index still fits one byte, so no MEL or key-width growth follows from appending.
  assert_eq!(
    <ServiceResidenceKind as codec::MaxEncodedLen>::max_encoded_len(),
    1
  );
  assert_eq!(
    <ParkNegativeReason as codec::MaxEncodedLen>::max_encoded_len(),
    1
  );
  assert_eq!(<CloseReason as codec::MaxEncodedLen>::max_encoded_len(), 1);

  // Declarative termininals map onto the canonical close reasons without inventing new ones.
  assert_eq!(
    DeclarativeTerminalReason::FundingThresholdCrossed.close_reason(),
    CloseReason::FundingThresholdCrossed
  );
  assert_eq!(
    DeclarativeTerminalReason::WindowExpired.close_reason(),
    CloseReason::WindowExpired
  );
  assert_eq!(
    DeclarativeTerminalReason::OwnerInitiated.close_reason(),
    CloseReason::OwnerInitiated
  );
  assert_eq!(
    DeclarativeTerminalReason::AutoCloseNonceReached.close_reason(),
    CloseReason::AutoCloseNonceReached
  );
  assert_eq!(
    DeclarativeTerminalReason::Safety(CloseReason::ConsecutiveFailures).close_reason(),
    CloseReason::ConsecutiveFailures
  );
}

#[test]
fn common_path_owns_no_sidecar_and_holds_no_declarative_component() {
  new_test_ext().execute_with(|| {
    let actor_id = create_user_with(
      ALICE,
      Mutability::Mutable,
      manual_schedule(),
      None,
      inert_contract_steps(),
    );
    assert_eq!(Actors::actor_declarative_lifecycle(actor_id), None);
    assert_eq!(hold_breakdown(actor_id).declarative_lifecycle, 0);
  });
}

#[test]
fn admission_owner_prices_the_sidecar_and_clears_it_exactly_once() {
  new_test_ext().execute_with(|| {
    let actor_id = create_user_with(
      ALICE,
      Mutability::Mutable,
      manual_schedule(),
      None,
      inert_contract_steps(),
    );
    let before = hold_total(&hold_breakdown(actor_id));

    assert_ok!(Actors::set_declarative_lifecycle(
      actor_id,
      250,
      declarative_policy()
    ));
    let admitted = hold_breakdown(actor_id);
    assert!(
      admitted.declarative_lifecycle > 0,
      "retained sidecar bytes must be backed by their own hold component"
    );
    assert_eq!(
      hold_total(&admitted),
      before + admitted.declarative_lifecycle,
      "the hold delta is exactly the declarative component"
    );
    assert_eq!(
      Actors::actor_declarative_lifecycle(actor_id),
      Some(declarative_state(declarative_policy(), 250))
    );

    // Updating the policy in place keeps one component, never a second one.
    assert_ok!(Actors::set_declarative_lifecycle(
      actor_id,
      250,
      DeclarativeLifecyclePolicy {
        funding_threshold: Some(500),
        max_cycles: Some(2),
      }
    ));
    let updated = hold_breakdown(actor_id);
    assert_eq!(updated, admitted, "policy update reuses the same component");
    assert_eq!(
      Actors::actor_declarative_lifecycle(actor_id),
      Some(declarative_state(
        DeclarativeLifecyclePolicy {
          funding_threshold: Some(500),
          max_cycles: Some(2),
        },
        250
      ))
    );

    assert_ok!(Actors::clear_declarative_lifecycle(actor_id));
    assert_eq!(Actors::actor_declarative_lifecycle(actor_id), None);
    let cleared = hold_breakdown(actor_id);
    assert_eq!(cleared.declarative_lifecycle, 0);
    assert_eq!(
      hold_total(&cleared),
      before,
      "removal releases the companion component exactly once"
    );
  });
}

#[test]
fn declarative_owner_refusal_is_atomic_including_the_hold() {
  new_test_ext().execute_with(|| {
    let actor_id = create_user_with(
      ALICE,
      Mutability::Mutable,
      manual_schedule(),
      None,
      inert_contract_steps(),
    );
    let before = fixture_storage_root();
    set_declarative_lifecycle_gate(false);

    assert_noop!(
      Actors::set_declarative_lifecycle(actor_id, 250, declarative_policy()),
      Error::<Test>::DeclarativeLifecycleUnavailable
    );
    assert_noop!(
      Actors::enter_declarative_closing(actor_id, DeclarativeTerminalReason::OwnerInitiated),
      Error::<Test>::DeclarativeLifecycleUnavailable
    );
    assert_eq!(
      fixture_storage_root(),
      before,
      "refusals are storage-neutral"
    );
    assert_eq!(Actors::actor_declarative_lifecycle(actor_id), None);
    set_declarative_lifecycle_gate(true);

    // A System Actor can never own the profile, and the refusal keeps the hold untouched.
    let system_id = create_system_with(CHARLIE, manual_schedule(), None, inert_contract_steps());
    let system_before = fixture_storage_root();
    assert_noop!(
      Actors::set_declarative_lifecycle(system_id, 0, declarative_policy()),
      Error::<Test>::DeclarativeLifecycleInvariant
    );
    assert_eq!(fixture_storage_root(), system_before);
  });
}

#[test]
fn policy_update_refuses_to_orphan_an_open_cycle_reservation() {
  new_test_ext().execute_with(|| {
    let actor_id = create_user_with(
      ALICE,
      Mutability::Mutable,
      manual_schedule(),
      None,
      inert_contract_steps(),
    );
    let mut reserved = declarative_state(declarative_policy(), 250);
    reserved.cycle_fee_reservation = 100;
    crate::ActorDeclarativeLifecycles::<Test>::insert(actor_id, reserved);
    let before = fixture_storage_root();

    // The host's lower-level helpers must not bypass the policy owner's backing check.
    assert_noop!(
      Actors::put_declarative_lifecycle_state(
        actor_id,
        declarative_state(declarative_policy(), 250)
      ),
      Error::<Test>::DeclarativeLifecycleInvariant
    );
    assert_noop!(
      Actors::remove_declarative_lifecycle_state(actor_id),
      Error::<Test>::DeclarativeLifecycleInvariant
    );
    assert_noop!(
      Actors::set_declarative_lifecycle(actor_id, 250, declarative_policy()),
      Error::<Test>::DeclarativeLifecycleInvariant
    );
    assert_noop!(
      Actors::clear_declarative_lifecycle(actor_id),
      Error::<Test>::DeclarativeLifecycleInvariant
    );
    assert_eq!(
      fixture_storage_root(),
      before,
      "refusals are storage-neutral"
    );

    // Once the Cycle exits, the replacement commits with a cleared reservation.
    let mut released = declarative_state(declarative_policy(), 250);
    released.cycle_fee_reservation = 0;
    crate::ActorDeclarativeLifecycles::<Test>::insert(actor_id, released);
    assert_ok!(Actors::set_declarative_lifecycle(
      actor_id,
      250,
      DeclarativeLifecyclePolicy {
        funding_threshold: Some(500),
        max_cycles: Some(1),
      }
    ));
    let replaced = Actors::actor_declarative_lifecycle(actor_id).expect("sidecar present");
    assert_eq!(replaced.cycle_fee_reservation, 0);
    assert_eq!(replaced.policy.max_cycles, Some(1));
  });
}

#[test]
fn committed_closing_is_irreversible_and_preserves_close_backing() {
  new_test_ext().execute_with(|| {
    let actor_id = create_user_with(
      ALICE,
      Mutability::Mutable,
      manual_schedule(),
      None,
      inert_contract_steps(),
    );
    publish_live_service(actor_id);
    let service_before = crate::ServiceNodes::<Test>::contains_key(actor_id);
    assert!(
      service_before,
      "fixture must own a Service membership so the cleanup-only rewrite is exercised"
    );
    assert_ok!(Actors::set_declarative_lifecycle(
      actor_id,
      250,
      declarative_policy()
    ));
    // Fund a live Cycle reservation the exit must return.
    let mut with_reservation =
      Actors::actor_declarative_lifecycle(actor_id).expect("sidecar present");
    with_reservation.cycle_fee_reservation = 400;
    crate::ActorDeclarativeLifecycles::<Test>::insert(actor_id, with_reservation);
    let held_before = hold_breakdown(actor_id);

    assert_ok!(Actors::enter_declarative_closing(
      actor_id,
      DeclarativeTerminalReason::FundingThresholdCrossed
    ));
    let closing = Actors::actor_declarative_lifecycle(actor_id).expect("sidecar retained");
    assert_eq!(
      closing.closing_intent,
      Some(DeclarativeTerminalReason::FundingThresholdCrossed)
    );
    assert_eq!(
      closing.cycle_fee_reservation, 0,
      "a committed exit returns the whole Cycle reservation"
    );
    assert_eq!(
      closing.close_backing_reserve, 250,
      "Close backing stays protected until final cleanup"
    );
    assert_eq!(
      hold_breakdown(actor_id),
      held_before,
      "the retained sidecar keeps its hold until final cleanup"
    );
    if service_before {
      let node = crate::ServiceNodes::<Test>::get(actor_id).expect("membership retained");
      assert!(
        node.kind.is_cleanup_only(),
        "final Close keeps its exact ring position as cleanup-only Closing"
      );
      let process = Actors::actor_processes(actor_id).expect("process retained");
      assert_eq!(
        process.residence,
        Some(crate::ProcessResidence::Service(
          ServiceResidenceKind::Closing
        )),
        "the process residence agrees with its cleanup-only membership"
      );
    }

    // Irreversible: no re-entry, no policy change, no second intent.
    assert_noop!(
      Actors::enter_declarative_closing(actor_id, DeclarativeTerminalReason::OwnerInitiated),
      Error::<Test>::DeclarativeLifecycleInvariant
    );
    assert_noop!(
      Actors::set_declarative_lifecycle(actor_id, 250, declarative_policy()),
      Error::<Test>::DeclarativeLifecycleInvariant
    );
    assert_noop!(
      Actors::clear_declarative_lifecycle(actor_id),
      Error::<Test>::DeclarativeLifecycleInvariant
    );
    assert_eq!(
      Actors::actor_declarative_lifecycle(actor_id)
        .expect("sidecar retained")
        .closing_intent,
      Some(DeclarativeTerminalReason::FundingThresholdCrossed)
    );
  });
}

#[test]
fn final_close_releases_the_sidecar_and_its_hold_exactly_once() {
  new_test_ext().execute_with(|| {
    let actor_id = create_user_with(
      ALICE,
      Mutability::Mutable,
      manual_schedule(),
      None,
      inert_contract_steps(),
    );
    let baseline = hold_total(&hold_breakdown(actor_id));
    assert!(!crate::ServiceNodes::<Test>::contains_key(actor_id));
    assert_ok!(Actors::set_declarative_lifecycle(
      actor_id,
      250,
      declarative_policy()
    ));
    let component = hold_breakdown(actor_id).declarative_lifecycle;
    assert!(component > 0);
    assert_ok!(Actors::enter_declarative_closing(
      actor_id,
      DeclarativeTerminalReason::OwnerInitiated
    ));
    assert!(
      Actors::actor_declarative_lifecycle(actor_id).is_some(),
      "the sidecar survives until final cleanup"
    );

    assert_noop!(
      Actors::close_actor(RuntimeOrigin::signed(ALICE), actor_id),
      Error::<Test>::DeclarativeLifecycleInvariant
    );
    assert_eq!(crate::ServiceHeader::<Test>::get().count, 1);
    let mut same_block = WeightMeter::with_limit(Weight::MAX);
    assert_eq!(
      Actors::service_canonical_round_head(&mut same_block, 1),
      Ok(crate::ServiceRoundEncounter::Closed)
    );
    System::set_block_number(2);
    let mut meter = WeightMeter::with_limit(Weight::MAX);
    assert_eq!(
      Actors::service_canonical_round_head(&mut meter, 2),
      Ok(crate::ServiceRoundEncounter::TerminallyClosed(
        CloseReason::OwnerInitiated
      ))
    );
    assert_eq!(
      Actors::actor_declarative_lifecycle(actor_id),
      None,
      "final Close retires the sidecar"
    );
    assert_eq!(
      Actors::actor_state_hold(actor_id),
      None,
      "final Close releases the whole hold, including the companion component"
    );
    // Re-close cannot double-release: the identity is gone.
    assert_noop!(
      Actors::close_actor(RuntimeOrigin::signed(ALICE), actor_id),
      Error::<Test>::ActorNotFound
    );
    // A fresh Actor reusing the same slot starts without a companion key or component.
    let fresh_id = create_user_with(
      ALICE,
      Mutability::Mutable,
      manual_schedule(),
      None,
      inert_contract_steps(),
    );
    assert_eq!(Actors::actor_declarative_lifecycle(fresh_id), None);
    assert_eq!(hold_breakdown(fresh_id).declarative_lifecycle, 0);
    assert_eq!(hold_total(&hold_breakdown(fresh_id)), baseline);
  });
}

// Temporal Triggers and schedule windows are mutually exclusive at admission.
fn scheduled_closing_source(temporal: bool) -> ActorId {
  System::set_block_number(1);
  let id = create_user_with(
    ALICE,
    Mutability::Mutable,
    if temporal {
      timer_schedule(20)
    } else {
      manual_schedule()
    },
    (!temporal).then_some(ScheduleWindow { start: 1, end: 101 }),
    inert_contract_steps(),
  );
  assert_ok!(Actors::set_declarative_lifecycle(
    id,
    250,
    declarative_policy()
  ));
  assert!(!crate::ServiceNodes::<Test>::contains_key(id));
  assert_eq!(crate::DeadlineHandles::<Test>::contains_key(id), !temporal);
  assert_eq!(
    crate::TriggerDeadlineHandles::<Test>::contains_key(id),
    temporal
  );
  #[cfg(feature = "try-runtime")]
  assert_ok!(Actors::do_try_state());
  id
}

#[test]
fn closing_replaces_each_deadline_at_the_tail_without_cutting_the_round() {
  for temporal in [false, true] {
    new_test_ext().execute_with(|| {
      let id = scheduled_closing_source(temporal);
      let peer = create_user_with(
        BOB,
        Mutability::Mutable,
        manual_schedule(),
        None,
        inert_contract_steps(),
      );
      publish_live_service(peer);
      let head = crate::ServiceHeader::<Test>::get().cursor.unwrap();
      let source = Actors::actor_processes(id).unwrap();
      let held = hold_breakdown(id);
      System::set_block_number(2);
      assert_ok!(Actors::enter_declarative_closing(
        id,
        DeclarativeTerminalReason::OwnerInitiated
      ));
      let header = crate::ServiceHeader::<Test>::get();
      assert_eq!((header.count, header.cursor), (2, Some(head)));
      let node = crate::ServiceNodes::<Test>::get(id).unwrap();
      assert_eq!((node.previous, node.next), (head, head));
      assert_eq!(node.generation, source.generation);
      assert_eq!(node.kind, ServiceResidenceKind::Closing);
      assert_eq!((node.last_considered, node.eligible_from), (2, 3));
      let ActorEligibility::Active(view) = Actors::actor_eligibility(id).unwrap() else {
        panic!("cleanup is still an Active obligation");
      };
      assert_eq!(
        view.eligibility.terminal_reason,
        Some(CloseReason::OwnerInitiated)
      );
      assert_eq!(
        view.residence,
        crate::ActorActivationResidence::Service(ServiceResidenceKind::Closing)
      );
      assert_eq!(hold_breakdown(id), held);
      assert!(!crate::DeadlineHandles::<Test>::contains_key(id));
      assert!(!crate::TriggerDeadlineHandles::<Test>::contains_key(id));
      #[cfg(feature = "try-runtime")]
      assert_ok!(Actors::do_try_state());
      let mut meter = WeightMeter::with_limit(Weight::MAX);
      assert_eq!(
        Actors::service_canonical_round_head(&mut meter, 2),
        Ok(crate::ServiceRoundEncounter::NoWork(head))
      );
      assert_eq!(
        Actors::service_canonical_round_head(&mut meter, 2),
        Ok(crate::ServiceRoundEncounter::Closed)
      );
      System::set_block_number(3);
      assert_eq!(
        Actors::service_canonical_round_head(&mut meter, 3),
        Ok(crate::ServiceRoundEncounter::TerminallyClosed(
          CloseReason::OwnerInitiated
        ))
      );
      assert_eq!(crate::ServiceHeader::<Test>::get().cursor, Some(head));
      assert_eq!(Actors::actor_state_hold(id), None);
      #[cfg(feature = "try-runtime")]
      assert_ok!(Actors::do_try_state());
    });
  }
}

fn paid_deadline_source(owner: AccountId) -> ActorId {
  let id = create_user_with(
    owner,
    Mutability::Mutable,
    manual_schedule(),
    Some(ScheduleWindow {
      start: 10,
      end: 110,
    }),
    inert_contract_steps(),
  );
  assert_ok!(Actors::set_declarative_lifecycle(
    id,
    250,
    declarative_policy()
  ));
  let sink = native_balance(&TestFeeSink::get());
  let balance = native_balance(&sovereign_account(id));
  let fee = manual_trigger_fee();
  assert!(fee > 0);
  assert_ok!(Actors::manual_trigger(RuntimeOrigin::signed(owner), id));
  assert_eq!(native_balance(&TestFeeSink::get()), sink + fee);
  assert_eq!(native_balance(&sovereign_account(id)), balance - fee);
  assert!(Actors::pending_signal(id));
  assert_eq!(scheduled_wakeup_block(id), Some(10));
  assert!(!crate::ServiceNodes::<Test>::contains_key(id));
  assert!(Actors::actor_run_state(id).is_none());
  id
}

#[test]
fn closing_peer_can_delay_eligible_cleanup_without_releasing_its_backing() {
  use crate::{ServiceRoundEncounter, ServiceRoundError};
  use polkadot_sdk::frame_support::traits::fungible::InspectHold;

  let inspection = closing_inspection();
  let complete = inspection
    .checked_add(&Actors::close_cleanup_weight_upper())
    .unwrap();
  for deficit in [
    Weight::zero(),
    Weight::from_parts(1, 0),
    Weight::from_parts(0, 1),
  ] {
    new_test_ext().execute_with(|| {
      System::set_block_number(1);
      let peer = paid_deadline_source(BOB);
      let target = paid_deadline_source(ALICE);
      let held = hold_breakdown(target);
      let reason: RuntimeHoldReason = crate::HoldReason::ActorState.into();
      let backing = || Balances::balance_on_hold(&reason, &ALICE);
      assert!(held.declarative_lifecycle > 0);
      assert_eq!(backing(), hold_total(&held));
      let fees = fee_collections();
      System::set_block_number(2);
      for id in [peer, target] {
        assert_ok!(Actors::enter_declarative_closing(
          id,
          DeclarativeTerminalReason::OwnerInitiated
        ));
        assert_eq!(
          crate::ServiceNodes::<Test>::get(id).unwrap().eligible_from,
          3
        );
      }
      let head = || crate::ServiceHeader::<Test>::get().cursor.unwrap().actor_id;
      let closed = || {
        System::events()
          .into_iter()
          .filter_map(|record| match record.event {
            RuntimeEvent::Actors(Event::ActorClosed {
              actor_id,
              reason: CloseReason::OwnerInitiated,
            }) => Some(actor_id),
            _ => None,
          })
          .collect::<Vec<_>>()
      };
      let close = ServiceRoundEncounter::TerminallyClosed(CloseReason::OwnerInitiated);
      System::set_block_number(3);
      let remaining = complete.checked_sub(&deficit).unwrap();
      let mut meter = WeightMeter::with_limit(complete.checked_add(&remaining).unwrap());
      assert_eq!(head(), peer);
      assert_eq!(
        Actors::service_canonical_round_head(&mut meter, 3),
        Ok(close)
      );
      assert_eq!(meter.remaining(), remaining);
      assert_eq!(closed(), vec![peer]);
      assert_eq!(Balances::balance_on_hold(&reason, &BOB), 0);
      assert_eq!(head(), target);
      assert_eq!(backing(), hold_total(&held));
      if deficit != Weight::zero() {
        let before = fixture_storage_root();
        assert_eq!(
          Actors::service_canonical_round_head(&mut meter, 3),
          Err(ServiceRoundError::InsufficientWeight)
        );
        assert_eq!(meter.consumed(), complete.checked_add(&inspection).unwrap());
        assert_eq!(fixture_storage_root(), before);
        assert_eq!(head(), target);
        assert_eq!(backing(), hold_total(&held));
        assert_eq!(
          Actors::actor_declarative_lifecycle(target)
            .unwrap()
            .close_backing_reserve,
          250
        );
        System::set_block_number(4);
        meter = WeightMeter::with_limit(complete);
      }
      let now = System::block_number();
      assert_eq!(
        Actors::service_canonical_round_head(&mut meter, now),
        Ok(close)
      );
      assert_eq!(meter.remaining(), Weight::zero());
      assert_eq!(backing(), 0);
      assert_eq!(Actors::actor_state_hold(target), None);
      assert_eq!(Actors::actor_declarative_lifecycle(target), None);
      assert_eq!(crate::ServiceHeader::<Test>::get().count, 0);
      System::set_block_number(now + 1);
      let mut next = WeightMeter::with_limit(Weight::MAX);
      assert_eq!(
        Actors::service_canonical_round_head(&mut next, now + 1),
        Ok(ServiceRoundEncounter::Empty)
      );
      assert_eq!(closed(), vec![peer, target]);
      assert_eq!(backing(), 0);
      assert_eq!(fee_collections(), fees);
      #[cfg(feature = "try-runtime")]
      assert_ok!(Actors::do_try_state());
    });
  }
}

#[test]
fn paid_deadline_closing_retires_only_its_latch_and_never_recharges_the_trigger() {
  new_test_ext().execute_with(|| {
    System::set_block_number(1);
    let id = paid_deadline_source(ALICE);
    let peer = paid_deadline_source(BOB);
    let source = crate::DeadlineHandles::<Test>::get(id).unwrap();
    let other = crate::DeadlineHandles::<Test>::get(peer).unwrap();
    assert_eq!(source.key, other.key);
    let held = hold_breakdown(id);
    let sovereign = sovereign_account(id);
    let receipts = || {
      (
        native_balance(&sovereign),
        native_balance(&TestFeeSink::get()),
        fee_collections(),
      )
    };
    let paid = receipts();
    System::set_block_number(2);
    assert_ok!(Actors::enter_declarative_closing(
      id,
      DeclarativeTerminalReason::OwnerInitiated
    ));
    assert_eq!(receipts(), paid);
    assert!(!Actors::pending_signal(id));
    assert_eq!(scheduled_wakeup_block(id), None);
    assert_eq!(Actors::actor_identity(id).unwrap().cycle_nonce, 0);
    assert_eq!(hold_breakdown(id), held);
    assert_eq!(crate::DeadlineHandles::<Test>::get(peer), Some(other));
    assert_eq!(
      crate::DeadlineHeaders::<Test>::get(other.key)
        .unwrap()
        .count,
      1
    );
    assert_eq!(
      crate::ServiceHeader::<Test>::get().cursor,
      Some(source.actor)
    );
    assert_eq!(crate::ServiceHeader::<Test>::get().count, 1);
    #[cfg(feature = "try-runtime")]
    assert_ok!(Actors::do_try_state());
    let mut meter = WeightMeter::with_limit(Weight::MAX);
    assert_eq!(
      Actors::service_canonical_round_head(&mut meter, 2),
      Ok(crate::ServiceRoundEncounter::Closed)
    );
    System::set_block_number(3);
    assert_eq!(
      Actors::service_canonical_round_head(&mut meter, 3),
      Ok(crate::ServiceRoundEncounter::TerminallyClosed(
        CloseReason::OwnerInitiated
      ))
    );
    assert_eq!(Actors::actor_state_hold(id), None);
    assert_eq!(crate::ServiceHeader::<Test>::get().count, 0);
    System::set_block_number(10);
    assert_eq!(
      Actors::return_next_due_block_deadline_to_service(ServiceResidenceKind::Pending, 10),
      Ok(other.actor)
    );
    assert_eq!(
      crate::ServiceHeader::<Test>::get().cursor,
      Some(other.actor)
    );
    assert!(Actors::pending_signal(peer));
    assert!(!crate::ServiceNodes::<Test>::contains_key(id));
    assert_eq!(receipts(), paid);
    #[cfg(feature = "try-runtime")]
    assert_ok!(Actors::do_try_state());
  });
}

#[test]
fn paid_deadline_closing_rejects_a_stale_generation_before_detachment() {
  new_test_ext().execute_with(|| {
    System::set_block_number(1);
    let id = paid_deadline_source(ALICE);
    let paid = fee_collections();
    crate::DeadlineHandles::<Test>::mutate(id, |handle| {
      handle.as_mut().unwrap().actor.generation += 1;
    });
    System::set_block_number(2);
    assert_noop!(
      Actors::enter_declarative_closing(id, DeclarativeTerminalReason::OwnerInitiated),
      Error::<Test>::ActorInvariant
    );
    assert_eq!(fee_collections(), paid);
    assert!(Actors::actor_hot(id).unwrap().pending_signal);
  });
}

#[test]
fn paid_deadline_closing_rollback_preserves_the_original_latch_and_payment() {
  new_test_ext().execute_with(|| {
    System::set_block_number(1);
    let id = paid_deadline_source(ALICE);
    let original = crate::DeadlineHandles::<Test>::get(id).unwrap();
    let paid = fee_collections();
    // B+1 overflow refuses the append after the previous publication has been detached.
    System::set_block_number(u64::MAX);
    assert_noop!(
      Actors::enter_declarative_closing(id, DeclarativeTerminalReason::OwnerInitiated),
      Error::<Test>::ActorInvariant
    );
    assert_eq!(crate::DeadlineHandles::<Test>::get(id), Some(original));
    assert!(Actors::pending_signal(id));
    assert_eq!(fee_collections(), paid);
  });
}

#[test]
fn closing_append_overflow_restores_the_deadline_and_uncommitted_source() {
  for temporal in [false, true] {
    new_test_ext().execute_with(|| {
      let id = scheduled_closing_source(temporal);
      System::set_block_number(u64::MAX);
      assert_noop!(
        Actors::enter_declarative_closing(id, DeclarativeTerminalReason::OwnerInitiated),
        Error::<Test>::ActorInvariant
      );
      assert!(
        Actors::actor_declarative_lifecycle(id)
          .unwrap()
          .closing_intent
          .is_none()
      );
      assert_eq!(crate::DeadlineHandles::<Test>::contains_key(id), !temporal);
      assert_eq!(
        crate::TriggerDeadlineHandles::<Test>::contains_key(id),
        temporal
      );
    });
  }
}

#[cfg(feature = "try-runtime")]
mod try_state_closing_agreement {
  use super::*;

  #[test]
  fn try_state_rejects_an_intent_without_a_cleanup_member() {
    new_test_ext().execute_with(|| {
      let id = scheduled_closing_source(false);
      crate::ActorDeclarativeLifecycles::<Test>::mutate(id, |state| {
        state.as_mut().unwrap().closing_intent = Some(DeclarativeTerminalReason::OwnerInitiated);
      });
      assert!(Actors::do_try_state().is_err());
    });
  }

  #[test]
  fn cleanup_without_its_sidecar_refuses_service_and_fails_try_state() {
    new_test_ext().execute_with(|| {
      let id = scheduled_closing_source(true);
      assert_ok!(Actors::enter_declarative_closing(
        id,
        DeclarativeTerminalReason::OwnerInitiated
      ));
      crate::ActorDeclarativeLifecycles::<Test>::remove(id);
      assert!(Actors::do_try_state().is_err());
      assert_eq!(
        Actors::actor_eligibility(id),
        Err(ActorClassificationError::ActorInvariant)
      );
      System::set_block_number(2);
      let before = fixture_storage_root();
      let mut meter = WeightMeter::with_limit(Weight::MAX);
      assert_eq!(
        Actors::service_canonical_round_head(&mut meter, 2),
        Err(crate::ServiceRoundError::ProcessResidenceMismatch)
      );
      assert_eq!(fixture_storage_root(), before);
    });
  }

  #[test]
  fn try_state_rejects_relatched_cleanup() {
    new_test_ext().execute_with(|| {
      let (id, _, _) = arm_declarative_boundary_fixture(Some(1_000_000));
      commit_declarative_closing(id);
      assert_ok!(Actors::do_try_state());
      crate::ActorSemanticStates::<Test>::mutate(id, |state| {
        let Some(crate::ActorSemanticState::Active(record)) = state else {
          panic!("active")
        };
        record.hot.pending_signal = true;
      });
      assert!(Actors::do_try_state().is_err());
    });
  }

  #[test]
  fn try_state_ties_cleanup_only_membership_to_the_committed_intent() {
    new_test_ext().execute_with(|| {
      let actor_id = create_user_with(
        ALICE,
        Mutability::Mutable,
        manual_schedule(),
        None,
        inert_contract_steps(),
      );
      publish_live_service(actor_id);
      assert_ok!(Actors::set_declarative_lifecycle(
        actor_id,
        250,
        declarative_policy()
      ));
      // Live membership without a committed intent is the ordinary admitted shape.
      assert_ok!(Actors::do_try_state());

      assert_ok!(Actors::enter_declarative_closing(
        actor_id,
        DeclarativeTerminalReason::WindowExpired
      ));
      // Cleanup-only membership with a committed intent agrees.
      assert_ok!(Actors::do_try_state());

      // A live membership under a committed intent is refused.
      let mut node = crate::ServiceNodes::<Test>::get(actor_id).expect("membership retained");
      node.kind = ServiceResidenceKind::Live;
      crate::ServiceNodes::<Test>::insert(actor_id, node);
      assert!(Actors::do_try_state().is_err());
    });
  }
}

// --- Cohort 4: real Service boundary wiring ---

fn arm_declarative_boundary_fixture(
  threshold: Option<Balance>,
) -> (
  ActorId,
  crate::ActorRef,
  crate::ActorStateHoldBreakdownOf<Test>,
) {
  System::set_block_number(1);
  let actor_id = create_user_with(
    ALICE,
    Mutability::Mutable,
    manual_schedule(),
    None,
    inert_contract_steps(),
  );
  publish_live_service(actor_id);
  // Fund the sovereign well above any configured threshold so installation takes an armed
  // baseline; the later depletion is therefore a true downward crossing.
  let sovereign = sovereign_account(actor_id);
  assert_ok!(MockAssetOps::mint(
    &sovereign,
    TestAsset::Native,
    10_000_000_000
  ));
  assert_ok!(Actors::set_declarative_lifecycle(
    actor_id,
    250,
    DeclarativeLifecyclePolicy {
      funding_threshold: threshold,
      max_cycles: None,
    },
  ));
  let held = hold_breakdown(actor_id);
  // Arm the paid readiness latch while the sovereign can still pay its Trigger fee, then remove
  // every unit so the pre-Opening Cycle is unaffordable and an armed threshold truly crosses.
  assert_ok!(Actors::manual_trigger(
    RuntimeOrigin::signed(ALICE),
    actor_id
  ));
  let balance = MockAssetOps::balance(&sovereign, TestAsset::Native);
  deplete_user_sovereign(actor_id, balance);
  let generation = crate::ServiceNodes::<Test>::get(actor_id)
    .expect("fixture owns a Service membership")
    .generation;
  (
    actor_id,
    crate::ActorRef {
      actor_id,
      generation,
    },
    held,
  )
}

fn assert_cycle_limit_cleanup(id: ActorId, now: u64) {
  let state = Actors::actor_declarative_lifecycle(id).expect("intent retains the Actor");
  assert_eq!(
    state.closing_intent,
    Some(DeclarativeTerminalReason::AutoCloseNonceReached)
  );
  assert_eq!(state.close_backing_reserve, 250);
  assert_eq!(state.cycle_fee_reservation, 0);
  assert_eq!(
    state.cycle_limit_nonce,
    Some(Actors::actor_identity(id).unwrap().cycle_nonce)
  );
  assert!(!Actors::pending_signal(id));
  assert!(Actors::actor_run_state(id).is_none());
  let node = crate::ServiceNodes::<Test>::get(id).unwrap();
  assert_eq!(node.kind, ServiceResidenceKind::Closing);
  assert_eq!((node.last_considered, node.eligible_from), (now, now + 1));
  assert_eq!(
    Actors::actor_processes(id).unwrap().last_attempted,
    Some(now)
  );
  assert!(!has_actor_event(
    |e| matches!(e, Event::ActorClosed { actor_id, .. } if *actor_id == id)
  ));
  #[cfg(feature = "try-runtime")]
  assert_ok!(Actors::do_try_state());
}

#[test]
fn cycle_limit_zero_step_publishes_at_n_not_before_and_closes_without_another_trigger() {
  new_test_ext().execute_with(|| {
    System::set_block_number(1);
    let id = create_user_with(ALICE, Mutability::Mutable, manual_schedule(), None, BoundedVec::default());
    fund_native(id, 10_000_000_000);
    assert_ok!(Actors::set_declarative_lifecycle(id, 250, cycle_limit_policy(2)));
    assert_ok!(Actors::manual_trigger(RuntimeOrigin::signed(ALICE), id));
    run_canonical_block_at(2, Weight::MAX);
    assert_eq!(Actors::actor_identity(id).unwrap().cycle_nonce, 1);
    assert_eq!(Actors::actor_declarative_lifecycle(id).unwrap().closing_intent, None);
    System::set_block_number(3);
    assert_ok!(Actors::manual_trigger(RuntimeOrigin::signed(ALICE), id));
    run_canonical_block_at(4, Weight::MAX);
    assert_cycle_limit_cleanup(id, 4);
    let fees = fee_collections();
    run_canonical_block_at(5, Weight::MAX);
    assert_eq!(fee_collections(), fees);
    assert_eq!(Actors::actor_identity(id), None);
    assert_eq!(Actors::actor_state_hold(id), None);
    assert!(has_actor_event(|e| matches!(e, Event::ActorClosed { actor_id, reason: CloseReason::AutoCloseNonceReached } if *actor_id == id)));
  });
}

#[test]
fn cycle_limit_counts_skipped_stopped_and_aborted_summaries() {
  for (steps, expected) in [
    (inert_contract_steps(), CycleResult::Completed),
    (
      contract_steps_with_step(make_step(Task::StopCycle)),
      CycleResult::Completed,
    ),
    (transfer_contract_steps(BOB, 10), CycleResult::Failed),
  ] {
    new_test_ext().execute_with(|| {
      System::set_block_number(1);
      let id = create_user_with(ALICE, Mutability::Mutable, manual_schedule(), None, steps);
      fund_native(id, 10_000_000_000);
      assert_ok!(Actors::set_declarative_lifecycle(
        id,
        250,
        cycle_limit_policy(1)
      ));
      assert_ok!(Actors::manual_trigger(RuntimeOrigin::signed(ALICE), id));
      set_fail_transfer_to(Some(BOB));
      let before = native_balance(&BOB);
      run_canonical_block_at(2, Weight::MAX);
      assert_eq!(native_balance(&BOB), before);
      assert_cycle_limit_cleanup(id, 2);
      let summaries = System::events()
        .into_iter()
        .filter_map(|record| match record.event {
          RuntimeEvent::Actors(Event::CycleSummary {
            actor_id,
            cycle_nonce,
            result,
            ..
          }) if actor_id == id => Some((cycle_nonce, result)),
          _ => None,
        })
        .collect::<Vec<_>>();
      assert_eq!(summaries, vec![(1, expected)]);
    });
  }
}

#[test]
fn cycle_limit_zero_step_requires_the_complete_intent_allowance_on_both_axes() {
  use crate::{DeclarativeLifecycleGate, ServiceRoundEncounter, ServiceRoundError, WeightInfo};
  new_test_ext().execute_with(|| {
    System::set_block_number(1);
    let id = create_user_with(
      ALICE,
      Mutability::Mutable,
      manual_schedule(),
      None,
      BoundedVec::default(),
    );
    fund_native(id, 10_000_000_000);
    assert_ok!(Actors::set_declarative_lifecycle(
      id,
      250,
      cycle_limit_policy(1)
    ));
    assert_ok!(Actors::manual_trigger(RuntimeOrigin::signed(ALICE), id));
    let actor = Actors::load_actor_ref(id).unwrap();
    System::set_block_number(2);
    let suffix = TestWeightInfo::service_round_admit_eligible()
      .max(TestWeightInfo::service_member_retire_interior())
      .max(TestWeightInfo::service_member_retire_pair_cursor())
      .max(TestWeightInfo::service_member_retire_singleton());
    let complete = closing_inspection()
      .checked_add(&TestWeightInfo::scheduler_inner_zero_step_complete())
      .unwrap()
      .checked_add(&suffix)
      .unwrap()
      .checked_add(&MockDeclarativeLifecycleGate::closing_intent_control().unwrap())
      .unwrap();
    let before = fixture_storage_root();
    let fees = fee_collections();
    for deficit in [Weight::from_parts(1, 0), Weight::from_parts(0, 1)] {
      let mut meter = WeightMeter::with_limit(complete.checked_sub(&deficit).unwrap());
      assert_eq!(
        Actors::service_canonical_round_head(&mut meter, 2),
        Err(ServiceRoundError::InsufficientWeight)
      );
      assert_eq!(meter.consumed(), closing_inspection());
      assert_eq!(fixture_storage_root(), before);
      assert_eq!(fee_collections(), fees);
    }
    let mut meter = WeightMeter::with_limit(complete);
    assert_eq!(
      Actors::service_canonical_round_head(&mut meter, 2),
      Ok(ServiceRoundEncounter::Eligible(actor))
    );
    assert_eq!(meter.consumed(), complete);
    assert_cycle_limit_cleanup(id, 2);
  });
}

#[test]
fn cycle_limit_late_action_fee_refusal_restores_the_paid_latch_and_summary_source() {
  new_test_ext().execute_with(|| {
    System::set_block_number(1);
    let id = create_user_with(
      ALICE,
      Mutability::Mutable,
      manual_schedule(),
      None,
      transfer_contract_steps(BOB, 10),
    );
    fund_native(id, 10_000_000_000);
    assert_ok!(Actors::set_declarative_lifecycle(
      id,
      250,
      cycle_limit_policy(1)
    ));
    assert_ok!(Actors::manual_trigger(RuntimeOrigin::signed(ALICE), id));
    let actor = Actors::load_actor_ref(id).unwrap();
    let bob = native_balance(&BOB);
    System::set_block_number(2);
    // Opening pays first; only the final Action collector refuses after provisional placement.
    set_fee_collection_hook(|| set_fail_fee_sink_transfer(true));
    let before = fixture_storage_root();
    let calls = fee_collections().len();
    let mut meter = WeightMeter::with_limit(Weight::MAX);
    assert_eq!(
      Actors::service_canonical_round_head(&mut meter, 2),
      Err(crate::ServiceRoundError::FeeCollection)
    );
    set_fail_fee_sink_transfer(false);
    assert_eq!(fee_collections().len(), calls + 2);
    assert_eq!(fixture_storage_root(), before);
    assert_eq!(native_balance(&BOB), bob);
    assert!(Actors::pending_signal(id));
    assert_eq!(
      Actors::actor_declarative_lifecycle(id)
        .unwrap()
        .closing_intent,
      None
    );
    System::set_block_number(3);
    let mut next = WeightMeter::with_limit(Weight::MAX);
    assert_eq!(
      Actors::service_canonical_round_head(&mut next, 3),
      Ok(crate::ServiceRoundEncounter::Eligible(actor))
    );
    assert_eq!(native_balance(&BOB), bob + 10);
    assert_cycle_limit_cleanup(id, 3);
  });
}

fn cycle_limit_policy(n: u64) -> DeclarativeLifecyclePolicy<Balance> {
  DeclarativeLifecyclePolicy {
    funding_threshold: None,
    max_cycles: Some(n),
  }
}

#[test]
fn cycle_limit_installed_after_a_completed_cycle_still_allows_the_next_cycle() {
  new_test_ext().execute_with(|| {
    System::set_block_number(1);
    let id = create_user_with(
      ALICE,
      Mutability::Mutable,
      manual_schedule(),
      None,
      transfer_contract_steps(BOB, 10),
    );
    fund_native(id, 10_000_000_000);
    let before = native_balance(&BOB);
    assert_ok!(Actors::manual_trigger(RuntimeOrigin::signed(ALICE), id));
    run_canonical_block_at(2, Weight::MAX);
    assert_eq!(Actors::actor_identity(id).unwrap().cycle_nonce, 1);
    assert_eq!(native_balance(&BOB), before + 10);
    System::set_block_number(3);
    assert_ok!(Actors::set_declarative_lifecycle(
      id,
      250,
      cycle_limit_policy(1)
    ));
    assert_ok!(Actors::manual_trigger(RuntimeOrigin::signed(ALICE), id));
    run_canonical_block_at(4, Weight::MAX);
    assert_eq!(native_balance(&BOB), before + 20);
    assert_eq!(Actors::actor_identity(id).unwrap().cycle_nonce, 2);
    assert_cycle_limit_cleanup(id, 4);
    assert!(has_actor_event(|event| {
      matches!(event, Event::CycleSummary {
        actor_id, cycle_nonce: 2, result: CycleResult::Completed, ..
      } if *actor_id == id)
    }));
  });
}

#[test]
fn cycle_limit_replacement_binds_once_and_preserves_the_authored_count() {
  new_test_ext().execute_with(|| {
    let id = create_user_with(
      ALICE,
      Mutability::Mutable,
      manual_schedule(),
      None,
      inert_contract_steps(),
    );
    set_actor_cycle_nonce_coherent(id, 40);
    let read = || Actors::actor_declarative_lifecycle(id).unwrap();
    let policy = cycle_limit_policy(5);
    assert_ok!(Actors::set_declarative_lifecycle(id, 250, policy));
    assert_eq!(
      (read().policy, read().cycle_limit_nonce),
      (policy, Some(45))
    );
    let held = hold_breakdown(id);

    // Advance the prepared identity, not the policy. Exact reapplication cannot renew N.
    set_actor_cycle_nonce_coherent(id, 42);
    let root = fixture_storage_root();
    assert_ok!(Actors::set_declarative_lifecycle(id, 250, policy));
    assert_eq!(fixture_storage_root(), root);
    let changed = cycle_limit_policy(2);
    assert_ok!(Actors::set_declarative_lifecycle(id, 250, changed));
    assert_eq!(
      (read().policy, read().cycle_limit_nonce),
      (changed, Some(44))
    );
    assert_eq!(hold_breakdown(id), held);
    let encoded = read().encode();
    assert!(encoded.len() <= crate::DeclarativeLifecycleStateOf::<Test>::max_encoded_len());
    assert_eq!(
      crate::DeclarativeLifecycleStateOf::<Test>::decode(&mut &encoded[..]).unwrap(),
      read()
    );
    #[cfg(feature = "try-runtime")]
    assert_ok!(Actors::do_try_state());

    // A lower-level caller also supplies only N; a forged absolute target has no authority.
    let mut supplied = declarative_state(cycle_limit_policy(3), 250);
    supplied.cycle_limit_nonce = Some(u64::MAX);
    assert_ok!(Actors::put_declarative_lifecycle_state(id, supplied));
    assert_eq!(read().cycle_limit_nonce, Some(45));
    assert_ok!(Actors::set_declarative_lifecycle(
      id,
      250,
      declarative_policy()
    ));
    assert_eq!(read().cycle_limit_nonce, None);
  });
}

#[test]
fn policy_replacement_preserves_only_the_unchanged_threshold_baseline() {
  new_test_ext().execute_with(|| {
    let id = create_user_with(
      ALICE,
      Mutability::Mutable,
      manual_schedule(),
      None,
      inert_contract_steps(),
    );
    fund_native(id, 10_000_000_000);
    let install = |funding_threshold, max_cycles| {
      Actors::set_declarative_lifecycle(
        id,
        250,
        DeclarativeLifecyclePolicy {
          funding_threshold,
          max_cycles,
        },
      )
    };
    let read = || Actors::actor_declarative_lifecycle(id).unwrap();
    assert_ok!(install(Some(5_000_000_000), Some(2)));
    let initial = read().funding_monitor.unwrap();
    assert!(initial.previous_at_or_above_threshold);
    deplete_user_sovereign(id, native_balance(&sovereign_account(id)) - 1_000_000_000);
    assert_ok!(install(Some(5_000_000_000), Some(3)));
    assert_eq!(read().funding_monitor, Some(initial));
    assert_ok!(install(Some(4_000_000_000), Some(3)));
    assert!(
      !read()
        .funding_monitor
        .unwrap()
        .previous_at_or_above_threshold
    );
    assert_eq!(read().closing_intent, None);
    assert_ok!(install(None, Some(3)));
    assert_eq!(read().funding_monitor, None);
    assert_eq!(read().cycle_limit_nonce, Some(3));
    #[cfg(feature = "try-runtime")]
    assert_ok!(Actors::do_try_state());
  });
}

#[test]
fn cycle_limit_at_the_bound_target_precedes_a_simultaneous_funding_crossing() {
  new_test_ext().execute_with(|| {
    System::set_block_number(1);
    let (id, actor, _) = arm_declarative_boundary_fixture(Some(1_000_000));
    // Prepared pre-Opening race, not a substitute for post-summary publication.
    set_actor_cycle_nonce_coherent(id, 40);
    let policy = DeclarativeLifecyclePolicy {
      funding_threshold: Some(1_000_000),
      max_cycles: Some(2),
    };
    assert_ok!(Actors::set_declarative_lifecycle(id, 250, policy));
    let state = Actors::actor_declarative_lifecycle(id).unwrap();
    assert_eq!(state.cycle_limit_nonce, Some(42));
    assert!(
      state
        .funding_monitor
        .unwrap()
        .previous_at_or_above_threshold
    );
    set_actor_cycle_nonce_coherent(id, 42);
    System::set_block_number(2);
    let mut meter = WeightMeter::with_limit(Weight::MAX);
    assert_eq!(
      Actors::service_canonical_round_head(&mut meter, 2),
      Ok(crate::ServiceRoundEncounter::DeclarativeClosingCommitted(
        actor
      ))
    );
    assert_eq!(
      Actors::actor_declarative_lifecycle(id)
        .unwrap()
        .closing_intent,
      Some(DeclarativeTerminalReason::AutoCloseNonceReached)
    );
    assert!(Actors::actor_run_state(id).is_none());
  });
}

#[cfg(feature = "try-runtime")]
#[test]
fn cycle_limit_audit_rejects_missing_past_or_future_based_targets() {
  new_test_ext().execute_with(|| {
    let id = create_user_with(
      ALICE,
      Mutability::Mutable,
      manual_schedule(),
      None,
      inert_contract_steps(),
    );
    set_actor_cycle_nonce_coherent(id, 40);
    assert_ok!(Actors::set_declarative_lifecycle(
      id,
      250,
      cycle_limit_policy(5)
    ));
    assert_ok!(Actors::do_try_state());
    for invalid in [None, Some(39), Some(46)] {
      crate::ActorDeclarativeLifecycles::<Test>::mutate(id, |state| {
        state.as_mut().unwrap().cycle_limit_nonce = invalid;
      });
      assert!(Actors::do_try_state().is_err(), "target {invalid:?}");
    }
  });
}

#[test]
fn cycle_limit_refuses_invalid_installation_and_replacement_atomically() {
  new_test_ext().execute_with(|| {
    let id = create_user_with(
      ALICE,
      Mutability::Mutable,
      manual_schedule(),
      None,
      inert_contract_steps(),
    );
    let horizon = TestMaxAutoCloseNonceHorizon::get();
    for n in [0, horizon + 1] {
      assert_noop!(
        Actors::set_declarative_lifecycle(id, 250, cycle_limit_policy(n)),
        Error::<Test>::DeclarativeLifecycleInvariant
      );
    }
    assert_ok!(Actors::set_declarative_lifecycle(
      id,
      250,
      cycle_limit_policy(horizon)
    ));
    assert_noop!(
      Actors::set_declarative_lifecycle(id, 250, cycle_limit_policy(horizon + 1)),
      Error::<Test>::DeclarativeLifecycleInvariant
    );
    assert_noop!(
      Actors::put_declarative_lifecycle_state(id, declarative_state(cycle_limit_policy(0), 250)),
      Error::<Test>::DeclarativeLifecycleInvariant
    );
    assert_ok!(Actors::clear_declarative_lifecycle(id));
    set_actor_cycle_nonce_coherent(id, u64::MAX - 1);
    assert_ok!(Actors::set_declarative_lifecycle(
      id,
      250,
      cycle_limit_policy(1)
    ));
    assert_noop!(
      Actors::set_declarative_lifecycle(id, 250, cycle_limit_policy(2)),
      Error::<Test>::DeclarativeLifecycleInvariant
    );
  });
}

fn prepare_cancellation_source(
  last_step_block: u64,
  policy: DeclarativeLifecyclePolicy<Balance>,
) -> ActorId {
  System::set_block_number(1);
  setup_temporary_retry_pool();
  set_temporary_dex_failure(true);
  let steps = vec![
    transfer_contract_steps(BOB, 10)[0].clone(),
    temporary_retry_swap_plan()[0].clone(),
  ]
  .try_into()
  .unwrap();
  let id = create_user_with(ALICE, Mutability::Mutable, manual_schedule(), None, steps);
  fund_native(id, 10_000_000_000);
  assert_ok!(Actors::set_declarative_lifecycle(id, 250, policy));
  assert_ok!(Actors::manual_trigger(RuntimeOrigin::signed(ALICE), id));
  for block in 2..=last_step_block {
    run_canonical_block_at(block, Weight::MAX);
  }
  let run = Actors::actor_run_state(id).unwrap();
  assert_eq!((run.cursor, run.cycle_nonce), (1, 1));
  assert_eq!(Actors::actor_identity(id).unwrap().cycle_nonce, 0);
  assert_eq!(
    Actors::actor_hot(id).unwrap().cycle_state,
    if last_step_block == 2 {
      CycleState::Running
    } else {
      CycleState::Suspended
    }
  );
  assert_eq!(
    scheduled_wakeup_block(id),
    (last_step_block == 4).then_some(6)
  );
  System::set_block_number(last_step_block + 1);
  id
}

#[test]
fn replacement_cancellation_keeps_the_old_generation_only_when_the_cycle_is_terminal() {
  for block in [2, 3, 4] {
    for limit in [1, 2] {
      new_test_ext().execute_with(|| {
        let bob = native_balance(&BOB);
        let id = prepare_cancellation_source(block, cycle_limit_policy(limit));
        let now = System::block_number();
        let actor = Actors::load_actor_ref(id).unwrap();
        let original = Actors::actor_contract(id).unwrap();
        let run = Actors::actor_run_state(id).unwrap();
        let source = crate::ServiceNodes::<Test>::get(id);
        let held = hold_breakdown(id);
        let fees = fee_collections();
        let payer = sovereign_account(id);
        let custody = native_balance(&payer);
        let mut replacement =
          user_active_contract(timer_schedule(20), None, inert_contract_steps()).unwrap();
        // A terminal cancellation never installs the proposed successor. The same
        // reached target must roll back cancellation if installation would proceed.
        replacement.auto_close_at_cycle_nonce = Some(run.cycle_nonce);
        if limit != 1 {
          assert_noop!(
            Actors::update_contract(RuntimeOrigin::signed(ALICE), id, replacement.clone()),
            Error::<Test>::InvalidAutoCloseNonce
          );
          replacement.auto_close_at_cycle_nonce = None;
        }
        assert_noop!(
          Actors::update_contract(RuntimeOrigin::signed(BOB), id, replacement.clone()),
          Error::<Test>::NotOwner
        );
        let root = fixture_storage_root();
        assert_ok!(Actors::update_contract(
          RuntimeOrigin::signed(ALICE),
          id,
          original.clone()
        ));
        assert_eq!(
          fixture_storage_root(),
          root,
          "a no-op cannot cancel the Run"
        );
        assert_ok!(Actors::update_contract(
          RuntimeOrigin::signed(ALICE),
          id,
          replacement.clone()
        ));
        let identity = Actors::actor_identity(id).unwrap();
        assert_eq!(
          (identity.cycle_nonce, identity.last_control_mutation_block),
          (1, now)
        );
        assert!(Actors::actor_run_state(id).is_none());
        let lifecycle = Actors::actor_declarative_lifecycle(id).unwrap();
        assert_eq!(lifecycle.cycle_limit_nonce, Some(limit));
        assert_eq!(
          lifecycle.closing_intent,
          (limit == 1).then_some(DeclarativeTerminalReason::AutoCloseNonceReached)
        );
        let mut expected = vec![
          Event::CycleCancelled {
            actor_id: id,
            cycle_nonce: 1,
            reason: CancellationReason::ContractReplaced,
          },
          Event::CycleSummary {
            actor_id: id,
            cycle_nonce: 1,
            result: CycleResult::Cancelled,
            outcomes: run.cumulative_outcomes,
          },
        ];
        if limit == 1 {
          assert_eq!(Actors::actor_contract(id), Some(original));
          assert_eq!(Actors::load_actor_ref(id), Some(actor));
          let node = crate::ServiceNodes::<Test>::get(id).unwrap();
          assert_eq!(
            (node.kind, node.eligible_from),
            (ServiceResidenceKind::Closing, now + 1)
          );
          if let Some(old) = source {
            assert_eq!(
              (node.previous, node.next, node.last_considered),
              (old.previous, old.next, old.last_considered)
            );
          }
          assert_eq!(scheduled_wakeup_block(id), None);
          assert_eq!(hold_breakdown(id), held);
        } else {
          assert_eq!(Actors::actor_contract(id), Some(replacement));
          assert_eq!(
            Actors::load_actor_ref(id).unwrap().generation,
            actor.generation + 1
          );
          assert!(crate::TriggerDeadlineHandles::<Test>::contains_key(id));
          expected.push(Event::ContractUpdated { actor_id: id });
        }
        let events = System::events()
          .into_iter()
          .filter_map(|record| match record.event {
            RuntimeEvent::Actors(
              event @ (Event::CycleCancelled { .. }
              | Event::CycleSummary { .. }
              | Event::ContractUpdated { .. }
              | Event::ActorClosed { .. }),
            ) => Some(event),
            _ => None,
          })
          .collect::<Vec<_>>();
        assert_eq!(events, expected);
        #[cfg(feature = "try-runtime")]
        assert_ok!(Actors::do_try_state());
        run_canonical_block_at(now + 1, Weight::MAX);
        assert_eq!(Actors::actor_identity(id).is_none(), limit == 1);
        assert_eq!(native_balance(&payer), custody);
        assert_eq!(native_balance(&BOB), bob + 10);
        assert_eq!(fee_collections(), fees);
      });
    }
  }
}

#[test]
fn replacement_cancellation_cannot_erase_a_funding_crossing() {
  new_test_ext().execute_with(|| {
    let id = prepare_cancellation_source(
      4,
      DeclarativeLifecyclePolicy {
        funding_threshold: Some(5_000_000_000),
        max_cycles: None,
      },
    );
    let payer = sovereign_account(id);
    deplete_user_sovereign(id, native_balance(&payer) - 1_000_000_000);
    let original = Actors::actor_contract(id).unwrap();
    let replacement =
      user_active_contract(manual_schedule(), None, inert_contract_steps()).unwrap();
    assert_ok!(Actors::update_contract(
      RuntimeOrigin::signed(ALICE),
      id,
      replacement
    ));
    assert_eq!(
      Actors::actor_declarative_lifecycle(id)
        .unwrap()
        .closing_intent,
      Some(DeclarativeTerminalReason::FundingThresholdCrossed)
    );
    assert_eq!(Actors::actor_contract(id), Some(original));
    assert_eq!(scheduled_wakeup_block(id), None);
  });
}

#[test]
fn replacement_cancellation_refuses_conflicts_and_restores_the_run_on_late_failure() {
  new_test_ext().execute_with(|| {
    let id = prepare_cancellation_source(4, cycle_limit_policy(2));
    let before = fixture_storage_root();
    let mut contract =
      user_active_contract(manual_schedule(), None, inert_contract_steps()).unwrap();
    contract.close_when = Some(close_when_action_and_normal_cycle());
    assert_noop!(
      Actors::update_contract(RuntimeOrigin::signed(ALICE), id, contract.clone()),
      Error::<Test>::DeclarativeLifecycleInvariant
    );
    contract.close_when = None;
    set_fail_create_checkpoint(true);
    assert_noop!(
      Actors::update_contract(RuntimeOrigin::signed(ALICE), id, contract.clone()),
      DispatchError::Other("AtomicityCreateCheckpointFailed")
    );
    set_fail_create_checkpoint(false);
    assert_eq!(fixture_storage_root(), before);
    assert_eq!(scheduled_wakeup_block(id), Some(6));
    assert_eq!(Actors::actor_run_state(id).unwrap().cursor, 1);
    crate::ActorDeclarativeLifecycles::<Test>::mutate(id, |slot| {
      slot.as_mut().unwrap().cycle_fee_reservation = 100;
    });
    assert_noop!(
      Actors::update_contract(RuntimeOrigin::signed(ALICE), id, contract),
      Error::<Test>::DeclarativeLifecycleInvariant
    );
  });
}

#[test]
fn explicit_cancellation_counts_once_and_preserves_the_paid_prefix_and_source_order() {
  for block in [2, 3, 4] {
    for limit in [1, 2] {
      new_test_ext().execute_with(|| {
        let bob = native_balance(&BOB);
        let id = prepare_cancellation_source(block, cycle_limit_policy(limit));
        let now = System::block_number();
        let actor = Actors::load_actor_ref(id).unwrap();
        let source = crate::ServiceNodes::<Test>::get(id);
        let run = Actors::actor_run_state(id).unwrap();
        let held = hold_breakdown(id);
        let fees = fee_collections();
        let payer = sovereign_account(id);
        let balance = native_balance(&payer);
        assert_noop!(
          Actors::cancel_run(RuntimeOrigin::signed(BOB), id),
          Error::<Test>::NotOwner
        );
        assert_ok!(Actors::cancel_run(RuntimeOrigin::signed(ALICE), id));
        let identity = Actors::actor_identity(id).unwrap();
        assert_eq!(
          (identity.cycle_nonce, identity.last_control_mutation_block),
          (1, now)
        );
        assert_eq!(Actors::actor_run_state(id), None);
        assert_eq!(scheduled_wakeup_block(id), None);
        let lifecycle = Actors::actor_declarative_lifecycle(id).unwrap();
        assert_eq!(
          lifecycle.closing_intent,
          (limit == 1).then_some(DeclarativeTerminalReason::AutoCloseNonceReached)
        );
        assert_eq!(lifecycle.close_backing_reserve, 250);
        assert_eq!(hold_breakdown(id), held);
        assert_eq!(native_balance(&BOB), bob + 10);
        let events = System::events()
          .into_iter()
          .filter_map(|record| match record.event {
            RuntimeEvent::Actors(
              event @ (Event::CycleCancelled { .. } | Event::CycleSummary { .. }),
            ) => Some(event),
            _ => None,
          })
          .collect::<Vec<_>>();
        assert_eq!(
          events,
          vec![
            Event::CycleCancelled {
              actor_id: id,
              cycle_nonce: 1,
              reason: CancellationReason::Explicit
            },
            Event::CycleSummary {
              actor_id: id,
              cycle_nonce: 1,
              result: CycleResult::Cancelled,
              outcomes: run.cumulative_outcomes
            },
          ]
        );
        #[cfg(feature = "try-runtime")]
        assert_ok!(Actors::do_try_state());
        assert_noop!(
          Actors::cancel_run(RuntimeOrigin::signed(ALICE), id),
          Error::<Test>::ActorRunNotFound
        );
        if limit == 1 {
          let node = crate::ServiceNodes::<Test>::get(id).unwrap();
          assert_eq!(
            (node.kind, node.eligible_from),
            (ServiceResidenceKind::Closing, now + 1)
          );
          assert_eq!(crate::ServiceHeader::<Test>::get().cursor, Some(actor));
          if let Some(old) = source {
            assert_eq!(
              (node.previous, node.next, node.last_considered),
              (old.previous, old.next, old.last_considered)
            );
          }
        } else {
          assert!(!crate::ServiceNodes::<Test>::contains_key(id));
        }
        run_canonical_block_at(now + 1, Weight::MAX);
        assert_eq!(Actors::actor_identity(id).is_none(), limit == 1);
        assert_eq!(native_balance(&payer), balance);
        assert_eq!(native_balance(&BOB), bob + 10);
        assert_eq!(fee_collections(), fees);
      });
    }
  }
}

#[test]
fn explicit_cancellation_samples_current_funding_and_gives_the_limit_precedence() {
  for limit in [None, Some(1)] {
    new_test_ext().execute_with(|| {
      let id = prepare_cancellation_source(
        4,
        DeclarativeLifecyclePolicy {
          funding_threshold: Some(5_000_000_000),
          max_cycles: limit,
        },
      );
      let payer = sovereign_account(id);
      deplete_user_sovereign(id, native_balance(&payer) - 1_000_000_000);
      let fees = fee_collections();
      assert_ok!(Actors::cancel_run(RuntimeOrigin::signed(ALICE), id));
      let state = Actors::actor_declarative_lifecycle(id).unwrap();
      assert!(
        !state
          .funding_monitor
          .unwrap()
          .previous_at_or_above_threshold
      );
      let expected = if limit.is_some() {
        DeclarativeTerminalReason::AutoCloseNonceReached
      } else {
        DeclarativeTerminalReason::FundingThresholdCrossed
      };
      assert_eq!(state.closing_intent, Some(expected));
      assert_eq!(native_balance(&payer), 1_000_000_000);
      assert_eq!(fee_collections(), fees);
      assert_eq!(scheduled_wakeup_block(id), None);
      #[cfg(feature = "try-runtime")]
      assert_ok!(Actors::do_try_state());
    });
  }
}

#[test]
fn explicit_cancellation_refuses_unsettled_backing_before_run_removal() {
  new_test_ext().execute_with(|| {
    let id = prepare_cancellation_source(2, cycle_limit_policy(1));
    crate::ActorDeclarativeLifecycles::<Test>::mutate(id, |slot| {
      slot.as_mut().unwrap().cycle_fee_reservation = 100;
    });
    assert_noop!(
      Actors::cancel_run(RuntimeOrigin::signed(ALICE), id),
      Error::<Test>::DeclarativeLifecycleInvariant
    );
    assert!(Actors::actor_run_state(id).is_some());
  });
}

#[test]
fn deactivation_cancellation_selects_cleanup_or_dormancy_before_retiring_the_epoch() {
  use polkadot_sdk::frame_support::traits::fungible::InspectHold;
  for block in [2, 3, 4] {
    for limit in [1, 2] {
      new_test_ext().execute_with(|| {
        let bob = native_balance(&BOB);
        let id = prepare_cancellation_source(block, cycle_limit_policy(limit));
        let now = System::block_number();
        let actor = Actors::load_actor_ref(id).unwrap();
        let source = crate::ServiceNodes::<Test>::get(id);
        let run = Actors::actor_run_state(id).unwrap();
        let fees = fee_collections();
        let payer = sovereign_account(id);
        let custody = native_balance(&payer);
        let held = hold_breakdown(id);
        let reason: RuntimeHoldReason = crate::HoldReason::ActorState.into();
        let owner_hold = || Balances::balance_on_hold(&reason, &ALICE);
        let deactivate = || Actors::deactivate_actor(RuntimeOrigin::signed(ALICE), id);
        assert_noop!(
          Actors::deactivate_actor(RuntimeOrigin::signed(BOB), id),
          Error::<Test>::NotOwner
        );
        assert_ok!(deactivate());
        let identity = Actors::actor_identity(id).unwrap();
        assert_eq!(
          (identity.cycle_nonce, identity.last_control_mutation_block),
          (1, now)
        );
        assert!(Actors::actor_run_state(id).is_none());
        assert_eq!(scheduled_wakeup_block(id), None);
        let mut expected = vec![
          Event::CycleCancelled {
            actor_id: id,
            cycle_nonce: 1,
            reason: CancellationReason::Deactivated,
          },
          Event::CycleSummary {
            actor_id: id,
            cycle_nonce: 1,
            result: CycleResult::Cancelled,
            outcomes: run.cumulative_outcomes,
          },
        ];
        if limit == 1 {
          assert_eq!(
            Actors::actor_declarative_lifecycle(id).and_then(|state| state.closing_intent),
            Some(DeclarativeTerminalReason::AutoCloseNonceReached)
          );
          assert_eq!(Actors::load_actor_ref(id), Some(actor));
          let node = crate::ServiceNodes::<Test>::get(id).unwrap();
          assert_eq!(
            (node.kind, node.eligible_from),
            (ServiceResidenceKind::Closing, now + 1)
          );
          if let Some(old) = source {
            assert_eq!(
              (node.previous, node.next, node.last_considered),
              (old.previous, old.next, old.last_considered)
            );
          }
          assert_eq!(hold_breakdown(id), held);
          assert_eq!(owner_hold(), hold_total(&held));
        } else {
          assert!(Actors::actor_declarative_lifecycle(id).is_none());
          assert!(Actors::actor_processes(id).is_none());
          assert!(Actors::actor_contract(id).is_none());
          // Dormant prices the scalar identity rather than its Active control encoding.
          let dormant = hold_breakdown(id);
          assert!(dormant.identity > 0);
          assert_eq!(hold_total(&dormant), dormant.identity);
          assert_eq!(owner_hold(), dormant.identity);
          expected.push(Event::ActorDeactivated { actor_id: id });
        }
        let events = System::events()
          .into_iter()
          .filter_map(|record| match record.event {
            RuntimeEvent::Actors(
              event @ (Event::CycleCancelled { .. }
              | Event::CycleSummary { .. }
              | Event::ActorDeactivated { .. }
              | Event::ActorClosed { .. }),
            ) => Some(event),
            _ => None,
          })
          .collect::<Vec<_>>();
        assert_eq!(events, expected);
        #[cfg(feature = "try-runtime")]
        assert_ok!(Actors::do_try_state());
        run_canonical_block_at(now + 1, Weight::MAX);
        assert_eq!(Actors::actor_identity(id).is_none(), limit == 1);
        assert_eq!(
          owner_hold(),
          if limit == 1 {
            0
          } else {
            hold_breakdown(id).identity
          }
        );
        assert_eq!(native_balance(&payer), custody);
        assert_eq!(native_balance(&BOB), bob + 10);
        assert_eq!(fee_collections(), fees);
      });
    }
  }
}

#[test]
fn deactivation_cancellation_samples_funding_and_preserves_limit_precedence() {
  for limit in [None, Some(1)] {
    new_test_ext().execute_with(|| {
      let id = prepare_cancellation_source(
        4,
        DeclarativeLifecyclePolicy {
          funding_threshold: Some(5_000_000_000),
          max_cycles: limit,
        },
      );
      let payer = sovereign_account(id);
      deplete_user_sovereign(id, native_balance(&payer) - 1_000_000_000);
      assert_ok!(Actors::deactivate_actor(RuntimeOrigin::signed(ALICE), id));
      let expected = if limit.is_some() {
        DeclarativeTerminalReason::AutoCloseNonceReached
      } else {
        DeclarativeTerminalReason::FundingThresholdCrossed
      };
      assert_eq!(
        Actors::actor_declarative_lifecycle(id).and_then(|state| state.closing_intent),
        Some(expected)
      );
      assert_eq!(scheduled_wakeup_block(id), None);
      #[cfg(feature = "try-runtime")]
      assert_ok!(Actors::do_try_state());
    });
  }
}

#[test]
fn deactivation_funding_sample_conflicts_preserve_refusal_order_and_rollback() {
  for fault in 0..3 {
    new_test_ext().execute_with(|| {
      let id = prepare_cancellation_source(
        4,
        DeclarativeLifecyclePolicy {
          funding_threshold: Some(5_000_000_000),
          max_cycles: None,
        },
      );
      let deactivate = || Actors::deactivate_actor(RuntimeOrigin::signed(ALICE), id);
      let fees = fee_collections();
      // Host fault during the nonterminal funding sample, after public classification.
      // The reference balance adapter does not publish control keys.
      crate::mock::set_balance_read_hook(move || {
        assert!(Actors::actor_declarative_lifecycle(id).is_some());
        inject_control_conflict(id, fault == 0);
        if fault == 2 {
          crate::ActorSemanticStates::<Test>::remove(id);
        }
      });
      let expected = if fault == 2 {
        Error::<Test>::ActorNotFound
      } else {
        Error::<Test>::ActorRunInvariant
      };
      assert_noop!(deactivate(), expected);
      assert_eq!(scheduled_wakeup_block(id), Some(6));
      assert_eq!(Actors::actor_run_state(id).unwrap().cursor, 1);
      assert_eq!(fee_collections(), fees);
      assert_ok!(deactivate());
      assert!(Actors::actor_run_state(id).is_none());
      assert_eq!(scheduled_wakeup_block(id), None);
    });
  }
}

#[test]
fn deactivation_cancellation_refusals_restore_the_suspended_source() {
  for limit in [1, 2] {
    new_test_ext().execute_with(|| {
      let id = prepare_cancellation_source(4, cycle_limit_policy(limit));
      let deactivate = || Actors::deactivate_actor(RuntimeOrigin::signed(ALICE), id);
      let run = Actors::actor_run_state(id).unwrap();
      let fees = fee_collections();
      assert_ok!(Actors::set_global_circuit_breaker(
        RuntimeOrigin::root(),
        true
      ));
      assert_noop!(deactivate(), Error::<Test>::GlobalCircuitBreakerActive);
      assert_ok!(Actors::set_global_circuit_breaker(
        RuntimeOrigin::root(),
        false
      ));
      crate::ActorDeclarativeLifecycles::<Test>::mutate(id, |slot| {
        slot.as_mut().unwrap().cycle_fee_reservation = 100;
      });
      assert_noop!(deactivate(), Error::<Test>::DeclarativeLifecycleInvariant);
      crate::ActorDeclarativeLifecycles::<Test>::mutate(id, |slot| {
        slot.as_mut().unwrap().cycle_fee_reservation = 0;
      });
      if limit == 1 {
        System::set_block_number(u64::MAX);
        assert_noop!(deactivate(), Error::<Test>::SchedulerIndexExhausted);
      } else {
        set_fail_create_checkpoint(true);
        assert_noop!(
          deactivate(),
          DispatchError::Other("AtomicityCreateCheckpointFailed")
        );
        set_fail_create_checkpoint(false);
      }
      assert_eq!(Actors::actor_run_state(id), Some(run));
      assert_eq!(scheduled_wakeup_block(id), Some(6));
      assert_eq!(Actors::actor_identity(id).unwrap().cycle_nonce, 0);
      assert_eq!(fee_collections(), fees);
    });
  }
}

#[test]
fn signed_cancellation_supplement_is_host_gated_and_two_dimensional() {
  use crate::{DeclarativeLifecycleGate, WeightInfo};
  use polkadot_sdk::frame_support::dispatch::GetDispatchInfo;
  new_test_ext().execute_with(|| {
    let additional = MockDeclarativeLifecycleGate::cancel_run_additional_weight().unwrap();
    assert!(additional.ref_time() > 0 && additional.proof_size() > 0);
    let cleanup = Actors::close_dispatch_weight_upper();
    for (call, base) in [
      (
        crate::Call::<Test>::deactivate_actor { actor_id: 0 },
        TestWeightInfo::deactivate_actor(),
      ),
      (
        crate::Call::<Test>::cancel_run { actor_id: 0 },
        TestWeightInfo::run_cancel() + cleanup,
      ),
      (
        crate::Call::<Test>::update_contract {
          actor_id: 0,
          contract: user_active_contract(manual_schedule(), None, inert_contract_steps()).unwrap(),
        },
        TestWeightInfo::update_contract() + cleanup,
      ),
    ] {
      set_declarative_lifecycle_gate(false);
      assert_eq!(call.get_dispatch_info().call_weight, base);
      set_declarative_lifecycle_gate(true);
      assert_eq!(
        call.get_dispatch_info().call_weight,
        base.checked_add(&additional).unwrap()
      );
    }
    assert_eq!(
      <() as DeclarativeLifecycleGate>::cancel_run_additional_weight(),
      None
    );
  });
}

#[test]
fn explicit_cancellation_late_placement_failure_restores_suspended_deadline() {
  new_test_ext().execute_with(|| {
    let id = prepare_cancellation_source(4, cycle_limit_policy(1));
    let run = Actors::actor_run_state(id).unwrap();
    System::set_block_number(u64::MAX);
    let before = fixture_storage_root();
    assert_eq!(
      Actors::cancel_run(RuntimeOrigin::signed(ALICE), id),
      Err(Error::<Test>::SchedulerIndexExhausted.into())
    );
    assert_eq!(fixture_storage_root(), before);
    assert_eq!(Actors::actor_run_state(id), Some(run));
    assert_eq!(scheduled_wakeup_block(id), Some(6));
  });
}

fn check_retry_terminal(
  max_attempts: u32,
  streak_limit: u32,
  at_target: bool,
  expected: CloseReason,
) {
  new_test_ext().execute_with(|| {
    System::set_block_number(1);
    setup_temporary_retry_pool();
    set_max_consecutive_failures(streak_limit);
    set_temporary_dex_failure(true);
    let mut swap = temporary_retry_swap_plan()[0].clone();
    swap.on_error = StepErrorPolicy::RetryLater { max_attempts };
    let steps = vec![transfer_contract_steps(BOB, 10)[0].clone(), swap]
      .try_into()
      .unwrap();
    let id = create_user_with(ALICE, Mutability::Mutable, manual_schedule(), None, steps);
    fund_native(id, 10_000_000_000);
    let policy = if at_target {
      cycle_limit_policy(1)
    } else {
      declarative_policy()
    };
    assert_ok!(Actors::set_declarative_lifecycle(id, 250, policy));
    let bob = native_balance(&BOB);
    let held = hold_breakdown(id);
    assert_ok!(Actors::manual_trigger(RuntimeOrigin::signed(ALICE), id));
    run_canonical_block_at(2, Weight::MAX);
    run_canonical_block_at(3, Weight::MAX);
    let run = Actors::actor_run_state(id).unwrap();
    assert_eq!(
      (
        run.cursor,
        run.unsuccessful_attempts_at_cursor,
        run.eligible_at
      ),
      (1, 1, 4)
    );
    assert_eq!(native_balance(&BOB), bob + 10);
    assert_eq!(Actors::actor_identity(id).unwrap().cycle_nonce, 0);
    assert_eq!(
      Actors::actor_declarative_lifecycle(id)
        .unwrap()
        .closing_intent,
      None
    );
    let fees_before = fee_collections().len();
    if at_target {
      run_canonical_block_at(4, Weight::MAX);
    } else {
      serve_final_retry_with_exact_admission(id);
    }
    let state = Actors::actor_declarative_lifecycle(id)
      .expect("failure must not destroy the Actor in the summary block");
    assert_eq!(
      state.closing_intent,
      Some(DeclarativeTerminalReason::Safety(expected))
    );
    assert_eq!(state.close_backing_reserve, 250);
    assert_eq!(state.cycle_fee_reservation, 0);
    assert_eq!(Actors::actor_identity(id).unwrap().cycle_nonce, 1);
    assert!(Actors::actor_run_state(id).is_none());
    assert_eq!(hold_breakdown(id), held);
    assert_eq!(fee_collections().len(), fees_before + 1);
    assert_eq!(native_balance(&BOB), bob + 10);
    let node = crate::ServiceNodes::<Test>::get(id).unwrap();
    assert_eq!(node.kind, ServiceResidenceKind::Closing);
    assert_eq!((node.last_considered, node.eligible_from), (4, 5));
    assert!(!has_actor_event(
      |e| matches!(e, Event::ActorClosed { actor_id, .. } if *actor_id == id)
    ));
    #[cfg(feature = "try-runtime")]
    assert_ok!(Actors::do_try_state());
    run_canonical_block_at(5, Weight::MAX);
    let mut summaries = Vec::new();
    let mut closes = Vec::new();
    for record in System::events() {
      match record.event {
        RuntimeEvent::Actors(Event::CycleSummary {
          actor_id,
          cycle_nonce,
          result,
          outcomes,
        }) if actor_id == id => {
          summaries.push((
            cycle_nonce,
            result,
            outcomes.executed_steps,
            outcomes.failed_steps,
          ));
        }
        RuntimeEvent::Actors(Event::ActorClosed { actor_id, reason }) if actor_id == id => {
          closes.push(reason)
        }
        _ => {}
      }
    }
    assert_eq!(summaries, vec![(1, CycleResult::Failed, 1, 2)]);
    assert_eq!(closes, vec![expected]);
    assert_eq!(fee_collections().len(), fees_before + 1);
    assert_eq!(native_balance(&BOB), bob + 10);
    assert_eq!(Actors::actor_state_hold(id), None);
  });
}

// Without any Cycle target, the failure frontier alone must reserve the intent.
fn serve_final_retry_with_exact_admission(id: ActorId) {
  use crate::{
    BlockResourceDomain, DeclarativeLifecycleGate, ServiceRoundEncounter, ServiceRoundError,
    WeightInfo,
  };
  System::set_block_number(4);
  let actor = Actors::load_actor_ref(id).unwrap();
  let resources = Actors::load_current_step_service_state(id)
    .unwrap()
    .2
    .resources;
  let suffix = TestWeightInfo::service_round_admit_eligible()
    .max(TestWeightInfo::service_member_retire_interior())
    .max(TestWeightInfo::service_member_retire_pair_cursor())
    .max(TestWeightInfo::service_member_retire_singleton());
  let control = closing_inspection()
    + resources.control
    + suffix
    + MockDeclarativeLifecycleGate::closing_intent_control().unwrap();
  // Existing terminal allowance is held through admission but not spent on destruction here.
  let admitted = control + Actors::close_cleanup_weight_upper() + resources.effect;
  let root = fixture_storage_root();
  for deficit in [Weight::from_parts(1, 0), Weight::from_parts(0, 1)] {
    let mut meter = WeightMeter::with_limit(admitted.checked_sub(&deficit).unwrap());
    assert_eq!(
      Actors::service_canonical_round_head(&mut meter, 4),
      Err(ServiceRoundError::InsufficientWeight)
    );
    assert_eq!(meter.consumed(), closing_inspection());
    assert_eq!(fixture_storage_root(), root);
  }
  let mut ledger = closing_drain();
  let mut meter = WeightMeter::with_limit(admitted);
  assert_eq!(
    Actors::service_canonical_round_head_with_resources(
      &mut meter,
      4,
      &mut ledger,
      TestBlockResourceBudget::get().limits(),
      BlockResourceDomain::ActorDrainEffect,
    ),
    Ok(ServiceRoundEncounter::Eligible(actor))
  );
  assert_eq!(meter.consumed(), control + resources.effect);
  assert_eq!(ledger.usage().actor_control_used(), control);
  assert_eq!(ledger.usage().actor_effect_used(), resources.effect);
  assert_ok!(ledger.finish_drain());
}

#[test]
fn retry_terminal_precedes_global_failure_and_cycle_limit() {
  check_retry_terminal(2, 2, true, CloseReason::RetryAttemptsExhausted);
}

#[test]
fn retry_terminal_defers_cleanup_without_a_cycle_limit() {
  check_retry_terminal(2, 10, false, CloseReason::RetryAttemptsExhausted);
}

#[test]
fn retry_terminal_global_failure_precedes_cycle_limit_before_local_exhaustion() {
  check_retry_terminal(3, 2, true, CloseReason::ConsecutiveFailures);
}

fn prepare_funding_exit(
  zero_step: bool,
  below_by: Balance,
  limit: Option<u64>,
) -> (ActorId, Balance, Balance) {
  System::set_block_number(1);
  let steps = if zero_step {
    BoundedVec::default()
  } else {
    transfer_contract_steps(BOB, 10)
  };
  let action = if zero_step {
    0
  } else {
    user_step_fee(&steps[0])
  };
  let id = create_user_with(ALICE, Mutability::Mutable, manual_schedule(), None, steps);
  fund_native(id, 10_000_000_000);
  let payer = sovereign_account(id);
  let pipeline = Actors::pipeline_fee_for_actor(id, ActorType::User)
    .unwrap()
    .total_fee;
  let spend = if zero_step { 0 } else { 10 };
  let after = native_balance(&payer) - manual_trigger_fee() - pipeline - spend - action;
  let threshold = after - TestMinUserBalance::get() - 250 + below_by;
  assert!(if zero_step { pipeline } else { action } > below_by);
  assert_ok!(Actors::set_declarative_lifecycle(
    id,
    250,
    DeclarativeLifecyclePolicy {
      funding_threshold: Some(threshold),
      max_cycles: limit,
    }
  ));
  assert_ok!(Actors::manual_trigger(RuntimeOrigin::signed(ALICE), id));
  assert_eq!(native_balance(&payer), after + pipeline + spend + action);
  (id, after, pipeline + action)
}

#[test]
fn settlement_crossing_uses_the_last_paid_fee_and_preserves_terminal_precedence() {
  for (zero_step, below_by, limit, expected) in [
    (false, 0, None, None),
    (
      false,
      1,
      None,
      Some(DeclarativeTerminalReason::FundingThresholdCrossed),
    ),
    (
      true,
      1,
      None,
      Some(DeclarativeTerminalReason::FundingThresholdCrossed),
    ),
    (
      false,
      1,
      Some(1),
      Some(DeclarativeTerminalReason::AutoCloseNonceReached),
    ),
  ] {
    new_test_ext().execute_with(|| {
      let (id, after, charges) = prepare_funding_exit(zero_step, below_by, limit);
      let payer = sovereign_account(id);
      let bob = native_balance(&BOB);
      let sink = native_balance(&TestFeeSink::get());
      run_canonical_block_at(2, Weight::MAX);
      assert_eq!(native_balance(&payer), after);
      assert_eq!(native_balance(&TestFeeSink::get()), sink + charges);
      assert_eq!(native_balance(&BOB), bob + if zero_step { 0 } else { 10 });
      let state = Actors::actor_declarative_lifecycle(id).unwrap();
      assert_eq!(state.closing_intent, expected);
      assert_eq!(state.funding_monitor.unwrap().previous_at_or_above_threshold, below_by == 0);
      assert_eq!(Actors::actor_identity(id).unwrap().cycle_nonce, 1);
      assert_eq!(crate::ServiceNodes::<Test>::get(id).map(|node| node.kind), expected.map(|_| ServiceResidenceKind::Closing));
      #[cfg(feature = "try-runtime")]
      assert_ok!(Actors::do_try_state());
      let fees = fee_collections();
      run_canonical_block_at(3, Weight::MAX);
      assert_eq!(fee_collections(), fees);
      assert_eq!(native_balance(&payer), after);
      assert_eq!(Actors::actor_identity(id).is_none(), expected.is_some());
      if let Some(reason) = expected {
        assert!(has_actor_event(|e| {
          matches!(e, Event::ActorClosed { actor_id, reason: closed } if *actor_id == id && *closed == reason.close_reason())
        }));
      }
    });
  }
}

#[test]
fn settlement_crossing_counts_an_invoked_failure_fee_but_not_the_failed_transfer() {
  for below in [0, 1] {
    new_test_ext().execute_with(|| {
      // The failed transfer leaves ten more units than a successful one.
      let (id, after_success, charges) = prepare_funding_exit(false, 10 + below, None);
      let payer = sovereign_account(id);
      let bob = native_balance(&BOB);
      let sink = native_balance(&TestFeeSink::get());
      set_fail_transfer_to(Some(BOB));
      run_canonical_block_at(2, Weight::MAX);
      assert_eq!(native_balance(&payer), after_success + 10);
      assert_eq!(native_balance(&BOB), bob);
      assert_eq!(native_balance(&TestFeeSink::get()), sink + charges);
      assert_eq!(Actors::actor_declarative_lifecycle(id).unwrap().closing_intent,
        (below == 1).then_some(DeclarativeTerminalReason::FundingThresholdCrossed));
      assert!(has_actor_event(|e| {
        matches!(e, Event::CycleSummary { actor_id, result: CycleResult::Failed, .. } if *actor_id == id)
      }));
    });
  }
}

#[test]
fn settlement_crossing_observes_collector_credit_not_a_predicted_debit() {
  new_test_ext().execute_with(|| {
    let (id, after, _) = prepare_funding_exit(false, 1, None);
    let payer = sovereign_account(id);
    // The first callback is Pipeline payment, the second is the last Action payment.
    set_fee_collection_hook(move || set_fee_collection_hook(move || fund_native_raw(&payer, 1)));
    run_canonical_block_at(2, Weight::MAX);
    assert_eq!(native_balance(&payer), after + 1);
    let state = Actors::actor_declarative_lifecycle(id).unwrap();
    assert_eq!(state.closing_intent, None);
    assert!(
      state
        .funding_monitor
        .unwrap()
        .previous_at_or_above_threshold
    );
  });
}

#[test]
fn settlement_crossing_retires_the_newly_rearmed_cadence() {
  new_test_ext().execute_with(|| {
    System::set_block_number(1);
    let steps = transfer_contract_steps(BOB, 10);
    let action = user_step_fee(&steps[0]);
    let id = create_user_with(ALICE, Mutability::Mutable, timer_schedule(1), None, steps);
    fund_native(id, 10_000_000_000);
    let payer = sovereign_account(id);
    let pipeline = Actors::pipeline_fee_for_actor(id, ActorType::User)
      .unwrap()
      .total_fee;
    let after = native_balance(&payer) - cadenced_trigger_fee() - pipeline - 10 - action;
    assert_ok!(Actors::set_declarative_lifecycle(
      id,
      250,
      DeclarativeLifecyclePolicy {
        funding_threshold: Some(after - TestMinUserBalance::get() - 250 + 1),
        max_cycles: None,
      }
    ));
    run_canonical_block_at(2, Weight::MAX);
    assert!(Actors::pending_signal(id));
    run_canonical_block_at(3, Weight::MAX);
    assert_eq!(native_balance(&payer), after);
    assert_eq!(
      Actors::actor_declarative_lifecycle(id)
        .unwrap()
        .closing_intent,
      Some(DeclarativeTerminalReason::FundingThresholdCrossed)
    );
    assert!(!crate::TriggerDeadlineHandles::<Test>::contains_key(id));
    #[cfg(feature = "try-runtime")]
    assert_ok!(Actors::do_try_state());
  });
}

#[test]
fn settlement_crossing_reserves_both_owners_and_reclaims_only_unused_intent() {
  use crate::{
    BlockResourceDomain, DeclarativeLifecycleGate, ServiceRoundEncounter, ServiceRoundError,
    WeightInfo,
  };
  for below in [0, 1] {
    new_test_ext().execute_with(|| {
      let (id, _, _) = prepare_funding_exit(false, below, None);
      let actor = Actors::load_actor_ref(id).unwrap();
      let resources = Actors::load_current_step_service_state(id)
        .unwrap()
        .2
        .resources;
      let suffix = TestWeightInfo::service_round_admit_eligible()
        .max(TestWeightInfo::service_member_retire_interior())
        .max(TestWeightInfo::service_member_retire_pair_cursor())
        .max(TestWeightInfo::service_member_retire_singleton());
      let sample = MockDeclarativeLifecycleGate::settlement_sample_control().unwrap();
      let intent = MockDeclarativeLifecycleGate::closing_intent_control().unwrap();
      let control = closing_inspection() + resources.control + suffix + sample;
      let maximum = control + intent + resources.effect;
      System::set_block_number(2);
      let before = fixture_storage_root();
      let fees = fee_collections();
      for deficit in [Weight::from_parts(1, 0), Weight::from_parts(0, 1)] {
        let mut meter = WeightMeter::with_limit(maximum.checked_sub(&deficit).unwrap());
        assert_eq!(
          Actors::service_canonical_round_head(&mut meter, 2),
          Err(ServiceRoundError::InsufficientWeight)
        );
        assert_eq!(meter.consumed(), closing_inspection());
        assert_eq!(fixture_storage_root(), before);
        assert_eq!(fee_collections(), fees);
      }
      let mut ledger = closing_drain();
      let mut meter = WeightMeter::with_limit(maximum);
      assert_eq!(
        Actors::service_canonical_round_head_with_resources(
          &mut meter,
          2,
          &mut ledger,
          TestBlockResourceBudget::get().limits(),
          BlockResourceDomain::ActorDrainEffect,
        ),
        Ok(ServiceRoundEncounter::Eligible(actor))
      );
      let charged = if below == 0 {
        control
      } else {
        control + intent
      };
      assert_eq!(meter.consumed(), charged + resources.effect);
      assert_eq!(ledger.usage().actor_control_used(), charged);
      assert_eq!(ledger.usage().actor_effect_used(), resources.effect);
      assert_ok!(ledger.finish_drain());
    });
  }
}

#[test]
fn settlement_crossing_late_control_refusal_rolls_back_both_fees_and_the_sample() {
  new_test_ext().execute_with(|| {
    let (id, _, _) = prepare_funding_exit(false, 1, None);
    System::set_block_number(2);
    let root = fixture_storage_root();
    let calls = fee_collections().len();
    set_missing_step_control_actual_weight(true);
    let mut meter = WeightMeter::with_limit(Weight::MAX);
    assert_eq!(
      Actors::service_canonical_round_head(&mut meter, 2),
      Err(crate::ServiceRoundError::ProcessResidenceMismatch)
    );
    set_missing_step_control_actual_weight(false);
    assert_eq!(
      fee_collections().len(),
      calls + 2,
      "both collectors ran before refusal"
    );
    assert_eq!(fixture_storage_root(), root);
    assert!(Actors::pending_signal(id));
  });
}

#[test]
fn settlement_crossing_refusal_preserves_payment_source_and_armed_monitor() {
  new_test_ext().execute_with(|| {
    let (id, _, _) = prepare_funding_exit(false, 1, None);
    System::set_block_number(2);
    let root = fixture_storage_root();
    set_fee_collection_hook(|| set_fail_fee_sink_transfer(true));
    let mut meter = WeightMeter::with_limit(Weight::MAX);
    assert_eq!(
      Actors::service_canonical_round_head(&mut meter, 2),
      Err(crate::ServiceRoundError::FeeCollection)
    );
    set_fail_fee_sink_transfer(false);
    assert_eq!(fixture_storage_root(), root);
    assert!(Actors::pending_signal(id));
    run_canonical_block_at(3, Weight::MAX);
    assert_eq!(
      Actors::actor_declarative_lifecycle(id)
        .unwrap()
        .closing_intent,
      Some(DeclarativeTerminalReason::FundingThresholdCrossed)
    );
  });
}

fn check_open_cycle_sampling(low_at: u64) {
  new_test_ext().execute_with(|| {
    System::set_block_number(1);
    setup_temporary_retry_pool();
    let steps = vec![
      transfer_contract_steps(BOB, 10)[0].clone(),
      temporary_retry_swap_plan()[0].clone(),
      transfer_contract_steps(CHARLIE, 5)[0].clone(),
    ]
    .try_into()
    .unwrap();
    let id = create_user_with(ALICE, Mutability::Mutable, manual_schedule(), None, steps);
    let payer = sovereign_account(id);
    let threshold = 5_000_000_000;
    fund_native(id, 10_000_000_000);
    assert_ok!(Actors::set_declarative_lifecycle(
      id,
      250,
      DeclarativeLifecyclePolicy {
        funding_threshold: Some(threshold),
        max_cycles: Some(1),
      }
    ));
    let bob = native_balance(&BOB);
    let charlie = native_balance(&CHARLIE);
    assert_ok!(Actors::manual_trigger(RuntimeOrigin::signed(ALICE), id));
    run_canonical_block_at(2, Weight::MAX);
    let armed = Actors::actor_declarative_lifecycle(id)
      .unwrap()
      .funding_monitor;
    assert_eq!(
      armed,
      Some(DeclarativeFundingMonitor {
        previous_at_or_above_threshold: true
      })
    );
    let check_open = |phase, cursor, failures| {
      let view = Actors::active_actor_view(id).expect("the Cycle must survive");
      let lifecycle = Actors::actor_declarative_lifecycle(id).unwrap();
      assert_eq!(lifecycle.closing_intent, None);
      assert_eq!(lifecycle.funding_monitor, armed);
      assert_eq!(lifecycle.close_backing_reserve, 250);
      assert_eq!((view.cycle_state, view.cycle_nonce), (phase, 0));
      let run = Actors::actor_run_state(id).unwrap();
      assert_eq!(
        (
          run.cycle_nonce,
          run.cursor,
          run.cumulative_outcomes.failed_steps
        ),
        (1, cursor, failures)
      );
      assert_eq!(native_balance(&BOB), bob + 10);
      assert_eq!(native_balance(&CHARLIE), charlie);
      assert!(!has_actor_event(
        |e| matches!(e, Event::CycleSummary { actor_id, .. } if *actor_id == id)
      ));
      #[cfg(feature = "try-runtime")]
      assert_ok!(Actors::do_try_state());
    };
    check_open(CycleState::Running, 1, 0);
    for block in [3, 4] {
      if block == low_at {
        // Cross T without making the retry unaffordable. This is a balance change, not
        // a service signal, and it must not become an inter-Cycle sample.
        assert!(native_balance(&payer) > threshold);
        deplete_user_sovereign(id, native_balance(&payer) - 1_000_000_000);
      }
      set_temporary_dex_failure(block == 3);
      run_canonical_block_at(block, Weight::MAX);
      if block == 3 {
        check_open(CycleState::Suspended, 1, 1);
      } else {
        check_open(CycleState::Running, 2, 1);
      }
    }
    // Recover before settlement so the target wins without a second Trigger.
    fund_native(id, 10_000_000_000);
    run_canonical_block_at(5, Weight::MAX);
    assert_eq!(native_balance(&BOB), bob + 10);
    assert_eq!(native_balance(&CHARLIE), charlie + 5);
    assert_eq!(Actors::actor_identity(id).unwrap().cycle_nonce, 1);
    assert!(Actors::actor_run_state(id).is_none());
    let mut receipts = (0, 0, 0);
    for record in System::events() {
      match record.event {
        RuntimeEvent::Actors(Event::PipelineFeeCharged { actor_id, .. }) if actor_id == id => {
          receipts.0 += 1
        }
        RuntimeEvent::Actors(Event::ActionFeeCharged { actor_id, .. }) if actor_id == id => {
          receipts.1 += 1
        }
        RuntimeEvent::Actors(Event::CycleSummary {
          actor_id,
          cycle_nonce,
          result,
          ..
        }) if actor_id == id => {
          assert_eq!((cycle_nonce, result), (1, CycleResult::Completed));
          receipts.2 += 1;
        }
        _ => {}
      }
    }
    assert_eq!(
      receipts,
      (1, 4, 1),
      "one Pipeline, four attempts including retry, one summary"
    );
    assert_cycle_limit_cleanup(id, 5);
  });
}

#[test]
fn running_step_does_not_sample_funding_or_interrupt_the_open_nonce() {
  check_open_cycle_sampling(3);
}

#[test]
fn suspended_retry_does_not_sample_funding_or_replay_the_paid_prefix() {
  check_open_cycle_sampling(4);
}

#[test]
fn unlatched_idle_consideration_preserves_the_crossing_for_actual_opening() {
  new_test_ext().execute_with(|| {
    System::set_block_number(1);
    let id = create_user_with(
      ALICE,
      Mutability::Mutable,
      manual_schedule(),
      None,
      inert_contract_steps(),
    );
    publish_live_service(id);
    fund_native(id, 10_000_000_000);
    assert_ok!(Actors::set_declarative_lifecycle(
      id,
      250,
      DeclarativeLifecyclePolicy {
        funding_threshold: Some(5_000_000_000),
        max_cycles: None,
      }
    ));
    let before = Actors::actor_declarative_lifecycle(id).unwrap();
    let actor = Actors::load_actor_ref(id).unwrap();
    deplete_user_sovereign(id, native_balance(&sovereign_account(id)) - 1_000_000_000);
    System::set_block_number(2);
    let mut meter = WeightMeter::with_limit(Weight::MAX);
    assert_eq!(
      Actors::service_canonical_round_head(&mut meter, 2),
      Ok(crate::ServiceRoundEncounter::NoWork(actor))
    );
    assert_eq!(Actors::actor_declarative_lifecycle(id), Some(before));
    assert_ok!(Actors::manual_trigger(RuntimeOrigin::signed(ALICE), id));
    System::set_block_number(3);
    assert_eq!(
      Actors::service_canonical_round_head(&mut meter, 3),
      Ok(crate::ServiceRoundEncounter::DeclarativeClosingCommitted(
        actor
      ))
    );
    assert_eq!(
      Actors::actor_declarative_lifecycle(id)
        .unwrap()
        .closing_intent,
      Some(DeclarativeTerminalReason::FundingThresholdCrossed)
    );
  });
}

#[test]
fn service_boundary_prefers_the_declarative_crossing_over_opening_insolvency() {
  new_test_ext().execute_with(|| {
    let (actor_id, actor, held) = arm_declarative_boundary_fixture(Some(1_000_000));
    // The installed baseline is armed at or above the threshold, so the depleted sovereign is a
    // true downward crossing rather than an unarmed baseline below `T`.
    assert_eq!(
      Actors::actor_declarative_lifecycle(actor_id)
        .unwrap()
        .funding_monitor,
      Some(DeclarativeFundingMonitor {
        previous_at_or_above_threshold: true
      })
    );
    let ring_before = crate::ServiceHeader::<Test>::get().count;
    let fees_before = fee_collections();

    System::set_block_number(2);
    let mut meter = polkadot_sdk::sp_weights::WeightMeter::with_limit(Weight::MAX);
    assert_eq!(
      Actors::service_canonical_round_head(&mut meter, 2),
      Ok(crate::ServiceRoundEncounter::DeclarativeClosingCommitted(
        actor
      )),
    );

    // The crossing won, and it beat the stock `CycleAdmissionInsufficient` decision.
    let committed = Actors::actor_declarative_lifecycle(actor_id).expect("sidecar retained");
    assert_eq!(
      committed.closing_intent,
      Some(DeclarativeTerminalReason::FundingThresholdCrossed)
    );
    assert_eq!(
      committed.close_backing_reserve, 250,
      "Close backing is retained"
    );
    assert_eq!(committed.cycle_fee_reservation, 0);
    assert_eq!(
      crate::ServiceHeader::<Test>::get().count,
      ring_before,
      "committed Closing keeps its exact ring position"
    );
    let node = crate::ServiceNodes::<Test>::get(actor_id).expect("membership retained");
    assert!(node.kind.is_cleanup_only());
    assert!(
      Actors::active_actor_view(actor_id).is_some(),
      "committing the intent destroys no Actor state"
    );
    assert_eq!(
      hold_breakdown(actor_id),
      held,
      "the retained sidecar keeps its hold and is never charged twice"
    );
    assert_eq!(fee_collections(), fees_before, "committing charges no fee");
  });
}

#[test]
fn service_boundary_falls_back_to_the_stock_opening_refusal_without_a_threshold() {
  new_test_ext().execute_with(|| {
    let (actor_id, _actor, _held) = arm_declarative_boundary_fixture(None);
    System::set_block_number(2);
    let mut meter = polkadot_sdk::sp_weights::WeightMeter::with_limit(Weight::MAX);
    // No declarative terminal wins, so the stock chain owns the same unaffordable Opening.
    assert_eq!(
      Actors::service_canonical_round_head(&mut meter, 2),
      Ok(crate::ServiceRoundEncounter::TerminallyClosed(
        CloseReason::CycleAdmissionInsufficient
      )),
    );
    assert_eq!(
      Actors::actor_declarative_lifecycle(actor_id),
      None,
      "the final Close retires the sidecar"
    );
  });
}

#[test]
fn committed_closing_admits_only_the_final_close_and_releases_every_owner_once() {
  new_test_ext().execute_with(|| {
    let (actor_id, actor, held) = arm_declarative_boundary_fixture(Some(1_000_000));
    let ring_before = crate::ServiceHeader::<Test>::get().count;
    System::set_block_number(2);
    let mut meter = polkadot_sdk::sp_weights::WeightMeter::with_limit(Weight::MAX);
    assert_eq!(
      Actors::service_canonical_round_head(&mut meter, 2),
      Ok(crate::ServiceRoundEncounter::DeclarativeClosingCommitted(
        actor
      )),
    );

    // Drain in the same round must not destroy the obligation just published by Service.
    let committed_root = fixture_storage_root();
    let mut same_round = WeightMeter::with_limit(Weight::MAX);
    assert_eq!(
      Actors::service_canonical_round_head(&mut same_round, 2),
      Ok(crate::ServiceRoundEncounter::Closed),
      "cleanup cannot run in the intent block"
    );
    assert_eq!(fixture_storage_root(), committed_root);

    // The next admitted turn performs exactly one final Close: no Step, no re-entry.
    System::set_block_number(3);
    let mut meter = polkadot_sdk::sp_weights::WeightMeter::with_limit(Weight::MAX);
    assert_eq!(
      Actors::service_canonical_round_head(&mut meter, 3),
      Ok(crate::ServiceRoundEncounter::TerminallyClosed(
        CloseReason::FundingThresholdCrossed
      )),
    );
    assert_eq!(Actors::actor_declarative_lifecycle(actor_id), None);
    assert_eq!(Actors::actor_state_hold(actor_id), None);
    assert!(Actors::active_actor_view(actor_id).is_none());
    assert_eq!(
      crate::ServiceHeader::<Test>::get().count,
      ring_before - 1,
      "only the final Close releases the ring position"
    );
    assert!(
      System::events().iter().any(|record| matches!(
        &record.event,
        RuntimeEvent::Actors(Event::ActorClosed {
          actor_id: closed,
          reason: CloseReason::FundingThresholdCrossed,
        }) if *closed == actor_id
      )),
      "the canonical close reason is the declarative terminal"
    );
    assert!(
      !System::events().iter().any(|record| matches!(
        &record.event,
        RuntimeEvent::Actors(Event::ActionFeeCharged { .. })
      )),
      "a cleanup-only membership executes no Step"
    );
    assert!(held.declarative_lifecycle > 0);

    // Nothing re-enters: the ring is empty and no second close or hold release can occur.
    System::set_block_number(4);
    let mut meter = polkadot_sdk::sp_weights::WeightMeter::with_limit(Weight::MAX);
    assert_eq!(
      Actors::service_canonical_round_head(&mut meter, 4),
      Ok(crate::ServiceRoundEncounter::Empty),
    );
    assert_eq!(Actors::actor_state_hold(actor_id), None);
  });
}

#[test]
fn a_retained_closing_head_does_not_starve_the_next_ring_member() {
  new_test_ext().execute_with(|| {
    let (actor_id, actor, held) = arm_declarative_boundary_fixture(Some(1_000_000));
    // A second plain Mutable User follows the declarative head in the same ring.
    let follower = create_user_with(
      BOB,
      Mutability::Mutable,
      manual_schedule(),
      None,
      inert_contract_steps(),
    );
    publish_live_service(follower);
    let ring_before = crate::ServiceHeader::<Test>::get().count;
    assert_eq!(ring_before, 2, "fixture owns two ring members");
    let follower_generation = crate::ServiceNodes::<Test>::get(follower)
      .expect("follower membership")
      .generation;
    let follower_actor = crate::ActorRef {
      actor_id: follower,
      generation: follower_generation,
    };

    System::set_block_number(2);
    let mut meter = WeightMeter::with_limit(Weight::MAX);
    assert_eq!(
      Actors::service_canonical_round_head(&mut meter, 2),
      Ok(crate::ServiceRoundEncounter::DeclarativeClosingCommitted(
        actor
      )),
    );
    // The retained head consumed its own turn, so the cursor reaches the follower in the same
    // round instead of re-entering the committed intent. The follower is Idle without a latch, so
    // its admitted turn reports no work, which still proves it was not starved by the head.
    let mut next = WeightMeter::with_limit(Weight::MAX);
    assert_eq!(
      Actors::service_canonical_round_head(&mut next, 2),
      Ok(crate::ServiceRoundEncounter::NoWork(follower_actor)),
    );
    assert_eq!(
      Actors::actor_declarative_lifecycle(actor_id)
        .expect("committed head retained")
        .close_backing_reserve,
      250
    );
    assert_eq!(hold_breakdown(actor_id), held);
    assert_eq!(crate::ServiceHeader::<Test>::get().count, ring_before);
    // The follower's own admitted turn precedes the head's final Close, which is next block only.
    System::set_block_number(3);
    let mut meter = WeightMeter::with_limit(Weight::MAX);
    assert_eq!(
      Actors::service_canonical_round_head(&mut meter, 3),
      Ok(crate::ServiceRoundEncounter::TerminallyClosed(
        CloseReason::FundingThresholdCrossed
      )),
    );
    assert_eq!(Actors::actor_declarative_lifecycle(actor_id), None);
    assert_eq!(crate::ServiceHeader::<Test>::get().count, ring_before - 1);
  });
}

#[test]
fn retained_intent_outside_service_defers_only_cleanup_not_the_following_turn() {
  new_test_ext().execute_with(|| {
    let (id, actor, held) = arm_declarative_boundary_fixture(Some(1_000_000));
    let peer = create_user_with(
      BOB,
      Mutability::Mutable,
      manual_schedule(),
      None,
      inert_contract_steps(),
    );
    publish_live_service(peer);
    let original = crate::ServiceNodes::<Test>::get(id).unwrap();
    assert_eq!(original.next.actor_id, peer);
    System::set_block_number(2);
    let header = crate::ServiceHeader::<Test>::get();
    assert_ok!(Actors::enter_declarative_closing(
      id,
      DeclarativeTerminalReason::OwnerInitiated
    ));
    assert_eq!(crate::ServiceHeader::<Test>::get(), header);
    let mut meter = WeightMeter::with_limit(Weight::MAX);
    assert_eq!(
      Actors::service_canonical_round_head(&mut meter, 2),
      Ok(crate::ServiceRoundEncounter::NoWork(actor))
    );
    assert_eq!(
      Actors::service_canonical_round_head(&mut meter, 2),
      Ok(crate::ServiceRoundEncounter::NoWork(original.next))
    );
    assert_eq!(
      Actors::service_canonical_round_head(&mut meter, 2),
      Ok(crate::ServiceRoundEncounter::Closed)
    );
    let node = crate::ServiceNodes::<Test>::get(id).unwrap();
    assert_eq!(
      (node.previous, node.next),
      (original.previous, original.next)
    );
    assert_eq!(node.eligible_from, 3);
    assert_eq!(Actors::actor_processes(id).unwrap().last_attempted, None);
    assert_eq!(hold_breakdown(id), held);
    let ActorEligibility::Active(view) = Actors::actor_eligibility(id).unwrap() else {
      panic!("retained cleanup")
    };
    assert_eq!(
      view.eligibility.execution_phase,
      ActorExecutionPhase::WaitingBlock(3)
    );
    System::set_block_number(3);
    assert_eq!(
      Actors::service_canonical_round_head(&mut meter, 3),
      Ok(crate::ServiceRoundEncounter::TerminallyClosed(
        CloseReason::OwnerInitiated
      ))
    );
  });
}

#[test]
fn retained_publication_refuses_freeze_and_block_overflow_without_consuming_readiness() {
  new_test_ext().execute_with(|| {
    let (id, _, _) = arm_declarative_boundary_fixture(Some(1_000_000));
    let publish =
      || Actors::enter_declarative_closing(id, DeclarativeTerminalReason::OwnerInitiated);
    assert_ok!(Actors::set_global_circuit_breaker(
      RuntimeOrigin::root(),
      true
    ));
    assert_noop!(publish(), Error::<Test>::GlobalCircuitBreakerActive);
    assert_ok!(Actors::set_global_circuit_breaker(
      RuntimeOrigin::root(),
      false
    ));
    System::set_block_number(u64::MAX);
    assert_noop!(publish(), Error::<Test>::ActorInvariant);
    assert!(Actors::pending_signal(id));
  });
}

#[test]
fn closing_retires_paid_readiness_and_manual_reactivation_is_refused() {
  new_test_ext().execute_with(|| {
    let (id, _, _) = arm_declarative_boundary_fixture(Some(1_000_000));
    assert!(Actors::actor_hot(id).unwrap().pending_signal);
    let fees = fee_collections();
    commit_declarative_closing(id);
    assert!(!Actors::actor_hot(id).unwrap().pending_signal);
    assert_eq!(
      crate::plan_canonical_occurrence(
        CycleState::Idle,
        false,
        Actors::actor_processes(id).unwrap(),
        2
      ),
      Err(crate::CanonicalOccurrenceError::InvalidResidence)
    );
    assert_ok!(MockAssetOps::mint(
      &sovereign_account(id),
      TestAsset::Native,
      10_000_000_000
    ));
    assert_noop!(
      Actors::manual_trigger(RuntimeOrigin::signed(ALICE), id),
      Error::<Test>::DeclarativeLifecycleInvariant
    );
    assert_eq!(fee_collections(), fees);
  });
}

#[test]
fn closing_address_event_is_balance_only_without_republishing_pending() {
  new_test_ext().execute_with(|| {
    let id = create_user_with(
      ALICE,
      Mutability::Mutable,
      percentage_trigger_schedule(),
      None,
      inert_contract_steps(),
    );
    assert_ok!(Actors::set_declarative_lifecycle(
      id,
      250,
      declarative_policy()
    ));
    assert_ok!(Actors::enter_declarative_closing(
      id,
      DeclarativeTerminalReason::OwnerInitiated
    ));
    let sovereign = sovereign_account(id);
    assert_ok!(MockAssetOps::mint(
      &sovereign,
      TestAsset::Native,
      10_000_000_000
    ));
    let fees = fee_collections();
    let root = fixture_storage_root();
    signal_percentage_trigger(id, TestAsset::Native);
    assert_eq!(fixture_storage_root(), root);
    assert_eq!(fee_collections(), fees);
    assert!(!Actors::actor_hot(id).unwrap().pending_signal);
    assert!(
      crate::ServiceNodes::<Test>::get(id)
        .unwrap()
        .kind
        .is_cleanup_only()
    );
  });
}

// --- Cohort 5: acceptance row 5 Freeze and Control ---

/// Drives one declarative fixture to a committed cleanup-only `Closing` through a real Service call
/// and returns the held breakdown captured before the commit.
fn commit_declarative_closing(actor_id: ActorId) -> crate::ActorRef {
  let generation = crate::ServiceNodes::<Test>::get(actor_id)
    .expect("fixture owns a Service membership")
    .generation;
  let actor = crate::ActorRef {
    actor_id,
    generation,
  };
  System::set_block_number(2);
  let mut meter = polkadot_sdk::sp_weights::WeightMeter::with_limit(Weight::MAX);
  assert_eq!(
    Actors::service_canonical_round_head(&mut meter, 2),
    Ok(crate::ServiceRoundEncounter::DeclarativeClosingCommitted(
      actor
    )),
  );
  assert_eq!(
    Actors::actor_declarative_lifecycle(actor_id)
      .expect("sidecar retained")
      .closing_intent,
    Some(DeclarativeTerminalReason::FundingThresholdCrossed)
  );
  actor
}

#[test]
fn closing_contract_cannot_be_replaced_but_an_exact_noop_is_still_inert() {
  new_test_ext().execute_with(|| {
    let (id, _, _) = arm_declarative_boundary_fixture(Some(1_000_000));
    commit_declarative_closing(id);
    System::set_block_number(3);
    let mut contract = Actors::actor_contract(id).unwrap();
    let before = fixture_storage_root();
    assert_ok!(Actors::update_contract(
      RuntimeOrigin::signed(ALICE),
      id,
      contract.clone()
    ));
    assert_eq!(fixture_storage_root(), before);
    contract.trigger = Trigger::cadenced(20);
    assert_noop!(
      Actors::update_contract(RuntimeOrigin::signed(BOB), id, contract.clone()),
      Error::<Test>::NotOwner
    );
    assert_noop!(
      Actors::update_contract(RuntimeOrigin::signed(ALICE), id, contract),
      Error::<Test>::DeclarativeLifecycleInvariant
    );
  });
}

#[test]
fn deactivation_retires_only_the_active_epoch_and_rollback_restores_it() {
  use polkadot_sdk::frame_support::traits::fungible::InspectHold;

  new_test_ext().execute_with(|| {
    let fee_sink = TestFeeSink::get();
    let creation = TestActorCreationFee::get();
    let sink_before = native_balance(&fee_sink);
    let id = create_user_with(
      ALICE,
      Mutability::Mutable,
      timer_schedule(20),
      None,
      inert_contract_steps(),
    );
    let contract = Actors::actor_contract(id).unwrap();
    let sovereign = sovereign_account(id);
    let reason: RuntimeHoldReason = crate::HoldReason::ActorState.into();
    let owner_hold = || Balances::balance_on_hold(&reason, &ALICE);
    let ordinary = hold_breakdown(id);
    assert_ok!(Actors::set_declarative_lifecycle(
      id,
      creation,
      declarative_policy()
    ));
    let active = hold_breakdown(id);
    assert!(active.declarative_lifecycle > 0);
    assert_eq!(owner_hold(), hold_total(&active));
    let owner_before = native_balance(&ALICE);
    let custody = native_balance(&sovereign);
    assert!(custody > 0);
    let fees = fee_collections();
    assert_eq!(native_balance(&fee_sink), sink_before + creation);
    System::set_block_number(2);
    // Inject failure after hold reconciliation and event publication, not before detachment.
    set_fail_create_checkpoint(true);
    assert_noop!(
      Actors::deactivate_actor(RuntimeOrigin::signed(ALICE), id),
      DispatchError::Other("AtomicityCreateCheckpointFailed")
    );
    set_fail_create_checkpoint(false);
    assert_eq!(owner_hold(), hold_total(&active));
    assert!(crate::TriggerDeadlineHandles::<Test>::contains_key(id));
    assert_eq!(
      Actors::actor_declarative_lifecycle(id)
        .unwrap()
        .close_backing_reserve,
      creation
    );

    assert_ok!(Actors::deactivate_actor(RuntimeOrigin::signed(ALICE), id));
    assert_eq!(Actors::actor_declarative_lifecycle(id), None);
    assert_eq!(Actors::actor_processes(id), None);
    assert!(!crate::TriggerDeadlineHandles::<Test>::contains_key(id));
    let dormant = hold_breakdown(id);
    assert!(dormant.identity > 0);
    assert_eq!(hold_total(&dormant), dormant.identity);
    assert_eq!(owner_hold(), dormant.identity);
    assert_eq!(
      native_balance(&ALICE),
      owner_before + hold_total(&active) - dormant.identity
    );
    assert_eq!(native_balance(&sovereign), custody);
    assert_eq!(native_balance(&fee_sink), sink_before + creation);
    assert_eq!(fee_collections(), fees);
    #[cfg(feature = "try-runtime")]
    assert_ok!(Actors::do_try_state());

    System::set_block_number(3);
    assert_ok!(Actors::activate_actor(
      RuntimeOrigin::signed(ALICE),
      id,
      contract
    ));
    assert_eq!(Actors::actor_declarative_lifecycle(id), None);
    assert_eq!(hold_breakdown(id), ordinary);
    assert_eq!(owner_hold(), hold_total(&ordinary));
    assert_eq!(native_balance(&sovereign), custody);
    assert_eq!(native_balance(&fee_sink), sink_before + creation);
    assert_eq!(fee_collections(), fees);
    #[cfg(feature = "try-runtime")]
    assert_ok!(Actors::do_try_state());
  });
}

#[test]
fn disabled_gate_cannot_close_an_active_actor_carrying_a_sidecar() {
  use polkadot_sdk::frame_support::traits::fungible::InspectHold;

  new_test_ext().execute_with(|| {
    let id = scheduled_closing_source(false);
    let sovereign = sovereign_account(id);
    let reason: RuntimeHoldReason = crate::HoldReason::ActorState.into();
    let held = hold_breakdown(id);
    let custody = native_balance(&sovereign);
    assert!(held.declarative_lifecycle > 0);
    assert!(custody > 0);
    System::set_block_number(2);
    set_declarative_lifecycle_gate(false);
    assert_noop!(
      Actors::close_actor(RuntimeOrigin::signed(ALICE), id),
      Error::<Test>::DeclarativeLifecycleUnavailable
    );
    assert_eq!(
      hold_breakdown(id),
      held,
      "a refused close keeps the whole hold, sidecar component included"
    );
    assert_eq!(
      Balances::balance_on_hold(&reason, &ALICE),
      hold_total(&held),
      "owner backing still matches the retained hold"
    );
    assert_eq!(
      native_balance(&sovereign),
      custody,
      "a refused close keeps the sovereign custody backing"
    );
    assert!(crate::DeadlineHandles::<Test>::contains_key(id));
    assert!(Actors::actor_declarative_lifecycle(id).is_some());
    assert!(Actors::active_actor_view(id).is_some());

    set_declarative_lifecycle_gate(true);
    assert_ok!(Actors::enter_declarative_closing(
      id,
      DeclarativeTerminalReason::OwnerInitiated
    ));
    run_canonical_block_at(3, Weight::MAX);
    assert_eq!(
      Actors::actor_declarative_lifecycle(id),
      None,
      "a gated close retires the sidecar it priced"
    );
    assert_eq!(Actors::actor_state_hold(id), None);
    assert!(!crate::DeadlineHandles::<Test>::contains_key(id));
    assert_eq!(Balances::balance_on_hold(&reason, &ALICE), 0);
    #[cfg(feature = "try-runtime")]
    assert_ok!(Actors::do_try_state());
  });
}

#[test]
fn disabled_gate_still_closes_an_ordinary_actor_without_a_sidecar() {
  new_test_ext().execute_with(|| {
    let id = create_user_with(
      ALICE,
      Mutability::Mutable,
      manual_schedule(),
      None,
      inert_contract_steps(),
    );
    assert_eq!(Actors::actor_declarative_lifecycle(id), None);
    System::set_block_number(2);
    set_declarative_lifecycle_gate(false);
    assert_ok!(Actors::close_actor(RuntimeOrigin::signed(ALICE), id));
    assert_eq!(Actors::actor_state_hold(id), None);
    assert!(Actors::active_actor_view(id).is_none());
  });
}

#[test]
fn disabled_profile_cannot_close_a_sidecar_even_without_a_recorded_component() {
  new_test_ext().execute_with(|| {
    let id = create_user_with(
      ALICE,
      Mutability::Mutable,
      manual_schedule(),
      None,
      inert_contract_steps(),
    );
    // Prepared orphan: a zero component is not proof of absence on a switchable host.
    assert_eq!(hold_breakdown(id).declarative_lifecycle, 0);
    crate::ActorDeclarativeLifecycles::<Test>::insert(
      id,
      declarative_state(declarative_policy(), 250),
    );
    set_declarative_lifecycle_gate(false);
    System::set_block_number(2);
    assert_noop!(
      Actors::close_actor(RuntimeOrigin::signed(ALICE), id),
      Error::<Test>::DeclarativeLifecycleUnavailable
    );
  });
}

#[test]
fn deactivation_cannot_price_an_unavailable_sidecar_as_dormant_state() {
  new_test_ext().execute_with(|| {
    let id = scheduled_closing_source(false);
    System::set_block_number(2);
    set_declarative_lifecycle_gate(false);
    assert_noop!(
      Actors::deactivate_actor(RuntimeOrigin::signed(ALICE), id),
      Error::<Test>::StateHoldInvariant
    );
    set_declarative_lifecycle_gate(true);
    assert!(crate::DeadlineHandles::<Test>::contains_key(id));
    #[cfg(feature = "try-runtime")]
    assert_ok!(Actors::do_try_state());
  });
}

#[test]
fn deactivation_cannot_discard_unsettled_cycle_backing() {
  new_test_ext().execute_with(|| {
    let id = scheduled_closing_source(false);
    // Prepared outstanding liability, not a claim that Opening already reserves it.
    crate::ActorDeclarativeLifecycles::<Test>::mutate(id, |state| {
      state.as_mut().unwrap().cycle_fee_reservation = 100;
    });
    System::set_block_number(2);
    assert_noop!(
      Actors::deactivate_actor(RuntimeOrigin::signed(ALICE), id),
      Error::<Test>::DeclarativeLifecycleInvariant
    );
  });
}

#[test]
fn closing_cannot_be_deactivated_before_the_service_turn() {
  new_test_ext().execute_with(|| {
    let (id, _, _) = arm_declarative_boundary_fixture(Some(1_000_000));
    commit_declarative_closing(id);
    System::set_block_number(3);
    assert_noop!(
      Actors::deactivate_actor(RuntimeOrigin::signed(BOB), id),
      Error::<Test>::NotOwner
    );
    assert_noop!(
      Actors::deactivate_actor(RuntimeOrigin::signed(ALICE), id),
      Error::<Test>::DeclarativeLifecycleInvariant
    );
    let mut meter = WeightMeter::with_limit(Weight::MAX);
    assert_eq!(
      Actors::service_canonical_round_head(&mut meter, 3),
      Ok(crate::ServiceRoundEncounter::TerminallyClosed(
        CloseReason::FundingThresholdCrossed
      ))
    );
  });
}

#[test]
fn sidecar_write_cannot_fabricate_or_replace_an_intent() {
  new_test_ext().execute_with(|| {
    let (id, _, _) = arm_declarative_boundary_fixture(Some(1_000_000));
    let original = Actors::actor_declarative_lifecycle(id).unwrap();
    let mut fabricated = original;
    fabricated.closing_intent = Some(DeclarativeTerminalReason::OwnerInitiated);
    assert_noop!(
      Actors::put_declarative_lifecycle_state(id, fabricated),
      Error::<Test>::DeclarativeLifecycleInvariant
    );
    commit_declarative_closing(id);
    assert_noop!(
      Actors::put_declarative_lifecycle_state(id, original),
      Error::<Test>::DeclarativeLifecycleInvariant
    );
  });
}

#[test]
fn sidecar_removal_cannot_orphan_a_committed_cleanup_member() {
  new_test_ext().execute_with(|| {
    let (id, _, _) = arm_declarative_boundary_fixture(Some(1_000_000));
    commit_declarative_closing(id);
    assert_noop!(
      Actors::remove_declarative_lifecycle_state(id),
      Error::<Test>::DeclarativeLifecycleInvariant
    );
    #[cfg(feature = "try-runtime")]
    assert_ok!(Actors::do_try_state());
  });
}

#[test]
fn owner_close_cannot_replace_a_service_intent_or_bypass_its_turn() {
  new_test_ext().execute_with(|| {
    let (id, _, held) = arm_declarative_boundary_fixture(Some(1_000_000));
    commit_declarative_closing(id);
    let fees = fee_collections();
    for block in [2, 3] {
      System::set_block_number(block);
      assert_noop!(
        Actors::close_actor(RuntimeOrigin::signed(BOB), id),
        Error::<Test>::NotOwner
      );
      assert_noop!(
        Actors::close_actor(RuntimeOrigin::signed(ALICE), id),
        Error::<Test>::DeclarativeLifecycleInvariant
      );
      assert_eq!(hold_breakdown(id), held);
      assert_eq!(fee_collections(), fees);
    }
    let mut meter = WeightMeter::with_limit(Weight::MAX);
    assert_eq!(
      Actors::service_canonical_round_head(&mut meter, 3),
      Ok(crate::ServiceRoundEncounter::TerminallyClosed(
        CloseReason::FundingThresholdCrossed
      ))
    );
    assert_eq!(Actors::actor_state_hold(id), None);
    assert_eq!(fee_collections(), fees);
  });
}

#[test]
fn sweep_cannot_consume_a_committed_safety_terminal_even_with_the_same_reason() {
  new_test_ext().execute_with(|| {
    let (id, actor, _) = arm_declarative_boundary_fixture(Some(1_000_000));
    // Unlike a crossing, this terminal remains visible to both ordinary sweep classifiers.
    set_actor_cycle_nonce_coherent(id, u64::MAX);
    System::set_block_number(2);
    let mut meter = WeightMeter::with_limit(Weight::MAX);
    assert_eq!(
      Actors::service_canonical_round_head(&mut meter, 2),
      Ok(crate::ServiceRoundEncounter::DeclarativeClosingCommitted(
        actor
      ))
    );
    assert_eq!(
      Actors::actor_declarative_lifecycle(id)
        .unwrap()
        .closing_intent,
      Some(DeclarativeTerminalReason::Safety(
        CloseReason::CycleNonceExhausted
      ))
    );
    assert_noop!(
      Actors::permissionless_sweep(RuntimeOrigin::signed(BOB), id),
      Error::<Test>::DeclarativeLifecycleInvariant
    );
    System::set_block_number(3);
    assert_noop!(
      Actors::permissionless_sweep_many(RuntimeOrigin::signed(BOB), vec![id].try_into().unwrap()),
      Error::<Test>::DeclarativeLifecycleInvariant
    );
    let mut meter = WeightMeter::with_limit(Weight::MAX);
    assert_eq!(
      Actors::service_canonical_round_head(&mut meter, 3),
      Ok(crate::ServiceRoundEncounter::TerminallyClosed(
        CloseReason::CycleNonceExhausted
      ))
    );
  });
}

#[test]
fn freeze_preserves_the_committed_intent_ring_place_and_close_backing() {
  new_test_ext().execute_with(|| {
    let (actor_id, _actor, held) = arm_declarative_boundary_fixture(Some(1_000_000));
    let ring_before = crate::ServiceHeader::<Test>::get().count;
    let actor = commit_declarative_closing(actor_id);
    let committed = Actors::actor_declarative_lifecycle(actor_id).expect("sidecar retained");
    let fees_before = fee_collections();

    // Freeze before the block's prepass reaches the committed obligation: the block-local halt is
    // installed by the prepass it blocks, which is exactly the contract under test here.
    System::set_block_number(3);
    assert_ok!(Actors::set_global_circuit_breaker(
      RuntimeOrigin::root(),
      true
    ));
    Actors::on_initialize(3);
    run_prepass();
    let mut meter = polkadot_sdk::sp_weights::WeightMeter::with_limit(Weight::MAX);
    assert_eq!(
      Actors::service_canonical_round_head(&mut meter, 3),
      Ok(crate::ServiceRoundEncounter::BreakerRefused(actor)),
      "a frozen machine defers the committed cleanup obligation instead of destroying it",
    );

    assert_eq!(
      Actors::actor_declarative_lifecycle(actor_id),
      Some(committed),
      "freeze preserves the exact intent, Close backing and Cycle reservation"
    );
    assert_eq!(
      crate::ServiceHeader::<Test>::get().count,
      ring_before,
      "freeze preserves the exact ring position"
    );
    assert!(
      crate::ServiceNodes::<Test>::get(actor_id).is_some_and(|node| node.kind.is_cleanup_only()),
      "freeze preserves the cleanup-only membership"
    );
    assert!(Actors::active_actor_view(actor_id).is_some());
    assert_eq!(hold_breakdown(actor_id), held, "freeze releases no hold");
    assert_eq!(fee_collections(), fees_before, "freeze charges no fee");

    // Same-block thaw must not clear the block-local halt that freeze installed.
    assert_ok!(Actors::set_global_circuit_breaker(
      RuntimeOrigin::root(),
      false
    ));
    assert!(
      Actors::block_resource_state().is_some_and(|state| state.optional_actor_work_halted()),
      "same-block thaw retains the block-local halt"
    );

    // A later admitted block performs only the final Close, exactly once.
    System::set_block_number(4);
    let mut meter = polkadot_sdk::sp_weights::WeightMeter::with_limit(Weight::MAX);
    assert_eq!(
      Actors::service_canonical_round_head(&mut meter, 4),
      Ok(crate::ServiceRoundEncounter::TerminallyClosed(
        CloseReason::FundingThresholdCrossed
      )),
    );
    assert_eq!(Actors::actor_declarative_lifecycle(actor_id), None);
    assert_eq!(Actors::actor_state_hold(actor_id), None);
    assert_eq!(crate::ServiceHeader::<Test>::get().count, ring_before - 1);
    assert!(!System::events().iter().any(|record| matches!(
      &record.event,
      RuntimeEvent::Actors(Event::ActionFeeCharged { .. })
    )));
  });
}

fn closing_inspection() -> Weight {
  use crate::WeightInfo;
  TestWeightInfo::service_round_begin_populated()
    .checked_add(&TestWeightInfo::service_round_probe_eligible())
    .unwrap()
    .checked_add(&TestWeightInfo::scheduler_actor_state_probe())
    .unwrap()
}

fn closing_drain() -> crate::BlockResourceState<u64> {
  let mut ledger = crate::BlockResourceState::new(System::block_number());
  assert_ok!(ledger.begin_prepass(<Test as crate::Config>::BlockResourceBudget::get()));
  assert_ok!(ledger.open_external_phase());
  assert_ok!(ledger.begin_drain());
  ledger
}

// A caller-owned allowance must constrain the turn even with an unlimited meter.
// Both paths settle the incurred Control exactly once, including on internal failure.
fn serve_closing(
  ledger: &mut crate::BlockResourceState<u64>,
  caller_reserved: bool,
  limit: Weight,
  incurred: Weight,
) -> Result<crate::ServiceRoundEncounter, crate::ServiceRoundError> {
  use crate::BlockResourceDomain::{ActorControl, ActorDrainEffect};
  let now = System::block_number();
  let limits = <Test as crate::Config>::BlockResourceBudget::get().limits();
  let fees = fee_collections();
  let prior = ledger.usage().actor_control_used();
  let mut meter = WeightMeter::with_limit(if caller_reserved { Weight::MAX } else { limit });
  let result = if caller_reserved {
    let mut pass = ledger.reserve(limits, ActorControl, limit).unwrap();
    let result = Actors::service_canonical_round_head_with_reserved_control(
      &mut meter,
      now,
      ledger,
      limits,
      ActorDrainEffect,
      limit,
    );
    assert_ok!(ledger.settle(&mut pass, meter.consumed()));
    result
  } else {
    Actors::service_canonical_round_head_with_resources(
      &mut meter,
      now,
      ledger,
      limits,
      ActorDrainEffect,
    )
  };
  assert_eq!(meter.consumed(), incurred);
  assert_eq!(
    ledger.usage().actor_control_used(),
    prior.checked_add(&incurred).unwrap()
  );
  assert_eq!(ledger.usage().actor_effect_used(), Weight::zero());
  assert_eq!(ledger.outstanding_reservations(), 0);
  assert_eq!(fee_collections(), fees);
  result
}

/// Exercise the same prepared head through the two Service Control owners. Derive the
/// limits from the mock declarations, never from a previous successful meter reading.
fn check_closing_control(caller_reserved: bool) {
  use crate::{DeclarativeLifecycleGate, ServiceRoundEncounter, ServiceRoundError};
  use polkadot_sdk::frame_support::{
    storage::{TransactionOutcome, with_transaction_unchecked},
    traits::fungible::InspectHold,
  };

  new_test_ext().execute_with(|| {
    let (id, actor, held) = arm_declarative_boundary_fixture(Some(1_000_000));
    let reason: RuntimeHoldReason = crate::HoldReason::ActorState.into();
    let owner_hold = || Balances::balance_on_hold(&reason, &ALICE);
    let sovereign = sovereign_account(id);
    let inspection = closing_inspection();
    let intent = MockDeclarativeLifecycleGate::closing_intent_control().unwrap();
    for (now, suffix, expected) in [
      (
        2,
        intent,
        ServiceRoundEncounter::DeclarativeClosingCommitted(actor),
      ),
      (
        3,
        Actors::close_cleanup_weight_upper(),
        ServiceRoundEncounter::TerminallyClosed(CloseReason::FundingThresholdCrossed),
      ),
    ] {
      System::set_block_number(now);
      if now == 3 {
        // Restoring solvency after intent cannot resurrect the Actor or fund a new Cycle.
        assert_ok!(MockAssetOps::mint(
          &sovereign,
          TestAsset::Native,
          10_000_000
        ));
        assert!(native_balance(&sovereign) > 1_000_000);
      }
      let custody = native_balance(&sovereign);
      assert_eq!(owner_hold(), hold_total(&held));
      let before = fixture_storage_root();
      assert!(suffix.ref_time() > 0 && suffix.proof_size() > 0);
      let complete = inspection.checked_add(&suffix).unwrap();
      let mut ledger = closing_drain();
      let mut serve =
        |limit, incurred| serve_closing(&mut ledger, caller_reserved, limit, incurred);

      for deficit in [Weight::from_parts(1, 0), Weight::from_parts(0, 1)] {
        assert_eq!(
          serve(complete.checked_sub(&deficit).unwrap(), inspection),
          Err(ServiceRoundError::InsufficientWeight)
        );
        assert_eq!(
          fixture_storage_root(),
          before,
          "refusal changed the head at {now}"
        );
      }

      // Roll back a successful transition at its enclosing storage boundary. The meter
      // and the frozen ledger live outside storage and must retain the full receipt.
      let mut admitted = || {
        assert_eq!(serve(complete, complete), Ok(expected));
        assert_eq!(native_balance(&sovereign), custody);
        if now == 2 {
          let state = Actors::actor_declarative_lifecycle(id).unwrap();
          assert_eq!(
            state.closing_intent,
            Some(DeclarativeTerminalReason::FundingThresholdCrossed)
          );
          assert_eq!(state.close_backing_reserve, 250);
          assert_eq!(owner_hold(), hold_total(&held));
        } else {
          assert_eq!(owner_hold(), 0);
          assert_eq!(Actors::actor_state_hold(id), None);
          assert_eq!(Actors::actor_declarative_lifecycle(id), None);
          assert_eq!(Actors::actor_processes(id), None);
          assert!(!crate::ServiceNodes::<Test>::contains_key(id));
        }
        #[cfg(feature = "try-runtime")]
        assert_ok!(Actors::do_try_state());
      };
      with_transaction_unchecked(|| {
        admitted();
        TransactionOutcome::Rollback(())
      });
      assert_eq!(
        fixture_storage_root(),
        before,
        "rollback lost the source at {now}"
      );
      admitted();
      let pair = inspection.checked_add(&complete).unwrap();
      assert_eq!(
        ledger.usage().actor_control_used(),
        pair.checked_add(&pair).unwrap(),
        "two inspections plus both admitted turns, including the rollback"
      );
      assert_ok!(ledger.finish_drain());
    }
  });
}

#[test]
fn admitted_cleanup_hold_failure_restores_the_head_but_retains_control_and_halts() {
  use crate::{BlockResourceDomain, BlockResourceError, ServiceRoundEncounter, ServiceRoundError};
  use polkadot_sdk::frame_support::traits::{
    fungible::{InspectHold, MutateHold},
    tokens::Precision,
  };

  for caller_reserved in [false, true] {
    new_test_ext().execute_with(|| {
      let (id, actor, held) = arm_declarative_boundary_fixture(Some(1_000_000));
      commit_declarative_closing(id);
      let sovereign = sovereign_account(id);
      assert_ok!(MockAssetOps::mint(
        &sovereign,
        TestAsset::Native,
        10_000_000
      ));
      let custody = native_balance(&sovereign);
      let fees = fee_collections();
      let reason: RuntimeHoldReason = crate::HoldReason::ActorState.into();
      let owner_hold = || Balances::balance_on_hold(&reason, &ALICE);
      assert_eq!(owner_hold(), hold_total(&held));
      let intent = Actors::actor_declarative_lifecycle(id).unwrap();
      assert_eq!(intent.close_backing_reserve, 250);
      let complete = closing_inspection()
        .checked_add(&Actors::close_cleanup_weight_upper())
        .unwrap();

      // Prepared ledger inconsistency: the Actor record still requires the full exact release.
      // No enclosing storage rollback shields the Service transaction under test.
      System::set_block_number(3);
      assert_eq!(
        Balances::release(&reason, &ALICE, 1, Precision::Exact),
        Ok(1)
      );
      let before = fixture_storage_root();
      let mut ledger = closing_drain();
      assert_eq!(
        serve_closing(&mut ledger, caller_reserved, complete, complete),
        Err(ServiceRoundError::ProcessResidenceMismatch)
      );
      assert_eq!(fixture_storage_root(), before);
      assert_eq!(crate::ServiceHeader::<Test>::get().cursor, Some(actor));
      assert_eq!(Actors::actor_declarative_lifecycle(id), Some(intent));
      assert_eq!(hold_breakdown(id), held);
      assert_eq!(owner_hold(), hold_total(&held) - 1);
      assert_eq!(native_balance(&sovereign), custody);
      assert!(ledger.optional_actor_work_halted());
      assert!(matches!(
        ledger.reserve(
          <Test as crate::Config>::BlockResourceBudget::get().limits(),
          BlockResourceDomain::ActorControl,
          complete
        ),
        Err(BlockResourceError::OptionalActorWorkHalted)
      ));
      assert_ok!(ledger.finish_drain());

      // Repair only the deliberately removed unit. A fresh block can now retire the same intent.
      assert_ok!(Balances::hold(&reason, &ALICE, 1));
      #[cfg(feature = "try-runtime")]
      assert_ok!(Actors::do_try_state());
      System::set_block_number(4);
      let mut next = closing_drain();
      assert_eq!(
        serve_closing(&mut next, caller_reserved, complete, complete),
        Ok(ServiceRoundEncounter::TerminallyClosed(
          CloseReason::FundingThresholdCrossed
        ))
      );
      assert!(!next.optional_actor_work_halted());
      assert_ok!(next.finish_drain());
      assert_eq!(
        System::events()
          .iter()
          .filter(|record| matches!(
            &record.event,
            RuntimeEvent::Actors(Event::ActorClosed {
              actor_id, reason: CloseReason::FundingThresholdCrossed
            }) if *actor_id == id
          ))
          .count(),
        1
      );
      assert_eq!(owner_hold(), 0);
      assert_eq!(Actors::actor_declarative_lifecycle(id), None);
      assert_eq!(crate::ServiceHeader::<Test>::get().count, 0);
      assert_eq!(native_balance(&sovereign), custody);
      assert_eq!(fee_collections(), fees);
      #[cfg(feature = "try-runtime")]
      assert_ok!(Actors::do_try_state());
    });
  }
}

#[test]
fn closing_control_refusal_and_admitted_rollback_settle_direct_service_work() {
  check_closing_control(false);
}

#[test]
fn closing_control_refusal_and_admitted_rollback_use_the_pass_reservation_once() {
  check_closing_control(true);
}
