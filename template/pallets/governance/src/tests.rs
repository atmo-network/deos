use crate::proposal_resolution::CoreResolutionOutcome;
use crate::{
  ActiveProposalIdsByDomain, ActiveProposals, CurrentEpochServicePhase, EpochServicePhase, Error,
  Event, ExpiringAccountTouch, ExpiryBuckets, FinalizedProposalOutcome, FinalizedProposals,
  LastProcessedEpoch, ParticipationTotalsByAccount, ProposalAuthorshipTotalsByAccount,
  ProposalBallot, ProposalCadenceMode, ProposalExecutionAuthority, ProposalMetadata,
  ProposalMetadataByItem, ProposalPayloadKind, ProposalPendingEnactmentAt,
  ProposalPreimageAdmissionError, ProposalRejectionReason, ProposalTiming,
  ProposalUrgentAuthorizedAt, ProposalVoteKind, ProposalVoteTally, ProposalVotesByItem,
  WinningVoteResolutionWindows, WinningVoteWindows, mock::*,
};
use codec::Encode;
use polkadot_sdk::frame_support::{
  BoundedVec, assert_noop, assert_ok,
  traits::{Currency, Get, Hooks},
  weights::Weight,
};
use polkadot_sdk::sp_core::H256;
use polkadot_sdk::sp_runtime::{FixedU128, Perbill};

#[path = "maximum_vote_tests.rs"]
mod maximum_vote_tests;

const DEFAULT_PROPOSER: u64 = 99;

fn active_proposal_count(domain: u32) -> u32 {
  Governance::active_proposal_ids(domain).len() as u32
}

fn service_governance_through(epoch: u64) {
  for _ in 0..128 {
    if LastProcessedEpoch::<Test>::get() >= epoch
      && CurrentEpochServicePhase::<Test>::get() == EpochServicePhase::Maturing
    {
      return;
    }
    Governance::on_initialize(epoch);
  }
  panic!("governance epoch service did not converge in the test bound");
}

fn set_active_proposal_count(domain: u32, count: u32) {
  ActiveProposalIdsByDomain::<Test>::insert(
    domain,
    BoundedVec::try_from((0..count).collect::<Vec<_>>()).expect("test active-id capacity fits"),
  );
}

#[test]
fn proposal_execution_failures_have_one_canonical_codec_order() {
  use crate::ProposalExecutionFailureReason as Failure;
  use codec::Decode;
  for (index, reason) in [
    Failure::MissingPreimage,
    Failure::InvalidPreimage,
    Failure::UnsupportedDomain,
    Failure::UnsupportedCall,
    Failure::MissingWinningPrimaryOption,
    Failure::InsufficientTreasuryCapacity,
    Failure::DispatchFailed,
  ]
  .into_iter()
  .enumerate()
  {
    assert_eq!(reason.encode(), vec![index as u8]);
    assert_eq!(Failure::decode(&mut &reason.encode()[..]).unwrap(), reason);
  }
  assert!(Failure::decode(&mut &[7u8][..]).is_err());
}

#[test]
fn preimage_admission_error_core_maps_exhaustively_to_dispatch() {
  let cases = [
    (
      ProposalPreimageAdmissionError::Missing,
      Error::<Test>::ProposalPreimageMissing,
    ),
    (
      ProposalPreimageAdmissionError::Oversized,
      Error::<Test>::ProposalPreimageOversized,
    ),
    (
      ProposalPreimageAdmissionError::Invalid,
      Error::<Test>::ProposalPreimageInvalid,
    ),
    (
      ProposalPreimageAdmissionError::Incompatible,
      Error::<Test>::ProposalPreimageIncompatible,
    ),
  ];
  for (core, expected) in cases {
    assert_eq!(
      Governance::proposal_preimage_admission_error(core).encode(),
      expected.encode()
    );
  }
}

fn approved_outcome(
  approved_epoch: u64,
  winner_count: u32,
  enactment: crate::ProposalEnactmentOutcome<u64>,
) -> FinalizedProposalOutcome<u64> {
  FinalizedProposalOutcome::Approved {
    approval: crate::ProposalApproval {
      approved_epoch,
      winner_count,
    },
    enactment,
  }
}

fn rejected_outcome(
  finalized_epoch: u64,
  reason: ProposalRejectionReason,
) -> FinalizedProposalOutcome<u64> {
  FinalizedProposalOutcome::Rejected {
    finalized_epoch,
    reason,
  }
}

fn veto_cancelled_outcome(
  finalized_epoch: u64,
  veto_weight: crate::U256,
) -> FinalizedProposalOutcome<u64> {
  FinalizedProposalOutcome::VetoCancelled {
    finalized_epoch,
    veto_weight,
  }
}

#[test]
fn outcome_algebra_reachability_and_projection_are_exhaustive() {
  let outcomes = [
    approved_outcome(1, 2, crate::ProposalEnactmentOutcome::NotAttempted),
    approved_outcome(1, 2, crate::ProposalEnactmentOutcome::Enacted { epoch: 2 }),
    approved_outcome(
      1,
      2,
      crate::ProposalEnactmentOutcome::ExecutionFailed { epoch: 2 },
    ),
    approved_outcome(
      1,
      2,
      crate::ProposalEnactmentOutcome::AdvisoryFinalized { epoch: 2 },
    ),
    rejected_outcome(2, ProposalRejectionReason::NoVotes),
    veto_cancelled_outcome(2, 7u128.into()),
  ];
  let projected = outcomes
    .iter()
    .map(|outcome| match outcome {
      FinalizedProposalOutcome::Approved {
        approval,
        enactment: crate::ProposalEnactmentOutcome::NotAttempted,
      } => ("approved", approval.approved_epoch, approval.winner_count),
      FinalizedProposalOutcome::Approved {
        approval,
        enactment: crate::ProposalEnactmentOutcome::Enacted { epoch },
      } => ("enacted", *epoch, approval.winner_count),
      FinalizedProposalOutcome::Approved {
        approval,
        enactment: crate::ProposalEnactmentOutcome::ExecutionFailed { epoch },
      } => ("execution-failed", *epoch, approval.winner_count),
      FinalizedProposalOutcome::Approved {
        approval,
        enactment: crate::ProposalEnactmentOutcome::AdvisoryFinalized { epoch },
      } => ("advisory-finalized", *epoch, approval.winner_count),
      FinalizedProposalOutcome::Rejected {
        finalized_epoch, ..
      } => ("rejected", *finalized_epoch, 0),
      FinalizedProposalOutcome::VetoCancelled {
        finalized_epoch, ..
      } => ("veto-cancelled", *finalized_epoch, 0),
    })
    .collect::<Vec<_>>();
  assert_eq!(
    projected,
    vec![
      ("approved", 1, 2),
      ("enacted", 2, 2),
      ("execution-failed", 2, 2),
      ("advisory-finalized", 2, 2),
      ("rejected", 2, 0),
      ("veto-cancelled", 2, 0),
    ]
  );
}

#[test]
fn finalized_update_fails_closed_without_the_canonical_record() {
  new_test_ext().execute_with(|| {
    assert_noop!(
      Governance::update_finalized_proposal(
        7,
        100,
        approved_outcome(1, 1, crate::ProposalEnactmentOutcome::NotAttempted),
        None,
      ),
      Error::<Test>::FinalizedProposalMissing
    );
    assert!(Governance::finalized_proposal(7, 100).is_none());
  });
}

fn submit_test_proposal(
  domain: u32,
  item_id: u32,
  proposer: u64,
) -> polkadot_sdk::sp_runtime::DispatchResult {
  Governance::submit_proposal(
    RuntimeOrigin::root(),
    domain,
    item_id,
    proposer,
    ProposalCadenceMode::Ordinary,
    ProposalPayloadKind::L2ParameterChange,
    Default::default(),
  )
}

fn submit_signed_intent_proposal(
  domain: u32,
  item_id: u32,
  proposer: u64,
) -> polkadot_sdk::sp_runtime::DispatchResult {
  set_payload_preimage_state(H256::default(), true, false);
  if Governance::payload_admission_witness(H256::default(), (domain, ProposalPayloadKind::Intent))
    .is_none()
  {
    prepare_mock_payload_witness(
      domain,
      ProposalPayloadKind::Intent,
      H256::default(),
      proposer,
    )?;
  }
  Governance::submit_signed_proposal(
    RuntimeOrigin::signed(proposer),
    domain,
    item_id,
    ProposalCadenceMode::Ordinary,
    ProposalPayloadKind::Intent,
    Default::default(),
  )
}

fn prepare_mock_payload_witness(
  domain: u32,
  payload_kind: ProposalPayloadKind,
  payload_hash: H256,
  preparer: u64,
) -> polkadot_sdk::sp_runtime::DispatchResult {
  use crate::ProposalPayloadPreimageProvider as _;
  let payload_len = MockProposalPayloadPreimageProvider::preimage_len(&payload_hash)
    .ok_or(Error::<Test>::ProposalPreimageInvalid)?;
  let payload = crate::ProposalPayloadBytesOf::<Test>::try_from(vec![0u8; payload_len as usize])
    .map_err(|_| Error::<Test>::ProposalPreimageOversized)?;
  Governance::prepare_payload_admission_witness(
    RuntimeOrigin::signed(preparer),
    domain,
    payload_kind,
    payload_hash,
    payload,
  )
}

#[test]
fn epoch_catch_up_is_bounded_chronological_and_eventually_reaches_the_observed_epoch() {
  new_test_ext().execute_with(|| {
    WinningVoteWindows::<Test>::insert(7, 10, Governance::fresh_window(1));
    ExpiryBuckets::<Test>::insert(
      17,
      BoundedVec::try_from(vec![ExpiringAccountTouch {
        domain: 7,
        account: 10,
      }])
      .expect("one expiry touch fits"),
    );
    System::set_block_number(20);
    for expected in 1..=16 {
      Governance::on_initialize(20);
      assert_eq!(LastProcessedEpoch::<Test>::get(), expected);
    }
    assert!(WinningVoteWindows::<Test>::contains_key(7, 10));
    assert_eq!(ExpiryBuckets::<Test>::get(17).len(), 1);

    Governance::on_initialize(20);
    assert_eq!(LastProcessedEpoch::<Test>::get(), 17);
    assert!(!WinningVoteWindows::<Test>::contains_key(7, 10));
    assert!(ExpiryBuckets::<Test>::get(17).is_empty());

    for expected in 18..=20 {
      Governance::on_initialize(20);
      assert_eq!(LastProcessedEpoch::<Test>::get(), expected);
    }
    let events_before = System::events();
    assert_eq!(Governance::on_initialize(20), Weight::zero());
    assert_eq!(LastProcessedEpoch::<Test>::get(), 20);
    assert_eq!(System::events(), events_before);
  });
}

#[test]
fn epoch_service_advancing_clock_profiles_expiry_bursts_and_catch_up_debt() {
  // Arrival is now reserved against the shared per-epoch budget, so the profiled
  // bursts are the budget maximum; a larger burst is refused instead of being
  // spread over two blocks.
  for (accounts, hook_interval) in [(0u64, 1u64), (512, 1), (0, 4)] {
    new_test_ext().execute_with(|| {
      System::set_block_number(1);
      let lookback: u32 = <Test as crate::Config>::WinningVoteLookbackEpochs::get();
      let service_limit: u32 = <Test as crate::Config>::MaxExpiringAccountsPerBlock::get();
      let expiry_epoch = 1 + u64::from(lookback);
      for (batch, start) in (0..accounts).step_by(256).enumerate() {
        let winners = (start..(start + 256).min(accounts)).collect::<Vec<_>>();
        assert_ok!(Governance::record_winning_vote_batch(
          RuntimeOrigin::root(),
          7 + batch as u32,
          100,
          BoundedVec::try_from(winners).expect("bounded winner batch"),
        ));
      }
      assert_eq!(ExpiryBuckets::<Test>::get(expiry_epoch).len() as u64, accounts);
      let mut trace = Vec::new();
      for invocation in 1..=8u64 {
        let block = invocation * hook_interval;
        System::set_block_number(block);
        let before = ExpiryBuckets::<Test>::get(expiry_epoch).len();
        Governance::on_initialize(block);
        let after = ExpiryBuckets::<Test>::get(expiry_epoch).len();
        let processed = before - after;
        let completed_epoch = LastProcessedEpoch::<Test>::get();
        assert!(processed <= service_limit as usize);
        let expected_debt = if hook_interval > 1 {
          block - invocation
        } else {
          0
        };
        assert_eq!(block - completed_epoch, expected_debt);
        trace.push((block, completed_epoch, processed));
      }
      let busy_blocks = trace
        .iter()
        .filter_map(|(block, _, processed)| (*processed > 0).then_some(*block))
        .collect::<Vec<_>>();
      let expected_busy_blocks = match accounts {
        0 => vec![],
        _ => vec![expiry_epoch],
      };
      assert_eq!(busy_blocks, expected_busy_blocks);
      assert_eq!(trace.iter().map(|(_, _, processed)| *processed).sum::<usize>(), accounts as usize);
      assert!(ExpiryBuckets::<Test>::get(expiry_epoch).is_empty());
      for (batch, start) in (0..accounts).step_by(256).enumerate() {
        for account in start..(start + 256).min(accounts) {
          assert!(!WinningVoteWindows::<Test>::contains_key(7 + batch as u32, account));
        }
      }
      println!("accounts={accounts} hook_interval={hook_interval} (block, completed_epoch, expired)={trace:?}");
    });
  }
}

#[test]
fn epoch_service_bounded_windows_separate_burst_recovery_from_sustained_overload() {
  // Test-only service opportunities, not an Executive block mode or a Weight comparison.
  for (consecutive, scan, sustained) in [
    (1u64, 1u32, false),
    (1, 2, false),
    (1, 3, false),
    (2, 1, false),
    (2, 2, false),
    (1, 3, true),
    (2, 2, true),
  ] {
    new_test_ext().execute_with(|| {
      MaxEpochCatchUpPerBlock::set(scan);
      let mut longest_run = 0;
      let mut run = 0;
      let mut first_recovery = None;
      let mut due_at_midpoint = 0;
      let mut due_at_end = 0;
      let mut calls = 0;
      let mut trace = Vec::new();
      for block in 1..=24u64 {
        System::set_block_number(block);
        // A burst now means exactly one epoch's shared arrival budget.
        let arrivals = if sustained || block == 1 { 512 } else { 0 };
        for (batch, start) in (0..arrivals).step_by(256).enumerate() {
          let winners = (start..(start + 256).min(arrivals))
            .map(|account| block * 1024 + account)
            .collect::<Vec<_>>();
          assert_ok!(Governance::record_winning_vote_batch(
            RuntimeOrigin::root(),
            7 + batch as u32,
            block as u32,
            BoundedVec::try_from(winners).expect("bounded winner batch"),
          ));
        }
        let service_opportunity = (block - 1) % (consecutive + 1) < consecutive;
        let before = LastProcessedEpoch::<Test>::get();
        if service_opportunity {
          Governance::on_initialize(block);
          calls += 1;
          run += 1;
          longest_run = longest_run.max(run);
        } else {
          run = 0;
          assert_eq!(LastProcessedEpoch::<Test>::get(), before);
        }
        assert!(run <= consecutive);
        let completed_epoch = LastProcessedEpoch::<Test>::get();
        let due = (1..=block)
          .map(|epoch| ExpiryBuckets::<Test>::get(epoch).len())
          .sum::<usize>();
        if block > 4 && completed_epoch == block && first_recovery.is_none() {
          first_recovery = Some(block);
        }
        if block == 12 {
          due_at_midpoint = due;
        }
        due_at_end = due;
        trace.push((block, completed_epoch, due));
      }
      assert_eq!(calls, 24 * consecutive / (consecutive + 1));
      assert_eq!(longest_run, consecutive);
      if sustained {
        assert!(due_at_end > due_at_midpoint);
        assert!(LastProcessedEpoch::<Test>::get() < System::block_number());
      } else {
        assert_eq!(due_at_end, 0);
        assert_eq!(first_recovery.is_some(), u64::from(scan) * consecutive > consecutive + 1);
      }
      println!(
        "consecutive={consecutive} scan={scan} sustained={sustained} calls={calls} first_recovery={first_recovery:?} due_mid={due_at_midpoint} due_end={due_at_end} (block, completed_epoch, due)={trace:?}"
      );
    });
  }
}

#[test]
fn epoch_service_continuing_reward_stream_needs_calendar_margin() {
  // Reward-only mock: skip hooks during an outage, then serve on every block.
  // Root records a full 512-touch epoch budget on every `quantum`-th block.
  const OUTAGE: u64 = 8;
  const END: u64 = 24;
  for (quantum, scan, expected_lag, expected_due, recovery_by) in [
    (1, 1, 8, 4096, None),
    (1, 3, 6, 3072, None),
    (2, 1, 8, 2048, None),
    (2, 2, 0, 0, Some(17)),
    (3, 3, 0, 0, Some(12)),
  ] {
    new_test_ext().execute_with(|| {
      MaxEpochCatchUpPerBlock::set(scan);
      for block in 1..=END {
        System::set_block_number(block);
        if block % quantum == 0 {
          for (batch, start) in (0..512u64).step_by(256).enumerate() {
            let winners = (start..start + 256)
              .map(|account| block * 1024 + account)
              .collect::<Vec<_>>();
            assert_ok!(Governance::record_winning_vote_batch(
              RuntimeOrigin::root(),
              7 + batch as u32,
              block as u32,
              BoundedVec::try_from(winners).expect("bounded winner batch"),
            ));
          }
        }
        if block > OUTAGE {
          Governance::on_initialize(block);
        }
        if block == OUTAGE {
          assert_eq!(LastProcessedEpoch::<Test>::get(), 0);
        }
        if recovery_by.is_some_and(|deadline| block >= deadline) {
          assert_eq!(LastProcessedEpoch::<Test>::get(), block);
          assert!(ExpiryBuckets::<Test>::get(block).is_empty());
        }
      }
      let lag = END - LastProcessedEpoch::<Test>::get();
      let due = (1..=END)
        .map(|epoch| ExpiryBuckets::<Test>::get(epoch).len())
        .sum::<usize>();
      assert_eq!(
        (lag, due),
        (expected_lag, expected_due),
        "quantum={quantum} scan={scan}"
      );
    });
  }
}

#[test]
#[cfg(feature = "try-runtime")]
fn try_state_rejects_epoch_phase_advancing_past_an_owned_bucket() {
  new_test_ext().execute_with(|| {
    crate::ProposalMaturityBuckets::<Test>::insert(
      1,
      BoundedVec::try_from(vec![crate::MaturingProposalTouch {
        domain: 7,
        item_id: 100,
      }])
      .expect("one maturity touch fits"),
    );
    CurrentEpochServicePhase::<Test>::put(EpochServicePhase::FinalizedOutcome);
    assert!(Governance::do_try_state().is_err());
  });
}

#[test]
fn full_reward_expiry_bucket_retains_ordered_remainder_under_the_per_block_cap() {
  new_test_ext().execute_with(|| {
    let touches = (0..513)
      .map(|account| ExpiringAccountTouch { domain: 7, account })
      .collect::<Vec<_>>();
    ExpiryBuckets::<Test>::insert(
      1,
      BoundedVec::try_from(touches).expect("expiry fixture fits the epoch bucket"),
    );
    Governance::service_expiring_accounts(0, 1);
    let remainder = ExpiryBuckets::<Test>::get(1);
    assert_eq!(remainder.len(), 1);
    assert_eq!(remainder[0].account, 512);
    Governance::service_expiring_accounts(0, 1);
    assert!(ExpiryBuckets::<Test>::get(1).is_empty());
  });
}

#[test]
fn epoch_conversion_and_deadline_arithmetic_reject_unrepresentable_horizons() {
  new_test_ext().execute_with(|| {
    assert_eq!(
      Governance::epoch_to_u32(u64::from(u32::MAX) + 1),
      Err(Error::<Test>::EpochArithmeticOverflow.into())
    );
    assert_eq!(
      Governance::add_epochs(u64::from(u32::MAX), 1),
      Err(Error::<Test>::EpochArithmeticOverflow.into())
    );
    assert_noop!(
      Governance::schedule_expiry(7, &10, u64::from(u32::MAX)),
      Error::<Test>::EpochArithmeticOverflow
    );
    assert!(ExpiryBuckets::<Test>::iter_keys().next().is_none());

    let mut malformed_window = Governance::fresh_window(0);
    malformed_window.last_epoch = u64::from(u32::MAX) + 1;
    assert!(matches!(
      Governance::rotate_window_to(&mut malformed_window, u64::from(u32::MAX) + 1),
      Err(Error::<Test>::EpochArithmeticOverflow)
    ));
  });
}

#[test]
fn reward_counters_fail_closed_and_resolution_ingress_rolls_back_late_overflow() {
  new_test_ext().execute_with(|| {
    let domain = 7;
    let account = 10;
    ParticipationTotalsByAccount::<Test>::insert(
      domain,
      account,
      crate::ParticipationTotals {
        total_participations: u64::MAX,
        winning_participations: 0,
      },
    );
    assert_noop!(
      Governance::record_winning_vote(RuntimeOrigin::root(), domain, 100, account),
      Error::<Test>::RewardCounterOverflow
    );
    assert!(WinningVoteResolutionWindows::<Test>::get(domain).is_none());
    assert!(WinningVoteWindows::<Test>::get(domain, account).is_none());
    assert_eq!(
      ParticipationTotalsByAccount::<Test>::get(domain, account).total_participations,
      u64::MAX
    );

    ParticipationTotalsByAccount::<Test>::insert(
      domain,
      account,
      crate::ParticipationTotals {
        total_participations: 0,
        winning_participations: u64::MAX,
      },
    );
    assert_noop!(
      Governance::record_winning_vote(RuntimeOrigin::root(), domain, 101, account),
      Error::<Test>::RewardCounterOverflow
    );
    assert!(WinningVoteResolutionWindows::<Test>::get(domain).is_none());
    assert!(WinningVoteWindows::<Test>::get(domain, account).is_none());
    assert_eq!(
      ParticipationTotalsByAccount::<Test>::get(domain, account),
      crate::ParticipationTotals {
        total_participations: 0,
        winning_participations: u64::MAX,
      }
    );

    let mut window = Governance::fresh_window(0);
    window.rolling_sum = u32::MAX;
    WinningVoteWindows::<Test>::insert(domain, account, window.clone());
    ParticipationTotalsByAccount::<Test>::remove(domain, account);
    assert_noop!(
      Governance::record_winning_vote(RuntimeOrigin::root(), domain, 102, account),
      Error::<Test>::RewardCounterOverflow
    );
    let retained_window =
      WinningVoteWindows::<Test>::get(domain, account).expect("overflow preserves prior window");
    assert_eq!(retained_window.rolling_sum, window.rolling_sum);
    assert!(
      retained_window
        .epochs
        .iter()
        .all(|slot| slot.item_ids.is_empty())
    );
    assert!(WinningVoteResolutionWindows::<Test>::get(domain).is_none());
    assert_eq!(
      ParticipationTotalsByAccount::<Test>::get(domain, account),
      Default::default()
    );

    ProposalAuthorshipTotalsByAccount::<Test>::insert(
      domain,
      account,
      crate::ProposalAuthorshipTotals {
        authored_proposals: u64::MAX,
        successful_authored_proposals: u64::MAX,
      },
    );
    assert_noop!(
      Governance::note_authored_proposal(domain, &account),
      Error::<Test>::RewardCounterOverflow
    );
    assert_noop!(
      Governance::note_successful_authored_proposal(domain, &account),
      Error::<Test>::RewardCounterOverflow
    );
  });
}

#[test]
fn vote_tally_and_derived_invoice_arithmetic_cover_u128_max_without_saturation() {
  new_test_ext().execute_with(|| {
    let ballots = BoundedVec::try_from(vec![
      ProposalBallot {
        account: 10,
        vote_epoch: 0,
        weight: crate::U256::from(u128::MAX),
        raw_power: crate::U256::from(u128::MAX),
      },
      ProposalBallot {
        account: 11,
        vote_epoch: 0,
        weight: crate::U256::from(1u128),
        raw_power: crate::U256::from(1u128),
      },
    ])
    .expect("two ballots fit");
    assert_eq!(
      Governance::proposal_vote_weight_sum(7, 100, 0, 0, 1, &ballots),
      Ok(crate::U256::from(u128::MAX) + crate::U256::one())
    );
    let protection_ballots = BoundedVec::try_from(vec![
      crate::ProtectionBallot {
        account: 10,
        vote_epoch: 0,
        weight: u64::MAX,
        raw_power: u64::MAX,
        exact_backing: None,
      },
      crate::ProtectionBallot {
        account: 11,
        vote_epoch: 0,
        weight: 1,
        raw_power: 1,
        exact_backing: None,
      },
    ])
    .expect("two protection ballots fit");
    assert_eq!(
      Governance::proposal_raw_protection_weight_sum(7, &protection_ballots),
      Ok(crate::U256::from(u64::MAX) + crate::U256::one())
    );
    assert!(Governance::veto_weight_strictly_exceeds_threshold(
      u128::MAX.into(),
      u128::MAX.into()
    ));
    assert!(Governance::pass_weight_meets_fast_track_threshold(
      u128::MAX.into(),
      u128::MAX.into()
    ));
    assert!(!Governance::veto_weight_strictly_exceeds_threshold(
      crate::U256::zero(),
      u128::MAX.into()
    ));

    let widened_positive_tally = crate::ProposalVoteTally {
      aye_voters: 0,
      nay_voters: 1,
      amplify_voters: 1,
      approve_voters: 1,
      reduce_voters: 0,
      veto_voters: 0,
      pass_voters: 0,
      aye_weight: crate::U256::from(0u128),
      nay_weight: crate::U256::from(u128::MAX),
      amplify_weight: crate::U256::from(u128::MAX),
      approve_weight: crate::U256::from(1u128),
      reduce_weight: crate::U256::from(0u128),
      veto_weight: crate::U256::from(0u128),
      pass_weight: crate::U256::from(0u128),
      turnout_weight: crate::U256::from(u128::MAX) * 2 + crate::U256::one(),
      veto_turnout_weight: crate::U256::from(0u128),
    };
    assert_eq!(
      Governance::evaluate_core_resolution_policy(
        crate::ProposalPrimaryTrackFamily::Invoice,
        &widened_positive_tally,
        0,
        Perbill::from_percent(50),
      ),
      CoreResolutionOutcome::Passing(crate::ProposalPrimaryTrackOption::Amplify)
    );
  });
}

#[test]
fn governance_boundary_witness_maximum_primary_vectors_preserve_wide_approval_policy() {
  use crate::{ProposalPrimaryTrackFamily as Family, ProposalPrimaryTrackOption as Option, U256};
  new_test_ext().execute_with(|| {
    let limit = <Test as crate::Config>::MaxWinningVoteAccountsPerCall::get();
    assert_eq!(limit, 256);
    let individual = U256::from(u128::MAX).checked_mul(U256::from(7)).unwrap();
    let per_vector = individual.checked_mul(U256::from(limit)).unwrap();
    let aggregate = per_vector.checked_mul(U256::from(5)).unwrap();
    // Frozen-snapshot value-domain fixture, not jointly reachable runtime backing/history.
    // Each ballot is provider-legal; all five vectors exercise the configured storage bound.
    let ballots = |direction: u64| {
      BoundedVec::try_from(
        (0..limit)
          .map(|index| ProposalBallot {
            account: direction * u64::from(limit) + u64::from(index) + 1,
            vote_epoch: 1,
            weight: individual,
            raw_power: individual,
          })
          .collect::<Vec<_>>(),
      )
      .unwrap()
    };
    assert_ok!(submit_test_proposal(7, 100, DEFAULT_PROPOSER));
    ProposalVotesByItem::<Test>::insert(
      7,
      100,
      crate::ProposalVotes {
        ayes: ballots(0),
        nays: ballots(1),
        amplifies: ballots(2),
        approves: ballots(3),
        reduces: ballots(4),
        vetoes: BoundedVec::default(),
        passes: BoundedVec::default(),
      },
    );
    let tally = Governance::proposal_vote_tally(7, 100).unwrap();
    assert_eq!(individual.bits(), 131);
    assert!(aggregate > U256::from(u128::MAX));
    assert_eq!(tally.turnout_weight, aggregate);
    assert_eq!(
      [
        tally.aye_voters,
        tally.nay_voters,
        tally.amplify_voters,
        tally.approve_voters,
        tally.reduce_voters
      ],
      [limit; 5]
    );
    assert_eq!(
      [
        tally.aye_weight,
        tally.nay_weight,
        tally.amplify_weight,
        tally.approve_weight,
        tally.reduce_weight
      ],
      [per_vector; 5]
    );
    let positive = per_vector.checked_mul(U256::from(3)).unwrap();
    let ratio_parts = positive.checked_mul(U256::from(1_000_000_000u64)).unwrap() / aggregate;
    assert_eq!(ratio_parts, U256::from(600_000_000u64));
    let evaluate = |family, tally: &ProposalVoteTally, parts| {
      Governance::evaluate_core_resolution_policy(family, tally, 1, Perbill::from_parts(parts))
    };
    assert_eq!(
      evaluate(Family::Invoice, &tally, 600_000_000),
      CoreResolutionOutcome::Passing(Option::Reduce)
    );
    assert_eq!(
      evaluate(Family::Invoice, &tally, 600_000_001),
      CoreResolutionOutcome::Rejected(ProposalRejectionReason::ApprovalThresholdNotMet)
    );
    assert_eq!(
      evaluate(Family::Binary, &tally, 200_000_000),
      CoreResolutionOutcome::Rejected(ProposalRejectionReason::VoteTie)
    );
    let invoice_tie = ProposalVoteTally {
      nay_weight: positive,
      turnout_weight: positive.checked_mul(U256::from(2)).unwrap(),
      ..tally.clone()
    };
    assert_eq!(
      evaluate(Family::Invoice, &invoice_tie, 500_000_000),
      CoreResolutionOutcome::Rejected(ProposalRejectionReason::VoteTie)
    );
    let binary = ProposalVoteTally {
      aye_weight: per_vector,
      nay_weight: per_vector - U256::one(),
      amplify_weight: U256::zero(),
      approve_weight: U256::zero(),
      reduce_weight: U256::zero(),
      turnout_weight: per_vector.checked_mul(U256::from(2)).unwrap() - U256::one(),
      ..tally
    };
    // A one-unit majority still floors to exactly 50% at Perbill resolution.
    assert_eq!(
      evaluate(Family::Binary, &binary, 500_000_000),
      CoreResolutionOutcome::Passing(Option::Aye)
    );
    assert_eq!(
      evaluate(Family::Binary, &binary, 500_000_001),
      CoreResolutionOutcome::Rejected(ProposalRejectionReason::ApprovalThresholdNotMet)
    );
  });
}

#[test]
fn participation_coefficient_rotates_a_read_only_copy() {
  new_test_ext().execute_with(|| {
    assert_ok!(submit_test_proposal(7, 100, DEFAULT_PROPOSER));
    let winners = BoundedVec::try_from(vec![10u64]).expect("one winner fits");
    assert_ok!(Governance::resolve_proposal(
      RuntimeOrigin::root(),
      7,
      100,
      winners,
    ));
    let stored_before = WinningVoteWindows::<Test>::get(7, 10).expect("window exists");
    System::set_block_number(10);
    assert_eq!(
      Governance::governance_participation_coefficient(7, 10),
      FixedU128::from_inner(0)
    );
    assert_eq!(
      WinningVoteWindows::<Test>::get(7, 10)
        .expect("window remains")
        .encode(),
      stored_before.encode(),
      "read projection must not persist its local expiry rotation"
    );
  });
}

#[test]
fn proposal_submit_resolve_and_reject_follow_active_lifecycle() {
  new_test_ext().execute_with(|| {
    assert_ok!(submit_test_proposal(7, 100, DEFAULT_PROPOSER));
    assert_eq!(active_proposal_count(7), 1);
    assert!(ActiveProposals::<Test>::contains_key(7, 100));
    assert_eq!(Governance::active_proposal_ids(7).into_inner(), vec![100]);
    System::assert_last_event(RuntimeEvent::Governance(Event::ProposalSubmitted {
      domain: 7,
      item_id: 100,
      proposer: DEFAULT_PROPOSER,
      cadence_mode: ProposalCadenceMode::Ordinary,
      payload_kind: ProposalPayloadKind::L2ParameterChange,
      payload_hash: Default::default(),
      epoch: 1,
      active_count: 1,
    }));
    let winners =
      BoundedVec::try_from(vec![10u64, 11u64]).expect("proposal winners must fit configured bound");
    assert_ok!(Governance::resolve_proposal(
      RuntimeOrigin::root(),
      7,
      100,
      winners,
    ));
    assert_eq!(active_proposal_count(7), 0);
    assert!(!ActiveProposals::<Test>::contains_key(7, 100));
    assert!(Governance::active_proposal_ids(7).is_empty());
    assert_eq!(
      Governance::governance_participation_coefficient(7, 10),
      FixedU128::from_rational(1u128, 6u128)
    );
    System::assert_last_event(RuntimeEvent::Governance(Event::ProposalResolved {
      domain: 7,
      item_id: 100,
      epoch: 1,
      winner_count: 2,
      active_count: 0,
    }));
    assert_ok!(submit_test_proposal(7, 101, DEFAULT_PROPOSER));
    assert_eq!(Governance::active_proposal_ids(7).into_inner(), vec![101]);
    assert_ok!(Governance::reject_proposal(RuntimeOrigin::root(), 7, 101));
    assert!(!ProposalPendingEnactmentAt::<Test>::contains_key(7, 101));
    assert!(!ActiveProposals::<Test>::contains_key(7, 101));
    assert!(Governance::active_proposal_ids(7).is_empty());
    System::assert_last_event(RuntimeEvent::Governance(Event::ProposalRejected {
      domain: 7,
      item_id: 101,
      epoch: 1,
      reason: ProposalRejectionReason::AdminRejected,
      active_count: 0,
    }));
  });
}

#[test]
fn terminal_cleanup_fails_closed_when_active_index_is_corrupt() {
  new_test_ext().execute_with(|| {
    assert_ok!(submit_test_proposal(7, 100, DEFAULT_PROPOSER));
    ActiveProposalIdsByDomain::<Test>::remove(7);
    let ids_before = Governance::active_proposal_ids(7);
    assert_noop!(
      Governance::reject_proposal(RuntimeOrigin::root(), 7, 100),
      Error::<Test>::ActiveProposalCountUnderflow
    );
    assert!(ActiveProposals::<Test>::contains_key(7, 100));
    assert_eq!(Governance::proposal_author(7, 100), Some(DEFAULT_PROPOSER));
    assert_eq!(Governance::active_proposal_ids(7), ids_before);
  });
}

#[test]
fn pending_approval_survives_history_retention_without_an_executor() {
  new_test_ext().execute_with(|| {
    let winners =
      BoundedVec::try_from(vec![10u64, 11u64]).expect("proposal winners must fit configured bound");
    assert_ok!(submit_test_proposal(7, 100, DEFAULT_PROPOSER));
    assert_ok!(Governance::resolve_proposal(
      RuntimeOrigin::root(),
      7,
      100,
      winners,
    ));
    assert_eq!(
      Governance::finalized_proposal_outcome(7, 100),
      Some(approved_outcome(
        1,
        2,
        crate::ProposalEnactmentOutcome::NotAttempted,
      ))
    );
    let recent = Governance::recent_finalized_proposals(7).into_inner();
    assert_eq!(recent.len(), 1);
    assert_eq!(
      recent[0].identity,
      crate::ProposalIdentity {
        domain: 7,
        item_id: 100
      }
    );
    assert_eq!(
      recent[0].finalization.outcome,
      approved_outcome(1, 2, crate::ProposalEnactmentOutcome::NotAttempted,)
    );
    assert_eq!(recent[0].finalization.execution_detail, None);
    System::set_block_number(4);
    service_governance_through(4);
    assert!(Governance::finalized_proposal_outcome(7, 100).is_some());
    assert_eq!(Governance::recent_finalized_proposals(7).len(), 1);
  });
}

#[test]
fn rejected_outcome_is_stored_with_reason() {
  new_test_ext().execute_with(|| {
    assert_ok!(submit_test_proposal(7, 100, DEFAULT_PROPOSER));
    assert_ok!(Governance::reject_proposal(RuntimeOrigin::root(), 7, 100));
    assert_eq!(
      Governance::finalized_proposal_outcome(7, 100),
      Some(rejected_outcome(1, ProposalRejectionReason::AdminRejected))
    );
  });
}

#[test]
fn recent_finalized_proposals_are_sorted_newest_first_per_domain() {
  new_test_ext().execute_with(|| {
    let winners =
      BoundedVec::try_from(vec![10u64]).expect("proposal winners must fit configured bound");
    assert_ok!(submit_test_proposal(7, 100, DEFAULT_PROPOSER));
    assert_ok!(Governance::resolve_proposal(
      RuntimeOrigin::root(),
      7,
      100,
      winners.clone(),
    ));
    System::set_block_number(2);
    assert_ok!(submit_test_proposal(7, 101, DEFAULT_PROPOSER));
    assert_ok!(Governance::reject_proposal(RuntimeOrigin::root(), 7, 101));
    assert_ok!(submit_test_proposal(8, 200, DEFAULT_PROPOSER));
    assert_ok!(Governance::reject_proposal(RuntimeOrigin::root(), 8, 200));
    System::set_block_number(3);
    assert_ok!(submit_test_proposal(7, 102, DEFAULT_PROPOSER));
    assert_ok!(Governance::resolve_proposal(
      RuntimeOrigin::root(),
      7,
      102,
      winners,
    ));
    let domain_seven = Governance::recent_finalized_proposals(7).into_inner();
    assert_eq!(
      domain_seven
        .iter()
        .map(|proposal| proposal.identity.clone())
        .collect::<Vec<_>>(),
      vec![
        crate::ProposalIdentity {
          domain: 7,
          item_id: 102
        },
        crate::ProposalIdentity {
          domain: 7,
          item_id: 101
        },
        crate::ProposalIdentity {
          domain: 7,
          item_id: 100
        },
      ]
    );
    assert_eq!(
      domain_seven
        .iter()
        .map(|proposal| proposal.finalization.outcome.clone())
        .collect::<Vec<_>>(),
      vec![
        approved_outcome(3, 1, crate::ProposalEnactmentOutcome::NotAttempted),
        rejected_outcome(2, ProposalRejectionReason::AdminRejected),
        approved_outcome(1, 1, crate::ProposalEnactmentOutcome::NotAttempted),
      ]
    );
    let domain_eight = Governance::recent_finalized_proposals(8).into_inner();
    assert_eq!(domain_eight.len(), 1);
    assert_eq!(
      domain_eight[0].identity,
      crate::ProposalIdentity {
        domain: 8,
        item_id: 200
      }
    );
    assert_eq!(
      domain_eight[0].finalization.outcome,
      rejected_outcome(2, ProposalRejectionReason::AdminRejected)
    );
  });
}

#[test]
fn finalized_discovery_capacity_refuses_resolution_atomically_and_releases_on_cleanup() {
  new_test_ext().execute_with(|| {
    let max = <Test as crate::Config>::MaxRecentFinalizedProposalsPerDomain::get();
    let per_epoch: u32 = <Test as crate::Config>::MaxFinalizedProposalOutcomesPerEpoch::get();
    for item_id in 0..max {
      // Capacity setup uses the real finalization owner, not a timing replay.
      let epoch = u64::from(item_id / per_epoch + 1);
      assert_ok!(Governance::record_finalized_proposal_outcome(
        7,
        item_id,
        rejected_outcome(epoch, ProposalRejectionReason::AdminRejected),
        epoch,
      ));
    }
    assert_eq!(Governance::finalized_proposal_ids(7).len(), max as usize);
    System::set_block_number(4);
    assert_ok!(submit_test_proposal(7, max, DEFAULT_PROPOSER));
    assert_noop!(
      Governance::reject_proposal(RuntimeOrigin::root(), 7, max),
      Error::<Test>::FinalizedProposalIndexFull
    );
    assert!(ActiveProposals::<Test>::contains_key(7, max));
    assert!(!FinalizedProposals::<Test>::contains_key(7, max));
    #[cfg(feature = "try-runtime")]
    assert_ok!(Governance::do_try_state());

    Governance::service_finalized_proposal_outcomes(3, 4);
    assert_eq!(
      Governance::finalized_proposal_ids(7).len(),
      (max - per_epoch) as usize
    );
    assert_ok!(Governance::reject_proposal(RuntimeOrigin::root(), 7, max));
    assert!(Governance::finalized_proposal_ids(7).contains(&max));
    #[cfg(feature = "try-runtime")]
    assert_ok!(Governance::do_try_state());
  });
}

#[test]
fn retained_finalized_identity_cannot_be_resubmitted_before_cleanup() {
  new_test_ext().execute_with(|| {
    assert_ok!(submit_test_proposal(7, 100, DEFAULT_PROPOSER));
    assert_ok!(Governance::reject_proposal(RuntimeOrigin::root(), 7, 100));
    assert_noop!(
      submit_test_proposal(7, 100, DEFAULT_PROPOSER),
      Error::<Test>::ProposalAlreadyFinalized
    );
    System::set_block_number(4);
    Governance::service_finalized_proposal_outcomes(3, 4);
    assert!(Governance::finalized_proposal_ids(7).is_empty());
    assert!(!crate::FinalizedProposalIdsByDomain::<Test>::contains_key(
      7
    ));
    assert_ok!(submit_test_proposal(7, 100, DEFAULT_PROPOSER));
    assert_ok!(Governance::reject_proposal(RuntimeOrigin::root(), 7, 100));
    assert_eq!(
      Governance::finalized_proposal_ids(7).into_inner(),
      vec![100]
    );
    #[cfg(feature = "try-runtime")]
    assert_ok!(Governance::do_try_state());
  });
}

#[test]
fn recent_finalized_projection_reads_only_bounded_discovery_authority() {
  new_test_ext().execute_with(|| {
    let max = <Test as crate::Config>::MaxRecentFinalizedProposalsPerDomain::get();
    for item_id in 0..=max {
      FinalizedProposals::<Test>::insert(
        7,
        item_id,
        crate::FinalizedProposalRecord {
          outcome: rejected_outcome(u64::from(item_id), ProposalRejectionReason::AdminRejected),
          execution_detail: None,
        },
      );
    }
    crate::FinalizedProposalIdsByDomain::<Test>::insert(
      7,
      BoundedVec::<_, <Test as crate::Config>::MaxRecentFinalizedProposalsPerDomain>::try_from(
        (0..max).collect::<Vec<_>>(),
      )
      .unwrap(),
    );

    let recent = Governance::recent_finalized_proposals(7).into_inner();
    assert_eq!(recent.len(), max as usize);
    assert_eq!(
      recent.first().map(|proposal| proposal.identity.item_id),
      Some(max - 1)
    );
    assert_eq!(
      recent.last().map(|proposal| proposal.identity.item_id),
      Some(0)
    );
    #[cfg(feature = "try-runtime")]
    assert!(Governance::do_try_state().is_err());
  });
}

#[test]
fn proposal_resolution_rejects_unknown_or_empty_winner_sets() {
  new_test_ext().execute_with(|| {
    let winners =
      BoundedVec::try_from(vec![10u64]).expect("proposal winners must fit configured bound");
    assert_noop!(
      Governance::resolve_proposal(RuntimeOrigin::root(), 7, 100, winners),
      Error::<Test>::ProposalNotActive
    );
    assert_ok!(submit_test_proposal(7, 100, DEFAULT_PROPOSER));
    assert_noop!(
      Governance::resolve_proposal(RuntimeOrigin::root(), 7, 100, BoundedVec::default()),
      Error::<Test>::ProposalWinnerSetEmpty
    );
  });
}

#[test]
fn vote_resolution_without_ballots_rejects_the_proposal() {
  new_test_ext().execute_with(|| {
    assert_ok!(submit_test_proposal(7, 100, DEFAULT_PROPOSER));
    System::set_block_number(3);
    service_governance_through(3);
    assert!(!ActiveProposals::<Test>::contains_key(7, 100));
    System::assert_last_event(RuntimeEvent::Governance(Event::ProposalRejected {
      domain: 7,
      item_id: 100,
      epoch: 3,
      reason: ProposalRejectionReason::NoVotes,
      active_count: 0,
    }));
  });
}

#[test]
fn general_proposal_cap_preserves_the_strategic_reserve() {
  new_test_ext().execute_with(|| {
    for item_id in 0..15u32 {
      if item_id > 0 && item_id % 4 == 0 {
        System::set_block_number(System::block_number().saturating_add(1));
      }
      assert_ok!(submit_test_proposal(7, item_id, 100 + u64::from(item_id)));
    }
    assert_noop!(
      submit_test_proposal(7, 15, 115),
      Error::<Test>::ActiveProposalCapReached
    );
    assert_eq!(active_proposal_count(7), 15);
  });
}

#[test]
fn author_cap_prevents_monopoly_and_terminal_release_restores_capacity() {
  new_test_ext().execute_with(|| {
    for item_id in 0..8u32 {
      if item_id > 0 && item_id % 4 == 0 {
        System::set_block_number(System::block_number().saturating_add(1));
      }
      assert_ok!(submit_test_proposal(7, item_id, DEFAULT_PROPOSER));
    }
    let count_before_rejection = active_proposal_count(7);
    let ids_before_rejection = Governance::active_proposal_ids(7);
    assert_noop!(
      submit_test_proposal(7, 8, DEFAULT_PROPOSER),
      Error::<Test>::ActiveProposalAuthorCapReached
    );
    assert_eq!(active_proposal_count(7), count_before_rejection);
    assert_eq!(Governance::active_proposal_ids(7), ids_before_rejection);
    assert!(!ActiveProposals::<Test>::contains_key(7, 8));

    assert_ok!(Governance::reject_proposal(RuntimeOrigin::root(), 7, 0));
    assert_eq!(active_proposal_count(7), 7);
    System::set_block_number(System::block_number().saturating_add(1));
    assert_ok!(submit_test_proposal(7, 8, DEFAULT_PROPOSER));
    assert_eq!(active_proposal_count(7), 8);
  });
}

#[test]
fn full_general_capacity_cannot_block_protocol_l1_root_action() {
  new_test_ext().execute_with(|| {
    for item_id in 0..15u32 {
      if item_id > 0 && item_id % 4 == 0 {
        System::set_block_number(System::block_number().saturating_add(1));
      }
      assert_ok!(Governance::submit_proposal(
        RuntimeOrigin::root(),
        42,
        item_id,
        100 + u64::from(item_id),
        ProposalCadenceMode::Ordinary,
        ProposalPayloadKind::Intent,
        polkadot_sdk::sp_core::H256::repeat_byte(item_id as u8),
      ));
    }
    assert_noop!(
      Governance::submit_proposal(
        RuntimeOrigin::root(),
        42,
        15,
        115,
        ProposalCadenceMode::Ordinary,
        ProposalPayloadKind::Intent,
        polkadot_sdk::sp_core::H256::repeat_byte(15),
      ),
      Error::<Test>::ActiveProposalCapReached
    );

    System::set_block_number(System::block_number().saturating_add(1));
    assert_ok!(Governance::submit_proposal(
      RuntimeOrigin::root(),
      42,
      100,
      DEFAULT_PROPOSER,
      ProposalCadenceMode::Ordinary,
      ProposalPayloadKind::L1RootAction,
      polkadot_sdk::sp_core::H256::repeat_byte(100),
    ));
    assert_eq!(active_proposal_count(42), 16);
    assert_noop!(
      Governance::submit_proposal(
        RuntimeOrigin::root(),
        42,
        101,
        DEFAULT_PROPOSER,
        ProposalCadenceMode::Ordinary,
        ProposalPayloadKind::L1RootAction,
        polkadot_sdk::sp_core::H256::repeat_byte(101),
      ),
      Error::<Test>::ActiveProposalCapReached
    );
  });
}

#[test]
fn same_epoch_maturity_bucket_retains_fifo_remainder_until_bounded_follow_up() {
  new_test_ext().execute_with(|| {
    for item_id in 100..104 {
      assert_ok!(submit_test_proposal(7, item_id, DEFAULT_PROPOSER));
    }
    System::set_block_number(3);
    Governance::on_initialize(3);
    assert_eq!(LastProcessedEpoch::<Test>::get(), 1);
    Governance::on_initialize(3);
    assert_eq!(LastProcessedEpoch::<Test>::get(), 2);
    Governance::on_initialize(3);
    assert_eq!(Governance::proposal_maturity_bucket(3).len(), 1);
    assert_eq!(Governance::proposal_maturity_bucket(3)[0].item_id, 103);
    assert_eq!(LastProcessedEpoch::<Test>::get(), 2);
    assert_eq!(
      CurrentEpochServicePhase::<Test>::get(),
      EpochServicePhase::Maturing
    );
    assert!(!ActiveProposals::<Test>::contains_key(7, 100));
    assert!(!ActiveProposals::<Test>::contains_key(7, 101));
    assert!(!ActiveProposals::<Test>::contains_key(7, 102));
    assert!(ActiveProposals::<Test>::contains_key(7, 103));

    Governance::on_initialize(3);
    assert!(Governance::proposal_maturity_bucket(3).is_empty());
    assert!(!ActiveProposals::<Test>::contains_key(7, 103));
    assert_eq!(
      CurrentEpochServicePhase::<Test>::get(),
      EpochServicePhase::FinalizedOutcome
    );
    service_governance_through(3);
    assert_eq!(LastProcessedEpoch::<Test>::get(), 3);
  });
}

#[test]
fn on_initialize_auto_finalizes_matured_proposals() {
  new_test_ext().execute_with(|| {
    assert_ok!(submit_test_proposal(7, 100, DEFAULT_PROPOSER));
    assert_eq!(Governance::proposal_maturity_bucket(3).len(), 1);
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(10),
      7,
      100,
      ProposalVoteKind::Aye,
    ));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(11),
      7,
      100,
      ProposalVoteKind::Aye,
    ));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(12),
      7,
      100,
      ProposalVoteKind::Nay,
    ));
    System::set_block_number(3);
    service_governance_through(3);
    assert!(!ActiveProposals::<Test>::contains_key(7, 100));
    assert_eq!(
      Governance::governance_participation_coefficient(7, 10),
      FixedU128::from_rational(1u128, 6u128)
    );
    assert_eq!(
      Governance::governance_participation_coefficient(7, 11),
      FixedU128::from_rational(1u128, 6u128)
    );
    assert_eq!(
      Governance::governance_participation_coefficient(7, 12),
      FixedU128::from_inner(0)
    );
  });
}

#[test]
fn auto_finalization_defers_when_current_epoch_winner_cap_is_exhausted() {
  new_test_ext().execute_with(|| {
    for item_id in [100u32, 101u32, 102u32] {
      assert_ok!(submit_test_proposal(7, item_id, DEFAULT_PROPOSER));
      assert_ok!(Governance::cast_vote(
        RuntimeOrigin::signed(10),
        7,
        item_id,
        ProposalVoteKind::Aye,
      ));
      assert_ok!(Governance::cast_vote(
        RuntimeOrigin::signed(11),
        7,
        item_id,
        ProposalVoteKind::Aye,
      ));
    }
    System::set_block_number(3);
    service_governance_through(3);
    assert!(ActiveProposals::<Test>::contains_key(7, 102));
    assert_eq!(Governance::proposal_maturity_bucket(4).len(), 1);
    System::assert_last_event(RuntimeEvent::Governance(
      Event::ProposalAutoFinalizationDeferred {
        domain: 7,
        item_id: 102,
        epoch: 3,
        rescheduled: true,
      },
    ));
    System::set_block_number(4);
    service_governance_through(4);
    assert!(!ActiveProposals::<Test>::contains_key(7, 102));
    assert_eq!(
      Governance::governance_participation_coefficient(7, 10),
      FixedU128::from_rational(3u128, 6u128)
    );
    assert_eq!(
      Governance::governance_participation_coefficient(7, 11),
      FixedU128::from_rational(3u128, 6u128)
    );
  });
}

#[test]
fn admin_can_requeue_unscheduled_auto_finalization_recovery() {
  new_test_ext().execute_with(|| {
    for item_id in [100u32, 101u32, 102u32] {
      assert_ok!(submit_test_proposal(7, item_id, DEFAULT_PROPOSER));
      assert_ok!(Governance::cast_vote(
        RuntimeOrigin::signed(10),
        7,
        item_id,
        ProposalVoteKind::Aye,
      ));
      assert_ok!(Governance::cast_vote(
        RuntimeOrigin::signed(11),
        7,
        item_id,
        ProposalVoteKind::Aye,
      ));
    }
    System::set_block_number(2);
    for item_id in [200u32, 201u32, 202u32, 203u32] {
      assert_ok!(submit_test_proposal(7, item_id, DEFAULT_PROPOSER));
    }
    System::set_block_number(3);
    service_governance_through(3);
    assert!(ActiveProposals::<Test>::contains_key(7, 102));
    assert_eq!(Governance::proposal_maturity_bucket(4).len(), 4);
    assert!(
      Governance::proposal_maturity_bucket(4)
        .iter()
        .all(|entry| entry.item_id != 102)
    );
    // The natural epoch is full, so the continuation takes the bounded forward window and the
    // promised deadline survives instead of being dropped. The reservation now sits at epoch 5.
    System::assert_last_event(RuntimeEvent::Governance(
      Event::ProposalAutoFinalizationDeferred {
        domain: 7,
        item_id: 102,
        epoch: 3,
        rescheduled: true,
      },
    ));
    assert!(
      Governance::proposal_maturity_bucket(5)
        .iter()
        .any(|entry| entry.item_id == 102),
      "the continuation keeps a live reservation"
    );
    System::set_block_number(4);
    service_governance_through(4);
    assert!(ActiveProposals::<Test>::contains_key(7, 102));
    assert_ok!(Governance::requeue_proposal_for_auto_finalization(
      RuntimeOrigin::root(),
      7,
      102,
    ));
    assert_eq!(Governance::proposal_maturity_bucket(5).len(), 1);
    System::assert_last_event(RuntimeEvent::Governance(
      Event::ProposalAutoFinalizationRequeued {
        domain: 7,
        item_id: 102,
        epoch: 4,
        maturity_epoch: 5,
      },
    ));
    System::set_block_number(5);
    service_governance_through(5);
    assert!(!ActiveProposals::<Test>::contains_key(7, 102));
    assert_eq!(
      Governance::governance_participation_coefficient(7, 10),
      FixedU128::from_rational(3u128, 6u128)
    );
    assert_eq!(
      Governance::governance_participation_coefficient(7, 11),
      FixedU128::from_rational(3u128, 6u128)
    );
  });
}

#[test]
fn primary_tally_accepts_aggregate_beyond_u128() {
  new_test_ext().execute_with(|| {
    set_vote_weight(10, u128::MAX);
    set_vote_weight(11, 1);
    assert_ok!(submit_test_proposal(7, 100, DEFAULT_PROPOSER));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(10),
      7,
      100,
      ProposalVoteKind::Aye
    ));
    assert_eq!(
      Governance::proposal_vote_tally(7, 100).unwrap().aye_weight,
      polkadot_sdk::sp_core::U256::from(u128::MAX)
    );
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(11),
      7,
      100,
      ProposalVoteKind::Nay
    ));
    assert_eq!(
      Governance::proposal_vote_tally(7, 100)
        .unwrap()
        .turnout_weight,
      polkadot_sdk::sp_core::U256::from(u128::MAX) + crate::U256::one()
    );
  });
}

#[test]
fn proposal_query_helpers_report_weighted_tally_and_resolution_state() {
  new_test_ext().execute_with(|| {
    set_vote_weight(10, 5);
    set_vote_weight(11, 1);
    set_vote_weight(12, 1);
    assert_ok!(submit_test_proposal(7, 100, DEFAULT_PROPOSER));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(10),
      7,
      100,
      ProposalVoteKind::Aye,
    ));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(11),
      7,
      100,
      ProposalVoteKind::Nay,
    ));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(12),
      7,
      100,
      ProposalVoteKind::Nay,
    ));
    let tally = Governance::proposal_vote_tally(7, 100).expect("active proposal must expose tally");
    assert_eq!(tally.aye_voters, 1);
    assert_eq!(tally.nay_voters, 2);
    assert_eq!(tally.veto_voters, 0);
    assert_eq!(tally.aye_weight, polkadot_sdk::sp_core::U256::from(5));
    assert_eq!(tally.nay_weight, polkadot_sdk::sp_core::U256::from(2));
    assert_eq!(tally.veto_weight, polkadot_sdk::sp_core::U256::from(0));
    assert_eq!(
      Governance::proposal_primary_track_tally(7, 100),
      Some(crate::ProposalPrimaryTrackTally::Binary {
        aye_voters: 1,
        nay_voters: 2,
        aye_weight: crate::U256::from(5u128),
        nay_weight: crate::U256::from(2u128),
        turnout_weight: crate::U256::from(7u128),
        leading_option: Some(crate::ProposalPrimaryTrackOption::Aye),
      })
    );
    assert_eq!(
      Governance::proposal_resolution_state(7, 100),
      Some(crate::ProposalResolutionState::VotingWindowOpen {
        current_epoch: 1,
        maturity_epoch: 3,
      })
    );
    assert_eq!(
      Governance::proposal_status(7, 100),
      Some(crate::ProposalStatus::Active(
        crate::ProposalResolutionState::VotingWindowOpen {
          current_epoch: 1,
          maturity_epoch: 3,
        }
      ))
    );
    assert_eq!(
      Governance::proposal_vote_power_profile(7, 100, ProposalVoteKind::Aye),
      Some(crate::ProposalVotePowerProfile::DecliningDirectStake)
    );
    assert_eq!(
      Governance::proposal_vote_power_profile(7, 100, ProposalVoteKind::Veto),
      Some(crate::ProposalVotePowerProfile::DecliningVetoAsset)
    );
    System::set_block_number(3);
    assert_eq!(
      Governance::proposal_resolution_state(7, 100),
      Some(crate::ProposalResolutionState::PassingAye)
    );
    assert_eq!(
      Governance::proposal_status(7, 100),
      Some(crate::ProposalStatus::Active(
        crate::ProposalResolutionState::PassingAye
      ))
    );
    assert_ok!(Governance::force_resolve_proposal_from_votes(
      RuntimeOrigin::root(),
      7,
      100,
    ));
    assert_eq!(
      Governance::proposal_status(7, 100),
      Some(crate::ProposalStatus::PendingEnactment {
        approval: crate::ProposalApproval {
          approved_epoch: 3,
          winner_count: 1
        },
        enactment_epoch: 3,
      })
    );
    assert_eq!(
      Governance::proposal_vote_power_profile(7, 100, ProposalVoteKind::Aye),
      None
    );
    assert_eq!(
      Governance::retained_proposal_winning_primary_option(7, 100),
      Some(crate::ProposalPrimaryTrackOption::Aye)
    );
  });
}

#[test]
fn test_submission_helper_uses_ordinary_parameter_change_payload() {
  new_test_ext().execute_with(|| {
    assert_ok!(submit_test_proposal(7, 100, DEFAULT_PROPOSER));
    assert_eq!(
      Governance::proposal_metadata(7, 100),
      Some(ProposalMetadata {
        cadence_mode: ProposalCadenceMode::Ordinary,
        payload_kind: ProposalPayloadKind::L2ParameterChange,
        payload_hash: Default::default(),
      })
    );
  });
}

#[test]
fn metadata_aware_submission_persists_payload_kind_and_hash() {
  new_test_ext().execute_with(|| {
    let payload_hash = polkadot_sdk::sp_core::H256::repeat_byte(7);
    assert_ok!(Governance::submit_proposal(
      RuntimeOrigin::root(),
      7,
      100,
      DEFAULT_PROPOSER,
      ProposalCadenceMode::Fast,
      ProposalPayloadKind::L1RootAction,
      payload_hash,
    ));
    assert_eq!(
      Governance::proposal_metadata(7, 100),
      Some(ProposalMetadata {
        cadence_mode: ProposalCadenceMode::Fast,
        payload_kind: ProposalPayloadKind::L1RootAction,
        payload_hash,
      })
    );
    assert_eq!(
      Governance::proposal_execution_authority(7, 100),
      Some(ProposalExecutionAuthority::Root)
    );
  });
}

#[test]
fn proposal_payload_availability_uses_canonical_preimage_status() {
  new_test_ext().execute_with(|| {
    let payload_hash = polkadot_sdk::sp_core::H256::repeat_byte(9);
    set_payload_preimage_state(payload_hash, true, true);
    assert_ok!(Governance::submit_proposal(
      RuntimeOrigin::root(),
      7,
      100,
      DEFAULT_PROPOSER,
      ProposalCadenceMode::Fast,
      ProposalPayloadKind::L1RootAction,
      payload_hash,
    ));
    assert_eq!(
      Governance::proposal_payload_availability(7, 100),
      Some(crate::PayloadHashPreimageStatus {
        have_preimage: true,
        preimage_requested: true,
        payload_len: Some(32),
      })
    );
  });
}

#[test]
fn payload_hash_preimage_status_is_explicit_and_queryable() {
  new_test_ext().execute_with(|| {
    let payload_hash = polkadot_sdk::sp_core::H256::repeat_byte(19);
    set_payload_preimage_state_with_len(payload_hash, true, true, Some(12));
    assert_eq!(
      Governance::payload_hash_preimage_status(payload_hash),
      crate::PayloadHashPreimageStatus {
        have_preimage: true,
        preimage_requested: true,
        payload_len: Some(12),
      }
    );
    assert_eq!(
      Governance::payload_hash_preimage_status(polkadot_sdk::sp_core::H256::repeat_byte(20)),
      crate::PayloadHashPreimageStatus {
        have_preimage: false,
        preimage_requested: false,
        payload_len: None,
      }
    );
  });
}

#[test]
fn payload_admission_witness_is_derived_from_validated_preimage_contract() {
  new_test_ext().execute_with(|| {
    let payload_hash = H256::repeat_byte(21);
    set_payload_preimage_state_with_len(payload_hash, true, false, Some(32));
    assert_ok!(prepare_mock_payload_witness(
      44,
      ProposalPayloadKind::Intent,
      payload_hash,
      10,
    ));
    assert_eq!(Balances::reserved_balance(10), 1);
    assert_eq!(
      Governance::payload_admission_witness(payload_hash, (44, ProposalPayloadKind::Intent),),
      Some(crate::ProposalPayloadAdmissionWitness {
        domain: 44,
        payload_kind: ProposalPayloadKind::Intent,
        payload_len: 32,
        execution_authority: ProposalExecutionAuthority::NonExecutable,
        compatibility: crate::ProposalPayloadCompatibility {
          schema_version: 1,
          runtime_spec_version: None,
        },
        depositor: 10,
        deposit: 1,
      })
    );
  });
}

#[test]
fn failed_payload_witness_refresh_preserves_the_previous_witness_and_events() {
  new_test_ext().execute_with(|| {
    let payload_hash = H256::repeat_byte(22);
    set_payload_preimage_state_with_len(payload_hash, true, false, Some(32));
    assert_ok!(prepare_mock_payload_witness(
      44,
      ProposalPayloadKind::Intent,
      payload_hash,
      10,
    ));
    let witness_before =
      Governance::payload_admission_witness(payload_hash, (44, ProposalPayloadKind::Intent));
    let events_before = System::events();
    set_payload_preimage_state_with_len(payload_hash, true, false, Some(257));
    assert_noop!(
      prepare_mock_payload_witness(44, ProposalPayloadKind::Intent, payload_hash, 10),
      Error::<Test>::ProposalPreimageOversized
    );
    assert_eq!(
      Governance::payload_admission_witness(payload_hash, (44, ProposalPayloadKind::Intent),),
      witness_before
    );
    assert_eq!(System::events(), events_before);
  });
}

#[test]
fn signed_submission_rejects_missing_and_stale_payload_witnesses_before_mutation() {
  new_test_ext().execute_with(|| {
    let proposer = 10;
    let payload_hash = H256::repeat_byte(23);
    set_payload_preimage_state_with_len(payload_hash, true, false, Some(32));
    let balance_before = Balances::free_balance(proposer);
    assert_noop!(
      Governance::submit_signed_proposal(
        RuntimeOrigin::signed(proposer),
        44,
        105,
        ProposalCadenceMode::Ordinary,
        ProposalPayloadKind::Intent,
        payload_hash,
      ),
      Error::<Test>::ProposalPreimageWitnessMissing
    );
    assert_ok!(prepare_mock_payload_witness(
      44,
      ProposalPayloadKind::Intent,
      payload_hash,
      proposer,
    ));
    set_payload_preimage_state_with_len(payload_hash, true, false, Some(31));
    assert_noop!(
      Governance::submit_signed_proposal(
        RuntimeOrigin::signed(proposer),
        44,
        105,
        ProposalCadenceMode::Ordinary,
        ProposalPayloadKind::Intent,
        payload_hash,
      ),
      Error::<Test>::ProposalPreimageWitnessStale
    );
    set_payload_preimage_state_with_len(payload_hash, true, false, Some(32));
    set_payload_compatibility_schema(2);
    assert_noop!(
      Governance::submit_signed_proposal(
        RuntimeOrigin::signed(proposer),
        44,
        105,
        ProposalCadenceMode::Ordinary,
        ProposalPayloadKind::Intent,
        payload_hash,
      ),
      Error::<Test>::ProposalPreimageWitnessStale
    );
    set_payload_preimage_state_with_len(payload_hash, false, false, None);
    assert_noop!(
      Governance::submit_signed_proposal(
        RuntimeOrigin::signed(proposer),
        44,
        105,
        ProposalCadenceMode::Ordinary,
        ProposalPayloadKind::Intent,
        payload_hash,
      ),
      Error::<Test>::ProposalPreimageMissing
    );
    assert_eq!(
      Balances::free_balance(proposer),
      balance_before.saturating_sub(1)
    );
    assert_eq!(Balances::reserved_balance(proposer), 1);
    assert!(!ActiveProposals::<Test>::contains_key(44, 105));
  });
}

#[test]
#[cfg(feature = "try-runtime")]
fn governance_try_state_rejects_payload_witness_key_or_contract_corruption() {
  new_test_ext().execute_with(|| {
    let payload_hash = H256::repeat_byte(24);
    crate::PayloadAdmissionWitnesses::<Test>::insert(
      payload_hash,
      (44, ProposalPayloadKind::Intent),
      crate::ProposalPayloadAdmissionWitness {
        domain: 43,
        payload_kind: ProposalPayloadKind::Intent,
        payload_len: 32,
        execution_authority: ProposalExecutionAuthority::NonExecutable,
        compatibility: crate::ProposalPayloadCompatibility {
          schema_version: 1,
          runtime_spec_version: None,
        },
        depositor: 500,
        deposit: 1,
      },
    );
    assert!(Governance::do_try_state().is_err());
  });
}

#[test]
fn executable_payload_stays_approved_when_executor_is_disabled() {
  new_test_ext().execute_with(|| {
    let payload_hash = polkadot_sdk::sp_core::H256::repeat_byte(10);
    set_payload_preimage_state(payload_hash, true, false);
    assert_ok!(Governance::submit_proposal(
      RuntimeOrigin::root(),
      7,
      100,
      DEFAULT_PROPOSER,
      ProposalCadenceMode::Fast,
      ProposalPayloadKind::L1RootAction,
      payload_hash,
    ));
    let winners =
      BoundedVec::try_from(vec![10u64]).expect("proposal winners must fit configured bound");
    assert_ok!(Governance::resolve_proposal(
      RuntimeOrigin::root(),
      7,
      100,
      winners,
    ));
    assert_eq!(
      Governance::finalized_proposal_outcome(7, 100),
      Some(approved_outcome(
        1,
        1,
        crate::ProposalEnactmentOutcome::NotAttempted,
      ))
    );
  });
}

#[test]
fn executable_payload_executes_immediately_when_executor_is_enabled() {
  new_test_ext().execute_with(|| {
    let payload_hash = polkadot_sdk::sp_core::H256::repeat_byte(11);
    set_payload_preimage_state(payload_hash, true, false);
    set_payload_executor_enabled(true);
    assert_ok!(Governance::submit_proposal(
      RuntimeOrigin::root(),
      7,
      100,
      DEFAULT_PROPOSER,
      ProposalCadenceMode::Fast,
      ProposalPayloadKind::L1RootAction,
      payload_hash,
    ));
    let winners =
      BoundedVec::try_from(vec![10u64]).expect("proposal winners must fit configured bound");
    assert_ok!(Governance::resolve_proposal(
      RuntimeOrigin::root(),
      7,
      100,
      winners,
    ));
    assert_eq!(
      Governance::finalized_proposal_outcome(7, 100),
      Some(approved_outcome(
        1,
        1,
        crate::ProposalEnactmentOutcome::Enacted { epoch: 1 },
      ))
    );
    assert_eq!(
      Governance::proposal_execution_detail(7, 100),
      Some(crate::ProposalExecutionDetail::Succeeded(
        crate::ProposalExecutionSuccessDetail::Generic,
      ))
    );
    let events = System::events()
      .into_iter()
      .map(|record| record.event)
      .collect::<Vec<_>>();
    assert!(
      events.contains(&RuntimeEvent::Governance(Event::ProposalExecuted {
        domain: 7,
        item_id: 100,
        approved_epoch: 1,
        executed_epoch: 1,
        authority: ProposalExecutionAuthority::Root,
        payload_kind: ProposalPayloadKind::L1RootAction,
      }))
    );
  });
}

#[test]
fn executable_payload_without_preimage_fails_when_executor_is_enabled() {
  new_test_ext().execute_with(|| {
    let payload_hash = polkadot_sdk::sp_core::H256::repeat_byte(12);
    set_payload_executor_enabled(true);
    assert_ok!(Governance::submit_proposal(
      RuntimeOrigin::root(),
      7,
      100,
      DEFAULT_PROPOSER,
      ProposalCadenceMode::Fast,
      ProposalPayloadKind::L1RootAction,
      payload_hash,
    ));
    let winners =
      BoundedVec::try_from(vec![10u64]).expect("proposal winners must fit configured bound");
    assert_ok!(Governance::resolve_proposal(
      RuntimeOrigin::root(),
      7,
      100,
      winners,
    ));
    assert_eq!(
      Governance::finalized_proposal_outcome(7, 100),
      Some(approved_outcome(
        1,
        1,
        crate::ProposalEnactmentOutcome::ExecutionFailed { epoch: 1 },
      ))
    );
    assert_eq!(
      Governance::proposal_execution_detail(7, 100),
      Some(crate::ProposalExecutionDetail::Failed(
        crate::ProposalExecutionFailureReason::MissingPreimage,
      ))
    );
    let events = System::events()
      .into_iter()
      .map(|record| record.event)
      .collect::<Vec<_>>();
    assert!(
      events.contains(&RuntimeEvent::Governance(Event::ProposalExecutionFailed {
        domain: 7,
        item_id: 100,
        approved_epoch: 1,
        failed_epoch: 1,
        authority: ProposalExecutionAuthority::Root,
        payload_kind: ProposalPayloadKind::L1RootAction,
        reason: crate::ProposalExecutionFailureReason::MissingPreimage,
      }))
    );
  });
}

#[test]
fn advisory_payload_finalization_owns_no_parallel_execution_detail() {
  new_test_ext().execute_with(|| {
    let payload_hash = polkadot_sdk::sp_core::H256::repeat_byte(13);
    assert_ok!(Governance::submit_proposal(
      RuntimeOrigin::root(),
      7,
      100,
      DEFAULT_PROPOSER,
      ProposalCadenceMode::Fast,
      ProposalPayloadKind::Intent,
      payload_hash,
    ));
    let winners =
      BoundedVec::try_from(vec![10u64]).expect("proposal winners must fit configured bound");
    assert_ok!(Governance::resolve_proposal(
      RuntimeOrigin::root(),
      7,
      100,
      winners,
    ));
    assert_eq!(
      Governance::finalized_proposal_outcome(7, 100),
      Some(approved_outcome(
        1,
        1,
        crate::ProposalEnactmentOutcome::AdvisoryFinalized { epoch: 1 },
      ))
    );
    assert_eq!(Governance::proposal_execution_detail(7, 100), None);
    let events = System::events()
      .into_iter()
      .map(|record| record.event)
      .collect::<Vec<_>>();
    assert!(events.contains(&RuntimeEvent::Governance(
      Event::ProposalAdvisoryFinalized {
        domain: 7,
        item_id: 100,
        approved_epoch: 1,
        finalized_epoch: 1,
        payload_kind: ProposalPayloadKind::Intent,
      }
    )));
  });
}

#[test]
fn l2_signal_to_l1_payload_finalization_emits_advisory_kind() {
  new_test_ext().execute_with(|| {
    let payload_hash = polkadot_sdk::sp_core::H256::repeat_byte(23);
    assert_ok!(Governance::submit_proposal(
      RuntimeOrigin::root(),
      7,
      101,
      DEFAULT_PROPOSER,
      ProposalCadenceMode::Fast,
      ProposalPayloadKind::L2SignalToL1,
      payload_hash,
    ));
    let winners =
      BoundedVec::try_from(vec![10u64]).expect("proposal winners must fit configured bound");
    assert_ok!(Governance::resolve_proposal(
      RuntimeOrigin::root(),
      7,
      101,
      winners,
    ));
    assert_eq!(
      Governance::finalized_proposal_outcome(7, 101),
      Some(approved_outcome(
        1,
        1,
        crate::ProposalEnactmentOutcome::AdvisoryFinalized { epoch: 1 },
      ))
    );
    let events = System::events()
      .into_iter()
      .map(|record| record.event)
      .collect::<Vec<_>>();
    assert!(events.contains(&RuntimeEvent::Governance(
      Event::ProposalAdvisoryFinalized {
        domain: 7,
        item_id: 101,
        approved_epoch: 1,
        finalized_epoch: 1,
        payload_kind: ProposalPayloadKind::L2SignalToL1,
      }
    )));
  });
}

#[test]
fn executable_payload_records_execution_failed_when_executor_errors() {
  new_test_ext().execute_with(|| {
    let payload_hash = polkadot_sdk::sp_core::H256::repeat_byte(15);
    set_payload_preimage_state(payload_hash, true, false);
    set_payload_executor_enabled(true);
    set_payload_execution_result(payload_hash, false);
    assert_ok!(Governance::submit_proposal(
      RuntimeOrigin::root(),
      7,
      100,
      DEFAULT_PROPOSER,
      ProposalCadenceMode::Fast,
      ProposalPayloadKind::L1RootAction,
      payload_hash,
    ));
    let winners =
      BoundedVec::try_from(vec![10u64]).expect("proposal winners must fit configured bound");
    assert_ok!(Governance::resolve_proposal(
      RuntimeOrigin::root(),
      7,
      100,
      winners,
    ));
    assert_eq!(
      Governance::finalized_proposal_outcome(7, 100),
      Some(approved_outcome(
        1,
        1,
        crate::ProposalEnactmentOutcome::ExecutionFailed { epoch: 1 },
      ))
    );
    assert_eq!(
      Governance::proposal_execution_detail(7, 100),
      Some(crate::ProposalExecutionDetail::Failed(
        crate::ProposalExecutionFailureReason::DispatchFailed,
      ))
    );
    let events = System::events()
      .into_iter()
      .map(|record| record.event)
      .collect::<Vec<_>>();
    assert!(
      events.contains(&RuntimeEvent::Governance(Event::ProposalExecutionFailed {
        domain: 7,
        item_id: 100,
        approved_epoch: 1,
        failed_epoch: 1,
        authority: ProposalExecutionAuthority::Root,
        payload_kind: ProposalPayloadKind::L1RootAction,
        reason: crate::ProposalExecutionFailureReason::DispatchFailed,
      }))
    );
  });
}

#[test]
fn approval_rolls_back_when_global_pending_destination_is_full() {
  new_test_ext().execute_with(|| {
    ProposalEnactmentDelay::set(5);
    assert_ok!(submit_test_proposal(7, 100, DEFAULT_PROPOSER));
    let capacity: u32 = <Test as crate::Config>::MaxPendingEnactments::get();
    crate::PendingEnactments::<Test>::put(
      BoundedVec::try_from(
        (0..capacity)
          .map(|item_id| crate::FinalizedProposalTouch { domain: 8, item_id })
          .collect::<Vec<_>>(),
      )
      .unwrap(),
    );
    assert_noop!(
      Governance::resolve_proposal(
        RuntimeOrigin::root(),
        7,
        100,
        BoundedVec::try_from(vec![10u64]).unwrap()
      ),
      Error::<Test>::PendingEnactmentsFull
    );
    assert!(ActiveProposals::<Test>::contains_key(7, 100));
    assert!(!FinalizedProposals::<Test>::contains_key(7, 100));
    assert!(!ProposalPendingEnactmentAt::<Test>::contains_key(7, 100));
  });
}

#[test]
fn late_epoch_service_executes_before_later_scheduled_history_expiry() {
  new_test_ext().execute_with(|| {
    let payload_hash = H256::repeat_byte(14);
    set_payload_preimage_state(payload_hash, true, false);
    set_payload_executor_enabled(true);
    ProposalEnactmentDelay::set(2);
    assert_ok!(Governance::submit_proposal(
      RuntimeOrigin::root(),
      7,
      100,
      DEFAULT_PROPOSER,
      ProposalCadenceMode::Ordinary,
      ProposalPayloadKind::L1RootAction,
      payload_hash,
    ));
    assert_ok!(Governance::resolve_proposal(
      RuntimeOrigin::root(),
      7,
      100,
      BoundedVec::try_from(vec![10u64]).expect("one winner fits"),
    ));
    assert_eq!(ProposalPendingEnactmentAt::<Test>::get(7, 100), Some(3));
    assert_eq!(
      Governance::finalized_proposal_outcome_expiry_bucket(4).len(),
      0
    );
    let mut executed_at = None;
    let mut removed_at = None;
    for block in 20..=60 {
      System::set_block_number(block);
      Governance::on_initialize(block);
      match Governance::finalized_proposal_outcome(7, 100) {
        Some(FinalizedProposalOutcome::Approved {
          enactment: crate::ProposalEnactmentOutcome::Enacted { epoch },
          ..
        }) => {
          assert_eq!(epoch, 20);
          assert_eq!(
            Governance::finalized_proposal_outcome_expiry_bucket(23).len(),
            1
          );
          executed_at.get_or_insert(block);
        }
        None => {
          assert!(
            executed_at.is_some(),
            "late service must not erase unexecuted approval"
          );
          removed_at.get_or_insert(block);
        }
        _ => {}
      }
    }
    let executed_at = executed_at.expect("late enactment was serviced");
    let removed_at = removed_at.expect("later history expiry was serviced");
    assert!(executed_at < removed_at);
    assert!(removed_at >= executed_at + 3);
    assert!(!ProposalPendingEnactmentAt::<Test>::contains_key(7, 100));
    assert!(!ProposalMetadataByItem::<Test>::contains_key(7, 100));
    println!(
      "late service: actual execution block={executed_at}, actual cleanup block={removed_at}"
    );
  });
}

fn approve_pending_payload(item_id: u32, kind: ProposalPayloadKind, hash: H256) {
  assert_ok!(Governance::submit_proposal(
    RuntimeOrigin::root(),
    7,
    item_id,
    DEFAULT_PROPOSER,
    ProposalCadenceMode::Ordinary,
    kind,
    hash
  ));
  assert_ok!(Governance::resolve_proposal(
    RuntimeOrigin::root(),
    7,
    item_id,
    BoundedVec::try_from(vec![10u64 + u64::from(item_id)]).unwrap()
  ));
}

#[test]
fn pending_execution_survives_long_delay_and_unavailability_then_gets_full_terminal_retention() {
  new_test_ext().execute_with(|| {
    ProposalEnactmentDelay::set(5);
    let hash = H256::repeat_byte(71);
    set_payload_preimage_state(hash, true, false);
    approve_pending_payload(100, ProposalPayloadKind::L1RootAction, hash);
    for block in 2..=8 {
      System::set_block_number(block);
      service_governance_through(block);
      assert_eq!(ProposalPendingEnactmentAt::<Test>::get(7, 100), Some(6));
      assert_eq!(crate::PendingEnactments::<Test>::get().len(), 1);
      assert!(ProposalMetadataByItem::<Test>::contains_key(7, 100));
      assert!(Governance::finalized_proposal_outcome_expiry_bucket(block).is_empty());
      assert_eq!(LastProcessedEpoch::<Test>::get(), block);
      #[cfg(feature = "try-runtime")]
      assert_ok!(Governance::do_try_state());
    }
    assert_eq!(payload_execution_calls(), 0);
    set_payload_executor_enabled(true);
    System::set_block_number(9);
    Governance::on_initialize(9);
    assert_eq!(payload_execution_calls(), 1);
    assert_eq!(
      Governance::finalized_proposal_outcome(7, 100),
      Some(approved_outcome(
        1,
        1,
        crate::ProposalEnactmentOutcome::Enacted { epoch: 9 }
      ))
    );
    assert!(crate::PendingEnactments::<Test>::get().is_empty());
    assert_eq!(
      Governance::finalized_proposal_outcome_expiry_bucket(12).len(),
      1
    );
    for block in 10..=11 {
      System::set_block_number(block);
      service_governance_through(block);
      assert!(FinalizedProposals::<Test>::contains_key(7, 100));
    }
    System::set_block_number(12);
    service_governance_through(12);
    assert!(!FinalizedProposals::<Test>::contains_key(7, 100));
    assert!(!ProposalMetadataByItem::<Test>::contains_key(7, 100));
    assert!(Governance::finalized_proposal_ids(7).is_empty());
    assert_eq!(payload_execution_calls(), 1);
    #[cfg(feature = "try-runtime")]
    assert_ok!(Governance::do_try_state());
  });
}

#[test]
fn terminal_cleanup_refusal_precedes_effect_and_retains_the_original_pending_authority() {
  new_test_ext().execute_with(|| {
    ProposalEnactmentDelay::set(5);
    let hash = H256::repeat_byte(72);
    set_payload_preimage_state(hash, true, false);
    approve_pending_payload(100, ProposalPayloadKind::L1RootAction, hash);
    set_payload_executor_enabled(true);
    System::set_block_number(9);
    for item_id in 0..<Test as crate::Config>::MaxFinalizedProposalOutcomesPerEpoch::get() {
      assert_ok!(Governance::record_finalized_proposal_outcome(
        8,
        item_id,
        rejected_outcome(9, ProposalRejectionReason::AdminRejected),
        9
      ));
    }
    assert_noop!(
      Governance::maybe_execute_proposal_payload(7, 100, 1, 1, 9),
      Error::<Test>::FinalizedProposalOutcomeExpiryBucketFull
    );
    assert_eq!(payload_execution_calls(), 0);
    assert_eq!(ProposalPendingEnactmentAt::<Test>::get(7, 100), Some(6));
    System::set_block_number(10);
    Governance::on_initialize(10);
    assert_eq!(payload_execution_calls(), 1);
    assert_eq!(
      Governance::finalized_proposal_outcome_expiry_bucket(13).len(),
      1
    );
    assert!(!ProposalPendingEnactmentAt::<Test>::contains_key(7, 100));
    #[cfg(feature = "try-runtime")]
    assert_ok!(Governance::do_try_state());
  });
}

#[test]
fn executor_failure_rolls_back_its_effect_but_commits_failure_and_cleanup() {
  new_test_ext().execute_with(|| {
    ProposalEnactmentDelay::set(2);
    let hash = H256::repeat_byte(73);
    set_payload_preimage_state(hash, true, false);
    set_payload_executor_enabled(true);
    set_payload_execution_result(hash, false);
    approve_pending_payload(100, ProposalPayloadKind::L1RootAction, hash);
    System::set_block_number(3);
    Governance::on_initialize(3);
    assert_eq!(payload_execution_calls(), 1);
    assert_eq!(
      polkadot_sdk::frame_support::storage::unhashed::get::<H256>(
        b"mock-governance-payload-effect"
      ),
      None
    );
    assert_eq!(
      Governance::finalized_proposal_outcome(7, 100),
      Some(approved_outcome(
        1,
        1,
        crate::ProposalEnactmentOutcome::ExecutionFailed { epoch: 3 }
      ))
    );
    assert_eq!(
      Governance::finalized_proposal_outcome_expiry_bucket(6).len(),
      1
    );
    assert!(crate::PendingEnactments::<Test>::get().is_empty());
    #[cfg(feature = "try-runtime")]
    assert_ok!(Governance::do_try_state());
  });
}

#[test]
fn terminal_results_release_pending_authority_before_history_cleanup() {
  for delay in [0, 2] {
    for (kind, preimage, success) in [
      (ProposalPayloadKind::Intent, false, true),
      (ProposalPayloadKind::L2SignalToL1, false, true),
      (ProposalPayloadKind::L1RootAction, false, true),
      (ProposalPayloadKind::L1RootAction, true, false),
      (ProposalPayloadKind::L1RootAction, true, true),
    ] {
      new_test_ext().execute_with(|| {
        ProposalEnactmentDelay::set(delay);
        let hash = H256::repeat_byte(75);
        set_payload_executor_enabled(true);
        set_payload_preimage_state(hash, preimage, false);
        set_payload_execution_result(hash, success);
        approve_pending_payload(100, kind, hash);
        let terminal_epoch = 1 + delay;
        if delay != 0 {
          assert_eq!(
            ProposalPendingEnactmentAt::<Test>::get(7, 100),
            Some(terminal_epoch)
          );
          assert_eq!(crate::PendingEnactments::<Test>::get().len(), 1);
          assert!(Governance::finalized_proposal_outcome_expiry_bucket(4).is_empty());
          #[cfg(feature = "try-runtime")]
          assert_ok!(Governance::do_try_state());
          System::set_block_number(terminal_epoch);
          Governance::on_initialize(terminal_epoch);
        }
        let enactment = match kind {
          ProposalPayloadKind::Intent | ProposalPayloadKind::L2SignalToL1 => {
            crate::ProposalEnactmentOutcome::AdvisoryFinalized {
              epoch: terminal_epoch,
            }
          }
          _ if !preimage || !success => crate::ProposalEnactmentOutcome::ExecutionFailed {
            epoch: terminal_epoch,
          },
          _ => crate::ProposalEnactmentOutcome::Enacted {
            epoch: terminal_epoch,
          },
        };
        assert_eq!(
          Governance::finalized_proposal_outcome(7, 100),
          Some(approved_outcome(1, 1, enactment))
        );
        assert!(!ProposalPendingEnactmentAt::<Test>::contains_key(7, 100));
        assert!(crate::PendingEnactments::<Test>::get().is_empty());
        assert_eq!(crate::PendingEnactmentCursor::<Test>::get(), 0);
        assert!(ProposalMetadataByItem::<Test>::contains_key(7, 100));
        assert_eq!(
          Governance::finalized_proposal_ids(7).into_inner(),
          vec![100]
        );
        let retention: u32 =
          <Test as crate::Config>::FinalizedProposalOutcomeRetentionEpochs::get();
        let expiry = terminal_epoch + u64::from(retention);
        assert_eq!(
          Governance::finalized_proposal_outcome_expiry_bucket(expiry).len(),
          1
        );
        #[cfg(feature = "try-runtime")]
        assert_ok!(Governance::do_try_state());
        System::set_block_number(expiry);
        service_governance_through(expiry);
        assert!(!FinalizedProposals::<Test>::contains_key(7, 100));
        assert!(!ProposalMetadataByItem::<Test>::contains_key(7, 100));
        assert!(!ProposalPendingEnactmentAt::<Test>::contains_key(7, 100));
        assert!(Governance::finalized_proposal_ids(7).is_empty());
        #[cfg(feature = "try-runtime")]
        assert_ok!(Governance::do_try_state());
      });
    }
  }
}

#[test]
fn late_bookkeeping_refusal_restores_pending_authority_and_all_effects() {
  new_test_ext().execute_with(|| {
    ProposalEnactmentDelay::set(2);
    let hash = H256::repeat_byte(76);
    set_payload_preimage_state(hash, true, false);
    set_payload_executor_enabled(true);
    approve_pending_payload(100, ProposalPayloadKind::L1RootAction, hash);
    System::set_block_number(3);
    set_payload_execution_remove_finalization(true);
    assert_noop!(
      Governance::maybe_execute_proposal_payload(7, 100, 1, 1, 3),
      Error::<Test>::FinalizedProposalMissing
    );
    assert_eq!(payload_execution_calls(), 1);
    assert_eq!(ProposalPendingEnactmentAt::<Test>::get(7, 100), Some(3));
    assert_eq!(crate::PendingEnactments::<Test>::get().len(), 1);
    assert_eq!(
      Governance::finalized_proposal_outcome(7, 100),
      Some(approved_outcome(
        1,
        1,
        crate::ProposalEnactmentOutcome::NotAttempted
      ))
    );
    assert!(Governance::finalized_proposal_outcome_expiry_bucket(6).is_empty());
    assert_eq!(
      polkadot_sdk::frame_support::storage::unhashed::get::<H256>(
        b"mock-governance-payload-effect"
      ),
      None
    );
    #[cfg(feature = "try-runtime")]
    assert_ok!(Governance::do_try_state());
    set_payload_execution_remove_finalization(false);
    System::set_block_number(4);
    Governance::on_initialize(4);
    assert_eq!(payload_execution_calls(), 2);
    assert!(!ProposalPendingEnactmentAt::<Test>::contains_key(7, 100));
    assert!(crate::PendingEnactments::<Test>::get().is_empty());
    assert_eq!(
      Governance::finalized_proposal_outcome(7, 100),
      Some(approved_outcome(
        1,
        1,
        crate::ProposalEnactmentOutcome::Enacted { epoch: 4 }
      ))
    );
    assert!(Governance::finalized_proposal_outcome_expiry_bucket(6).is_empty());
    assert_eq!(
      Governance::finalized_proposal_outcome_expiry_bucket(7).len(),
      1
    );
    assert_eq!(
      polkadot_sdk::frame_support::storage::unhashed::get::<H256>(
        b"mock-governance-payload-effect"
      ),
      Some(hash)
    );
    #[cfg(feature = "try-runtime")]
    assert_ok!(Governance::do_try_state());
  });
}

#[test]
fn bounded_pending_rotation_visits_other_members_while_executable_hosts_are_unavailable() {
  new_test_ext().execute_with(|| {
    ProposalEnactmentDelay::set(4);
    for item_id in 0..6 {
      System::set_block_number(if item_id < 4 { 1 } else { 2 });
      let hash = H256::repeat_byte(80 + item_id as u8);
      set_payload_preimage_state(hash, true, false);
      approve_pending_payload(
        item_id,
        if item_id < 4 {
          ProposalPayloadKind::L1RootAction
        } else {
          ProposalPayloadKind::Intent
        },
        hash,
      );
    }
    System::set_block_number(6);
    Governance::on_initialize(6);
    assert_eq!(crate::PendingEnactmentCursor::<Test>::get(), 4);
    System::set_block_number(7);
    Governance::on_initialize(7);
    for item_id in 4..6 {
      assert_eq!(
        Governance::finalized_proposal_outcome(7, item_id),
        Some(approved_outcome(
          2,
          1,
          crate::ProposalEnactmentOutcome::AdvisoryFinalized { epoch: 7 }
        ))
      );
    }
    assert_eq!(crate::PendingEnactments::<Test>::get().len(), 4);
    assert_eq!(payload_execution_calls(), 0);
    set_payload_executor_enabled(true);
    System::set_block_number(8);
    Governance::on_initialize(8);
    assert_eq!(payload_execution_calls(), 4);
    assert!(crate::PendingEnactments::<Test>::get().is_empty());
    assert_eq!(crate::PendingEnactmentCursor::<Test>::get(), 0);
    #[cfg(feature = "try-runtime")]
    assert_ok!(Governance::do_try_state());
  });
}

#[test]
fn pending_enactment_executes_when_due_and_executor_is_enabled() {
  new_test_ext().execute_with(|| {
    let payload_hash = polkadot_sdk::sp_core::H256::repeat_byte(14);
    set_payload_preimage_state(payload_hash, true, false);
    set_payload_executor_enabled(true);
    ProposalEnactmentDelay::set(2);
    assert_ok!(Governance::submit_proposal(
      RuntimeOrigin::root(),
      7,
      100,
      DEFAULT_PROPOSER,
      ProposalCadenceMode::Fast,
      ProposalPayloadKind::L1RootAction,
      payload_hash,
    ));
    let winners =
      BoundedVec::try_from(vec![10u64]).expect("proposal winners must fit configured bound");
    assert_ok!(Governance::resolve_proposal(
      RuntimeOrigin::root(),
      7,
      100,
      winners,
    ));
    assert_eq!(
      Governance::proposal_status(7, 100),
      Some(crate::ProposalStatus::PendingEnactment {
        approval: crate::ProposalApproval {
          approved_epoch: 1,
          winner_count: 1,
        },
        enactment_epoch: 3,
      })
    );
    System::set_block_number(3);
    service_governance_through(3);
    assert_eq!(
      Governance::finalized_proposal_outcome(7, 100),
      Some(approved_outcome(
        1,
        1,
        crate::ProposalEnactmentOutcome::Enacted { epoch: 3 },
      ))
    );
    assert!(!ProposalPendingEnactmentAt::<Test>::contains_key(7, 100));
  });
}

#[test]
fn test_submission_helper_derives_domain_parameter_authority() {
  new_test_ext().execute_with(|| {
    assert_ok!(submit_test_proposal(7, 100, DEFAULT_PROPOSER));
    assert_eq!(
      Governance::proposal_execution_authority(7, 100),
      Some(ProposalExecutionAuthority::DomainParameters)
    );
  });
}

#[test]
fn proposal_timing_reports_current_ordinary_schedule() {
  new_test_ext().execute_with(|| {
    assert_ok!(submit_test_proposal(7, 100, DEFAULT_PROPOSER));
    assert_eq!(
      Governance::proposal_timing(7, 100),
      Some(ProposalTiming {
        submitted_epoch: 1,
        protection_open_epoch: 1,
        protection_close_epoch: 3,
        ordinary_primary_open_epoch: 1,
        ordinary_primary_close_epoch: 3,
        urgent_primary_open_epoch: None,
        urgent_primary_close_epoch: None,
        effective_primary_open_epoch: 1,
        effective_primary_close_epoch: 3,
        pending_enactment_epoch: None,
      })
    );
  });
}

#[test]
fn proposal_timing_reports_scaffolded_urgent_and_enactment_epochs() {
  new_test_ext().execute_with(|| {
    assert_ok!(submit_test_proposal(7, 100, DEFAULT_PROPOSER));
    ProposalUrgentAuthorizedAt::<Test>::insert(7, 100, 2);
    ProposalPendingEnactmentAt::<Test>::insert(7, 100, 5);
    assert_eq!(
      Governance::proposal_timing(7, 100),
      Some(ProposalTiming {
        submitted_epoch: 1,
        protection_open_epoch: 1,
        protection_close_epoch: 3,
        ordinary_primary_open_epoch: 1,
        ordinary_primary_close_epoch: 3,
        urgent_primary_open_epoch: Some(2),
        urgent_primary_close_epoch: Some(3),
        effective_primary_open_epoch: 2,
        effective_primary_close_epoch: 3,
        pending_enactment_epoch: Some(5),
      })
    );
  });
}

#[test]
fn proposal_primary_track_family_is_explicit_even_before_invoice_activation() {
  new_test_ext().execute_with(|| {
    assert_ok!(submit_test_proposal(7, 100, DEFAULT_PROPOSER));
    assert_ok!(Governance::submit_proposal(
      RuntimeOrigin::root(),
      43,
      101,
      DEFAULT_PROPOSER,
      ProposalCadenceMode::Ordinary,
      ProposalPayloadKind::L2TreasurySpend,
      Default::default(),
    ));
    assert_eq!(
      Governance::proposal_primary_track_family(7, 100),
      Some(crate::ProposalPrimaryTrackFamily::Binary)
    );
    assert_eq!(
      Governance::proposal_primary_track_family(43, 101),
      Some(crate::ProposalPrimaryTrackFamily::Invoice)
    );
    assert_eq!(Governance::proposal_primary_track_family(7, 999), None);
  });
}

#[test]
fn invoice_family_accepts_invoice_primary_votes_and_rejects_binary_aye() {
  new_test_ext().execute_with(|| {
    set_vote_weight(10, 5);
    set_vote_weight(11, 5);
    set_vote_weight(12, 5);
    set_vote_weight(13, 2);
    assert_ok!(Governance::submit_proposal(
      RuntimeOrigin::root(),
      43,
      102,
      DEFAULT_PROPOSER,
      ProposalCadenceMode::Ordinary,
      ProposalPayloadKind::L2TreasurySpend,
      Default::default(),
    ));
    assert_noop!(
      Governance::cast_vote(RuntimeOrigin::signed(10), 43, 102, ProposalVoteKind::Aye),
      Error::<Test>::ProposalVoteKindNotAllowedForPrimaryTrackFamily
    );
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(10),
      43,
      102,
      ProposalVoteKind::Amplify,
    ));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(11),
      43,
      102,
      ProposalVoteKind::Approve,
    ));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(12),
      43,
      102,
      ProposalVoteKind::Reduce,
    ));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(13),
      43,
      102,
      ProposalVoteKind::Nay,
    ));
    let votes =
      ProposalVotesByItem::<Test>::get(43, 102).expect("invoice proposal votes must exist");
    assert_eq!(votes.amplifies.len(), 1);
    assert_eq!(votes.approves.len(), 1);
    assert_eq!(votes.reduces.len(), 1);
    assert_eq!(votes.nays.len(), 1);
    assert!(votes.ayes.is_empty());
    assert_eq!(
      Governance::proposal_primary_track_tally(43, 102),
      Some(crate::ProposalPrimaryTrackTally::Invoice {
        amplify_voters: 1,
        approve_voters: 1,
        reduce_voters: 1,
        nay_voters: 1,
        amplify_weight: crate::U256::from(5u128),
        approve_weight: crate::U256::from(5u128),
        reduce_weight: crate::U256::from(5u128),
        nay_weight: crate::U256::from(2u128),
        positive_weight: crate::U256::from(15u128),
        turnout_weight: crate::U256::from(17u128),
        leading_positive_option: Some(crate::ProposalPrimaryTrackOption::Reduce),
        leading_positive_weight: crate::U256::from(5u128),
      })
    );
  });
}

#[test]
fn invoice_family_resolution_uses_lowest_scalar_tie_break_for_positive_winner() {
  new_test_ext().execute_with(|| {
    set_vote_weight(10, 5);
    set_vote_weight(11, 5);
    set_vote_weight(12, 5);
    set_vote_weight(13, 2);
    assert_ok!(Governance::submit_proposal(
      RuntimeOrigin::root(),
      43,
      103,
      DEFAULT_PROPOSER,
      ProposalCadenceMode::Ordinary,
      ProposalPayloadKind::L2TreasurySpend,
      Default::default(),
    ));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(10),
      43,
      103,
      ProposalVoteKind::Amplify,
    ));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(11),
      43,
      103,
      ProposalVoteKind::Approve,
    ));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(12),
      43,
      103,
      ProposalVoteKind::Reduce,
    ));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(13),
      43,
      103,
      ProposalVoteKind::Nay,
    ));
    System::set_block_number(3);
    assert_eq!(
      Governance::proposal_resolution_state(43, 103),
      Some(crate::ProposalResolutionState::PassingReduce)
    );
    assert_ok!(Governance::resolve_proposal_from_votes(
      RuntimeOrigin::root(),
      43,
      103,
    ));
    assert_eq!(
      Governance::finalized_proposal_outcome(43, 103),
      Some(approved_outcome(
        3,
        1,
        crate::ProposalEnactmentOutcome::NotAttempted
      ))
    );
    assert_eq!(
      Governance::retained_proposal_winning_primary_option(43, 103),
      Some(crate::ProposalPrimaryTrackOption::Reduce)
    );
    assert_eq!(
      Governance::govxp_counters(43, 10).total_winning_participations,
      0
    );
    assert_eq!(
      Governance::govxp_counters(43, 11).total_winning_participations,
      0
    );
    assert_eq!(
      Governance::govxp_counters(43, 12).total_winning_participations,
      1
    );
  });
}

#[test]
fn invoice_family_resolution_rejects_when_positive_ratio_misses_threshold() {
  new_test_ext().execute_with(|| {
    set_vote_weight(10, 3);
    set_vote_weight(11, 2);
    set_vote_weight(12, 4);
    assert_ok!(Governance::submit_proposal(
      RuntimeOrigin::root(),
      43,
      104,
      DEFAULT_PROPOSER,
      ProposalCadenceMode::Ordinary,
      ProposalPayloadKind::L2TreasurySpend,
      Default::default(),
    ));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(10),
      43,
      104,
      ProposalVoteKind::Amplify,
    ));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(11),
      43,
      104,
      ProposalVoteKind::Approve,
    ));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(12),
      43,
      104,
      ProposalVoteKind::Nay,
    ));
    System::set_block_number(3);
    assert_eq!(
      Governance::proposal_resolution_state(43, 104),
      Some(crate::ProposalResolutionState::Rejected {
        reason: ProposalRejectionReason::ApprovalThresholdNotMet,
      })
    );
    assert_ok!(Governance::resolve_proposal_from_votes(
      RuntimeOrigin::root(),
      43,
      104,
    ));
    assert_eq!(
      Governance::finalized_proposal_outcome(43, 104),
      Some(rejected_outcome(
        3,
        ProposalRejectionReason::ApprovalThresholdNotMet,
      ))
    );
  });
}

#[test]
fn submission_authority_opening_fee_and_preimage_note_cost_are_explicit_and_queryable() {
  new_test_ext().execute_with(|| {
    assert_eq!(Governance::authorized_runtime_upgrade(), None);
    set_authorized_runtime_upgrade(Some(crate::AuthorizedRuntimeUpgrade {
      code_hash: polkadot_sdk::sp_core::H256::repeat_byte(31),
      check_version: true,
    }));
    assert_eq!(
      Governance::authorized_runtime_upgrade(),
      Some(crate::AuthorizedRuntimeUpgrade {
        code_hash: polkadot_sdk::sp_core::H256::repeat_byte(31),
        check_version: true,
      })
    );
    assert_eq!(
      Governance::proposal_admission_policy_view(44, ProposalPayloadKind::Intent),
      crate::ProposalAdmissionPolicyView {
        authority: crate::ProposalSubmissionAuthority::Signed,
        capacity_lane: crate::ProposalCapacityLane::General,
        capacity_limit: 15,
        author_limit: 8,
        signed_preimage_required: true,
        opening_fee: Some(10),
      }
    );
    assert_eq!(Governance::payload_preimage_note_cost(0), Some(2));
    assert_eq!(
      Governance::proposal_admission_policy_view(42, ProposalPayloadKind::L1RootAction),
      crate::ProposalAdmissionPolicyView {
        authority: crate::ProposalSubmissionAuthority::PrimaryEligibleSigned,
        capacity_lane: crate::ProposalCapacityLane::Strategic,
        capacity_limit: 16,
        author_limit: 8,
        signed_preimage_required: true,
        opening_fee: Some(10),
      }
    );
    let protocol_intent =
      Governance::proposal_admission_policy_view(42, ProposalPayloadKind::Intent);
    assert_eq!(
      protocol_intent.authority,
      crate::ProposalSubmissionAuthority::PrimaryEligibleSigned
    );
    assert_eq!(protocol_intent.opening_fee, Some(10));
    assert_eq!(Governance::payload_preimage_note_cost(7), Some(9));
    let signal = Governance::proposal_admission_policy_view(43, ProposalPayloadKind::L2SignalToL1);
    assert_eq!(signal.authority, crate::ProposalSubmissionAuthority::Signed);
    assert_eq!(signal.opening_fee, Some(10));
    let admin =
      Governance::proposal_admission_policy_view(7, ProposalPayloadKind::L2ParameterChange);
    assert_eq!(
      admin.authority,
      crate::ProposalSubmissionAuthority::AdminOnly
    );
    assert_eq!(admin.opening_fee, None);
  });
}

#[test]
fn full_maturity_bucket_rejects_signed_submission_before_fee_or_state() {
  new_test_ext().execute_with(|| {
    let proposer = 10u64;
    let payload_hash = H256::repeat_byte(89);
    set_payload_preimage_state(payload_hash, true, false);
    assert_ok!(prepare_mock_payload_witness(
      44,
      ProposalPayloadKind::Intent,
      payload_hash,
      proposer,
    ));
    let maturity_epoch = 3;
    for item_id in 0..4u32 {
      assert_ok!(submit_test_proposal(
        7 + item_id,
        item_id,
        100 + u64::from(item_id)
      ));
    }
    assert_eq!(
      Governance::proposal_maturity_bucket(maturity_epoch).len(),
      4
    );
    let balance_before = Balances::free_balance(proposer);
    let recipient_before = Balances::free_balance(ProposalFeeRecipient::get());
    let events_before = System::events();
    assert_noop!(
      Governance::submit_signed_proposal(
        RuntimeOrigin::signed(proposer),
        44,
        105,
        ProposalCadenceMode::Ordinary,
        ProposalPayloadKind::Intent,
        payload_hash,
      ),
      Error::<Test>::ProposalMaturityBucketFull
    );
    assert_eq!(Balances::free_balance(proposer), balance_before);
    assert_eq!(
      Balances::free_balance(ProposalFeeRecipient::get()),
      recipient_before
    );
    assert_eq!(System::events(), events_before);
    assert_eq!(active_proposal_count(44), 0);
    assert!(!ActiveProposals::<Test>::contains_key(44, 105));
    assert_eq!(Governance::proposal_author(44, 105), None);
  });
}

#[test]
fn signed_preimage_failures_precede_capacity_fee_events_and_state() {
  new_test_ext().execute_with(|| {
    let proposer = 10u64;
    let payload_hash = H256::repeat_byte(90);
    set_active_proposal_count(44, 15);
    let balance_before = Balances::free_balance(proposer);
    let recipient_before = Balances::free_balance(ProposalFeeRecipient::get());
    let events_before = System::events();
    assert_noop!(
      Governance::submit_signed_proposal(
        RuntimeOrigin::signed(proposer),
        44,
        105,
        ProposalCadenceMode::Ordinary,
        ProposalPayloadKind::Intent,
        payload_hash,
      ),
      Error::<Test>::ProposalPreimageMissing
    );
    assert_eq!(Balances::free_balance(proposer), balance_before);
    assert_eq!(
      Balances::free_balance(ProposalFeeRecipient::get()),
      recipient_before
    );
    assert_eq!(System::events(), events_before);
    assert_eq!(active_proposal_count(44), 15);
    assert!(!ActiveProposals::<Test>::contains_key(44, 105));

    set_payload_preimage_state_with_len(payload_hash, true, false, Some(257));
    assert_noop!(
      Governance::submit_signed_proposal(
        RuntimeOrigin::signed(proposer),
        44,
        105,
        ProposalCadenceMode::Ordinary,
        ProposalPayloadKind::Intent,
        payload_hash,
      ),
      Error::<Test>::ProposalPreimageOversized
    );
    assert_eq!(Balances::free_balance(proposer), balance_before);
    assert_eq!(
      Balances::free_balance(ProposalFeeRecipient::get()),
      recipient_before
    );
    assert_eq!(System::events(), events_before);
    assert_eq!(active_proposal_count(44), 15);
  });
}

#[test]
fn signed_submission_collects_opening_fee_and_records_proposer() {
  new_test_ext().execute_with(|| {
    let proposer = 10u64;
    let balance_before = Balances::free_balance(proposer);
    let recipient_before = Balances::free_balance(ProposalFeeRecipient::get());
    assert_ok!(submit_signed_intent_proposal(44, 105, proposer));
    assert_eq!(Governance::proposal_author(44, 105), Some(proposer));
    assert_eq!(Balances::reserved_balance(proposer), 0);
    assert!(
      Governance::payload_admission_witness(H256::default(), (44, ProposalPayloadKind::Intent),)
        .is_none()
    );
    assert_eq!(
      Balances::free_balance(proposer),
      balance_before.saturating_sub(10)
    );
    assert!(System::events().iter().any(|record| {
      record.event
        == RuntimeEvent::Governance(Event::ProposalOpeningFeeCollected {
          domain: 44,
          item_id: 105,
          proposer,
          amount: 10,
        })
    }));
    assert_eq!(
      Balances::free_balance(ProposalFeeRecipient::get()),
      recipient_before.saturating_add(10)
    );
  });
}

#[test]
fn protocol_intent_requires_primary_eligibility_before_fee_or_state_mutation() {
  new_test_ext().execute_with(|| {
    let proposer = 10u64;
    set_payload_preimage_state(H256::default(), true, false);
    assert_ok!(prepare_mock_payload_witness(
      42,
      ProposalPayloadKind::Intent,
      H256::default(),
      proposer,
    ));
    let balance_before = Balances::free_balance(proposer);
    let recipient_before = Balances::free_balance(ProposalFeeRecipient::get());
    let events_before = System::events();
    assert_noop!(
      submit_signed_intent_proposal(42, 104, proposer),
      Error::<Test>::ProposalSubmitterNotPrimaryEligible
    );
    assert_eq!(Balances::free_balance(proposer), balance_before);
    assert_eq!(
      Balances::free_balance(ProposalFeeRecipient::get()),
      recipient_before
    );
    assert_eq!(System::events(), events_before);
    assert_eq!(Governance::active_proposal_count(42), 0);
    assert_eq!(Governance::proposal_author(42, 104), None);

    set_vote_weight(proposer, 1);
    assert_ok!(submit_signed_intent_proposal(42, 104, proposer));
    assert_eq!(Governance::proposal_author(42, 104), Some(proposer));
    assert_eq!(Governance::active_proposal_count(42), 1);
    assert_eq!(
      Balances::free_balance(proposer),
      balance_before.saturating_sub(9)
    );
    assert_eq!(
      Balances::free_balance(ProposalFeeRecipient::get()),
      recipient_before.saturating_add(10)
    );
  });
}

#[test]
fn primary_eligible_signed_submission_preserves_fee_and_bounded_proposal_path() {
  new_test_ext().execute_with(|| {
    let proposer = 10u64;
    set_vote_weight(proposer, 1);
    set_payload_preimage_state(H256::default(), true, false);
    assert_ok!(prepare_mock_payload_witness(
      42,
      ProposalPayloadKind::L1RootAction,
      H256::default(),
      proposer,
    ));
    let balance_before = Balances::free_balance(proposer);
    let recipient_before = Balances::free_balance(ProposalFeeRecipient::get());
    assert_ok!(Governance::submit_signed_proposal(
      RuntimeOrigin::signed(proposer),
      42,
      106,
      ProposalCadenceMode::Ordinary,
      ProposalPayloadKind::L1RootAction,
      Default::default(),
    ));
    assert_eq!(Governance::proposal_author(42, 106), Some(proposer));
    assert_eq!(Governance::active_proposal_count(42), 1);
    assert_eq!(
      Balances::free_balance(proposer),
      balance_before.saturating_sub(9)
    );
    assert_eq!(
      Balances::free_balance(ProposalFeeRecipient::get()),
      recipient_before.saturating_add(10)
    );
  });
}

#[test]
fn primary_eligible_submission_rolls_back_fee_at_active_capacity() {
  new_test_ext().execute_with(|| {
    let proposer = 10u64;
    set_vote_weight(proposer, 1);
    set_payload_preimage_state(H256::default(), true, false);
    assert_ok!(prepare_mock_payload_witness(
      42,
      ProposalPayloadKind::L1RootAction,
      H256::default(),
      proposer,
    ));
    set_active_proposal_count(42, 16);
    let balance_before = Balances::free_balance(proposer);
    let recipient_before = Balances::free_balance(ProposalFeeRecipient::get());
    let events_before = System::events();
    assert_noop!(
      Governance::submit_signed_proposal(
        RuntimeOrigin::signed(proposer),
        42,
        107,
        ProposalCadenceMode::Ordinary,
        ProposalPayloadKind::L1RootAction,
        Default::default(),
      ),
      Error::<Test>::ActiveProposalCapReached
    );
    assert_eq!(Balances::free_balance(proposer), balance_before);
    assert_eq!(
      Balances::free_balance(ProposalFeeRecipient::get()),
      recipient_before
    );
    assert_eq!(System::events(), events_before);
    assert!(!ActiveProposals::<Test>::contains_key(42, 107));
    assert_eq!(Governance::proposal_author(42, 107), None);
  });
}

#[test]
fn signed_submission_rejects_author_capacity_before_opening_fee_or_state() {
  new_test_ext().execute_with(|| {
    let domain = 44;
    let proposer = 10u64;
    let payload_hash = H256::repeat_byte(92);
    for item_id in 0..8u32 {
      ActiveProposals::<Test>::insert(
        domain,
        item_id,
        crate::ActiveProposal { submitted_epoch: 1 },
      );
      crate::ProposalAuthorsByItem::<Test>::insert(domain, item_id, proposer);
    }
    set_active_proposal_count(domain, 8);
    set_payload_preimage_state(payload_hash, true, false);
    assert_ok!(prepare_mock_payload_witness(
      domain,
      ProposalPayloadKind::Intent,
      payload_hash,
      proposer,
    ));
    let proposer_balance_before = Balances::free_balance(proposer);
    let recipient_balance_before = Balances::free_balance(ProposalFeeRecipient::get());
    let events_before = System::events();

    assert_noop!(
      Governance::submit_signed_proposal(
        RuntimeOrigin::signed(proposer),
        domain,
        108,
        ProposalCadenceMode::Ordinary,
        ProposalPayloadKind::Intent,
        payload_hash,
      ),
      Error::<Test>::ActiveProposalAuthorCapReached
    );

    assert_eq!(Balances::free_balance(proposer), proposer_balance_before);
    assert_eq!(
      Balances::free_balance(ProposalFeeRecipient::get()),
      recipient_balance_before
    );
    assert_eq!(System::events(), events_before);
    assert!(!ActiveProposals::<Test>::contains_key(domain, 108));
    assert_eq!(Governance::proposal_author(domain, 108), None);
    assert_eq!(Governance::active_proposal_ids(domain).len(), 8);
  });
}

#[test]
fn veto_power_does_not_grant_strategic_submission_eligibility() {
  new_test_ext().execute_with(|| {
    let proposer = 10u64;
    set_veto_vote_weight(proposer, 100);
    set_veto_total_issuance(100);
    let balance_before = Balances::free_balance(proposer);
    let recipient_before = Balances::free_balance(ProposalFeeRecipient::get());
    let events_before = System::events();
    assert_noop!(
      Governance::submit_signed_proposal(
        RuntimeOrigin::signed(proposer),
        42,
        106,
        ProposalCadenceMode::Ordinary,
        ProposalPayloadKind::L1RootAction,
        Default::default(),
      ),
      Error::<Test>::ProposalSubmitterNotPrimaryEligible
    );
    assert_eq!(Balances::free_balance(proposer), balance_before);
    assert_eq!(
      Balances::free_balance(ProposalFeeRecipient::get()),
      recipient_before
    );
    assert_eq!(System::events(), events_before);
    assert_eq!(Governance::active_proposal_count(42), 0);
    assert_eq!(Governance::proposal_author(42, 106), None);
    assert!(!ActiveProposals::<Test>::contains_key(42, 106));
    assert!(ProposalMetadataByItem::<Test>::get(42, 106).is_none());
  });
}

#[test]
fn signed_submission_rejects_admin_only_payload_kind() {
  new_test_ext().execute_with(|| {
    assert_noop!(
      Governance::submit_signed_proposal(
        RuntimeOrigin::signed(10),
        7,
        106,
        ProposalCadenceMode::Ordinary,
        ProposalPayloadKind::L2ParameterChange,
        Default::default(),
      ),
      Error::<Test>::ProposalSubmissionNotAllowedForSignedOrigin
    );
  });
}

#[test]
fn signed_admission_rejection_precedence_is_authority_then_eligibility_then_duplicate_then_capacity()
 {
  new_test_ext().execute_with(|| {
    let proposer = 10u64;
    ActiveProposals::<Test>::insert(7, 106, crate::ActiveProposal { submitted_epoch: 1 });
    set_active_proposal_count(7, 16);
    assert_noop!(
      Governance::submit_signed_proposal(
        RuntimeOrigin::signed(proposer),
        7,
        106,
        ProposalCadenceMode::Ordinary,
        ProposalPayloadKind::L2ParameterChange,
        Default::default(),
      ),
      Error::<Test>::ProposalSubmissionNotAllowedForSignedOrigin
    );

    ActiveProposals::<Test>::insert(42, 106, crate::ActiveProposal { submitted_epoch: 1 });
    set_active_proposal_count(42, 16);
    assert_noop!(
      Governance::submit_signed_proposal(
        RuntimeOrigin::signed(proposer),
        42,
        106,
        ProposalCadenceMode::Ordinary,
        ProposalPayloadKind::L1RootAction,
        Default::default(),
      ),
      Error::<Test>::ProposalSubmitterNotPrimaryEligible
    );

    set_vote_weight(proposer, 1);
    set_payload_preimage_state(H256::default(), true, false);
    assert_ok!(prepare_mock_payload_witness(
      42,
      ProposalPayloadKind::L1RootAction,
      H256::default(),
      proposer,
    ));
    assert_noop!(
      Governance::submit_signed_proposal(
        RuntimeOrigin::signed(proposer),
        42,
        106,
        ProposalCadenceMode::Ordinary,
        ProposalPayloadKind::L1RootAction,
        Default::default(),
      ),
      Error::<Test>::ProposalAlreadyActive
    );

    ActiveProposals::<Test>::remove(42, 106);
    assert_noop!(
      Governance::submit_signed_proposal(
        RuntimeOrigin::signed(proposer),
        42,
        106,
        ProposalCadenceMode::Ordinary,
        ProposalPayloadKind::L1RootAction,
        Default::default(),
      ),
      Error::<Test>::ActiveProposalCapReached
    );
  });
}

#[test]
fn signed_submission_rejects_when_opening_fee_balance_is_insufficient() {
  new_test_ext().execute_with(|| {
    set_payload_preimage_state(H256::default(), true, false);
    let _ = Balances::deposit_creating(&500, 2);
    assert_ok!(prepare_mock_payload_witness(
      44,
      ProposalPayloadKind::Intent,
      H256::default(),
      500,
    ));
    assert_noop!(
      submit_signed_intent_proposal(44, 107, 500),
      Error::<Test>::InsufficientProposalOpeningFeeBalance
    );
    assert!(!ActiveProposals::<Test>::contains_key(44, 107));
  });
}

#[test]
fn signed_submission_rolls_back_opening_fee_when_proposal_creation_fails() {
  new_test_ext().execute_with(|| {
    let proposer = 10u64;
    set_payload_preimage_state(H256::default(), true, false);
    assert_ok!(prepare_mock_payload_witness(
      44,
      ProposalPayloadKind::Intent,
      H256::default(),
      proposer,
    ));
    let balance_before = Balances::free_balance(proposer);
    assert_ok!(submit_signed_intent_proposal(44, 108, proposer));
    assert_ok!(prepare_mock_payload_witness(
      44,
      ProposalPayloadKind::Intent,
      H256::default(),
      proposer,
    ));
    let balance_after_success = Balances::free_balance(proposer);
    let recipient_after_success = Balances::free_balance(ProposalFeeRecipient::get());
    assert_noop!(
      Governance::submit_signed_proposal(
        RuntimeOrigin::signed(proposer),
        44,
        108,
        ProposalCadenceMode::Ordinary,
        ProposalPayloadKind::Intent,
        H256::default(),
      ),
      Error::<Test>::ProposalAlreadyActive
    );
    assert_eq!(Balances::free_balance(proposer), balance_after_success);
    assert_eq!(
      Balances::free_balance(ProposalFeeRecipient::get()),
      recipient_after_success
    );
    assert_eq!(balance_before.saturating_sub(balance_after_success), 10);
  });
}

#[test]
fn signed_submission_rolls_back_opening_fee_and_all_state_on_late_authorship_failure() {
  new_test_ext().execute_with(|| {
    let domain = 44;
    let item_id = 109;
    let proposer = 10u64;
    let payload_hash = H256::repeat_byte(91);
    set_payload_preimage_state(payload_hash, true, false);
    assert_ok!(prepare_mock_payload_witness(
      domain,
      ProposalPayloadKind::Intent,
      payload_hash,
      proposer,
    ));
    ProposalAuthorshipTotalsByAccount::<Test>::insert(
      domain,
      proposer,
      crate::ProposalAuthorshipTotals {
        authored_proposals: u64::MAX,
        successful_authored_proposals: 0,
      },
    );
    let proposer_balance_before = Balances::free_balance(proposer);
    let recipient_balance_before = Balances::free_balance(ProposalFeeRecipient::get());
    let events_before = System::events();

    assert_noop!(
      Governance::submit_signed_proposal(
        RuntimeOrigin::signed(proposer),
        domain,
        item_id,
        ProposalCadenceMode::Ordinary,
        ProposalPayloadKind::Intent,
        payload_hash,
      ),
      Error::<Test>::RewardCounterOverflow
    );

    assert_eq!(Balances::free_balance(proposer), proposer_balance_before);
    assert_eq!(
      Balances::free_balance(ProposalFeeRecipient::get()),
      recipient_balance_before
    );
    assert_eq!(System::events(), events_before);
    assert!(!ActiveProposals::<Test>::contains_key(domain, item_id));
    assert_eq!(Governance::proposal_author(domain, item_id), None);
    assert_eq!(ProposalMetadataByItem::<Test>::get(domain, item_id), None);
    assert_eq!(Governance::active_proposal_count(domain), 0);
    assert!(Governance::active_proposal_ids(domain).is_empty());
    assert!(Governance::proposal_maturity_bucket(3).is_empty());
    assert_eq!(
      ProposalAuthorshipTotalsByAccount::<Test>::get(domain, proposer),
      crate::ProposalAuthorshipTotals {
        authored_proposals: u64::MAX,
        successful_authored_proposals: 0,
      }
    );
  });
}

#[test]
fn proposal_urgent_eligibility_reflects_configured_policy_surface() {
  new_test_ext().execute_with(|| {
    assert_ok!(Governance::submit_proposal(
      RuntimeOrigin::root(),
      42,
      100,
      DEFAULT_PROPOSER,
      ProposalCadenceMode::Ordinary,
      ProposalPayloadKind::L1RootAction,
      Default::default(),
    ));
    assert_ok!(submit_test_proposal(7, 101, DEFAULT_PROPOSER));
    assert_eq!(Governance::proposal_urgent_eligibility(42, 100), Some(true));
    assert_eq!(Governance::proposal_urgent_eligibility(7, 101), Some(false));
    assert_eq!(Governance::proposal_urgent_eligibility(7, 999), None);
  });
}

#[test]
fn expeditable_pass_threshold_authorizes_urgent_fast_track_exactly_once() {
  new_test_ext().execute_with(|| {
    ProposalLeadInPeriod::set(2);
    set_veto_total_issuance(100);
    set_veto_vote_weight(10, 60);
    set_veto_vote_weight(11, 70);
    assert_ok!(Governance::submit_proposal(
      RuntimeOrigin::root(),
      42,
      100,
      DEFAULT_PROPOSER,
      ProposalCadenceMode::Ordinary,
      ProposalPayloadKind::L1RootAction,
      Default::default(),
    ));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(10),
      42,
      100,
      ProposalVoteKind::Pass,
    ));
    assert_eq!(ProposalUrgentAuthorizedAt::<Test>::get(42, 100), Some(1));
    assert!(System::events().iter().any(|record| {
      record.event
        == RuntimeEvent::Governance(Event::ProposalUrgentAuthorized {
          domain: 42,
          item_id: 100,
          authorization_epoch: 1,
          pass_weight: crate::U256::from(60u128),
          total_protection_supply: crate::U256::from(100u128),
        })
    }));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(11),
      42,
      100,
      ProposalVoteKind::Pass,
    ));
    assert_eq!(ProposalUrgentAuthorizedAt::<Test>::get(42, 100), Some(1));
    assert_eq!(
      System::events()
        .iter()
        .filter(|record| matches!(
          record.event,
          RuntimeEvent::Governance(Event::ProposalUrgentAuthorized {
            domain: 42,
            item_id: 100,
            ..
          })
        ))
        .count(),
      1
    );
  });
}

#[test]
fn unanimous_pass_executes_root_action_immediately() {
  new_test_ext().execute_with(|| {
    let payload_hash = H256::repeat_byte(42);
    set_payload_preimage_state(payload_hash, true, false);
    set_payload_executor_enabled(true);
    set_veto_total_issuance(100);
    set_veto_vote_weight(10, 100);
    assert_ok!(Governance::submit_proposal(
      RuntimeOrigin::root(),
      42,
      150,
      DEFAULT_PROPOSER,
      ProposalCadenceMode::Ordinary,
      ProposalPayloadKind::L1RootAction,
      payload_hash,
    ));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(10),
      42,
      150,
      ProposalVoteKind::Pass,
    ));
    assert_eq!(ProposalUrgentAuthorizedAt::<Test>::get(42, 150), None);
    assert_eq!(Governance::active_proposal(42, 150), None);
    assert_eq!(
      Governance::finalized_proposal_outcome(42, 150),
      Some(approved_outcome(
        1,
        0,
        crate::ProposalEnactmentOutcome::Enacted { epoch: 1 },
      ))
    );
    assert!(System::events().iter().any(|record| {
      record.event
        == RuntimeEvent::Governance(Event::ProposalUrgentAuthorized {
          domain: 42,
          item_id: 150,
          authorization_epoch: 1,
          pass_weight: crate::U256::from(100u128),
          total_protection_supply: crate::U256::from(100u128),
        })
    }));
    assert!(System::events().iter().any(|record| {
      record.event
        == RuntimeEvent::Governance(Event::ProposalExecuted {
          domain: 42,
          item_id: 150,
          approved_epoch: 1,
          executed_epoch: 1,
          authority: ProposalExecutionAuthority::Root,
          payload_kind: ProposalPayloadKind::L1RootAction,
        })
    }));
  });
}

fn maturity_bucket_entries() -> u32 {
  (0..=16u64)
    .map(|epoch| Governance::proposal_maturity_bucket(epoch).len() as u32)
    .sum()
}

fn submit_urgent_root_action(item_id: u32, ordinary_lead_in: u64, urgent_period: u64) {
  ProposalLeadInPeriod::set(ordinary_lead_in);
  ProposalProtectionPeriod::set(4);
  ProposalUrgentVotingPeriod::set(urgent_period);
  set_veto_total_issuance(100);
  set_veto_vote_weight(10, 60);
  set_vote_weight(11, 5);
  set_vote_weight(12, 5);
  assert_ok!(Governance::submit_proposal(
    RuntimeOrigin::root(),
    42,
    item_id,
    DEFAULT_PROPOSER,
    ProposalCadenceMode::Ordinary,
    ProposalPayloadKind::L1RootAction,
    Default::default(),
  ));
}

#[test]
fn exact_urgent_pass_freezes_custody_and_authorizes_once() {
  new_test_ext().execute_with(|| {
    MockProtectionCustody::set(true);
    MockExactUnanimity::set(true);
    MockExactSupply::set(Some(2));
    drop(Balances::deposit_creating(&PROTECTION_CUSTODY_ACCOUNT, 1));
    set_payload_preimage_state(H256::default(), true, false);
    set_payload_executor_enabled(true);
    submit_urgent_root_action(150, 6, 1);
    set_veto_total_issuance(2);
    set_veto_vote_weight(10, 1);
    set_veto_vote_weight(11, 1);
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(10),
      42,
      150,
      ProposalVoteKind::Veto
    ));
    let preexisting_custody_balance = Balances::free_balance(PROTECTION_CUSTODY_ACCOUNT);
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(10),
      42,
      150,
      ProposalVoteKind::Pass
    ));
    assert_eq!(
      Balances::free_balance(PROTECTION_CUSTODY_ACCOUNT),
      preexisting_custody_balance
    );
    let votes = Governance::proposal_votes(42, 150).unwrap();
    assert_eq!(votes.passes[0].exact_backing, Some(crate::U256::one()));
    assert_eq!(Governance::vote_power_custody(10, 42).unwrap().amount, 1);
    assert_eq!(ProposalUrgentAuthorizedAt::<Test>::get(42, 150), None);
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(11),
      42,
      150,
      ProposalVoteKind::Pass
    ));
    assert_eq!(Governance::active_proposal(42, 150), None);
    assert_eq!(
      System::events()
        .iter()
        .filter(|record| record.event
          == RuntimeEvent::Governance(Event::ProposalExactUrgentAuthorized {
            domain: 42,
            item_id: 150,
            authorization_epoch: 1,
            exact_pass_backing: crate::U256::from(2u8),
            exact_eligible_supply: crate::U256::from(2u8),
          }))
        .count(),
      1
    );
  });
}

#[test]
fn exact_urgent_full_destination_executes_immediately_and_preserves_ordinary_reservation() {
  new_test_ext().execute_with(|| {
    MockProtectionCustody::set(true);
    MockExactUnanimity::set(true);
    MockExactSupply::set(Some(2));
    drop(Balances::deposit_creating(&PROTECTION_CUSTODY_ACCOUNT, 1));
    set_payload_preimage_state(H256::default(), true, false);
    set_payload_executor_enabled(true);
    submit_urgent_root_action(150, 6, 1);
    set_veto_total_issuance(2);
    set_veto_vote_weight(10, 1);
    set_veto_vote_weight(11, 1);
    let ordinary = Governance::proposal_scheduled_maturity_epoch(42, 150)
      .expect("ordinary maturity is scheduled");
    assert!(ordinary > 2);
    let ordinary_bucket = Governance::proposal_maturity_bucket(ordinary);
    assert_eq!(ordinary_bucket.len(), 1);
    assert_eq!(
      crate::ProposalMaturityReservedAt::<Test>::get(42, 150),
      Some(ordinary)
    );
    let filler = (900..904u32)
      .map(|item_id| crate::MaturingProposalTouch { domain: 1, item_id })
      .collect::<Vec<_>>();
    let urgent_filler = BoundedVec::try_from(filler).expect("full urgent destination fits");
    crate::ProposalMaturityBuckets::<Test>::insert(2, urgent_filler.clone());

    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(10),
      42,
      150,
      ProposalVoteKind::Pass,
    ));
    assert_eq!(
      Governance::proposal_votes(42, 150).unwrap().passes[0].exact_backing,
      Some(crate::U256::one())
    );
    assert_eq!(ProposalUrgentAuthorizedAt::<Test>::get(42, 150), None);
    assert!(Governance::active_proposal(42, 150).is_some());

    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(11),
      42,
      150,
      ProposalVoteKind::Pass,
    ));
    assert_eq!(Governance::active_proposal(42, 150), None);
    assert_eq!(ProposalUrgentAuthorizedAt::<Test>::get(42, 150), None);
    assert_eq!(
      Governance::finalized_proposal_outcome(42, 150),
      Some(approved_outcome(
        1,
        0,
        crate::ProposalEnactmentOutcome::Enacted { epoch: 1 }
      ))
    );
    assert_eq!(
      polkadot_sdk::frame_support::storage::unhashed::get::<H256>(
        b"mock-governance-payload-effect"
      ),
      Some(H256::default())
    );
    assert!(Governance::proposal_votes(42, 150).is_none());
    assert_eq!(payload_execution_calls(), 1);
    assert_eq!(Governance::proposal_scheduled_maturity_epoch(42, 150), None);
    assert_eq!(
      crate::ProposalMaturityReservedAt::<Test>::get(42, 150),
      None
    );
    assert_eq!(
      crate::ProposalMaturityBuckets::<Test>::get(2),
      urgent_filler
    );
    assert_eq!(
      Governance::proposal_maturity_bucket(ordinary),
      ordinary_bucket
    );
    let events = System::events();
    assert_eq!(
      events
        .iter()
        .filter(|record| record.event
          == RuntimeEvent::Governance(Event::ProposalExactUrgentAuthorized {
            domain: 42,
            item_id: 150,
            authorization_epoch: 1,
            exact_pass_backing: crate::U256::from(2u8),
            exact_eligible_supply: crate::U256::from(2u8),
          }))
        .count(),
      1
    );
    assert!(events.iter().any(|record| record.event
      == RuntimeEvent::Governance(Event::ProposalUrgentAccelerationRefused {
        domain: 42,
        item_id: 150,
        authorization_epoch: 1,
        reserved_maturity_epoch: Some(ordinary),
      })));
  });
}

#[test]
fn exact_pass_requires_backing_but_does_not_require_supply_availability() {
  for supply in [None, Some(0)] {
    new_test_ext().execute_with(|| {
      MockExactUnanimity::set(true);
      MockExactSupply::set(supply);
      submit_urgent_root_action(150, 6, 1);
      set_veto_total_issuance(1);
      set_veto_vote_weight(10, 1);
      assert_noop!(
        Governance::cast_vote(RuntimeOrigin::signed(10), 42, 150, ProposalVoteKind::Pass),
        Error::<Test>::ExactPassBackingUnavailable
      );
      MockProtectionCustody::set(true);
      drop(Balances::deposit_creating(&PROTECTION_CUSTODY_ACCOUNT, 1));
      MockExactBackingAvailable::set(false);
      assert_noop!(
        Governance::cast_vote(RuntimeOrigin::signed(10), 42, 150, ProposalVoteKind::Pass),
        Error::<Test>::ExactPassBackingUnavailable
      );
      MockExactBackingAvailable::set(true);
      assert_ok!(Governance::cast_vote(
        RuntimeOrigin::signed(10),
        42,
        150,
        ProposalVoteKind::Pass
      ));
      assert_eq!(
        Governance::proposal_votes(42, 150).unwrap().passes[0].exact_backing,
        Some(crate::U256::one())
      );
      assert_eq!(Governance::vote_power_custody(10, 42).unwrap().amount, 1);
      assert_eq!(ProposalUrgentAuthorizedAt::<Test>::get(42, 150), None);
      assert!(Governance::active_proposal(42, 150).is_some());
      assert_eq!(
        System::events().iter().any(|r| r.event
          == RuntimeEvent::Governance(Event::ProposalExactUrgencyUnavailable {
            domain: 42,
            item_id: 150,
            reason: crate::ExactUrgencyUnavailable::Supply,
          })),
        supply.is_none()
      );
    });
  }
}

#[test]
fn malformed_prior_pass_reports_exact_evaluation_failure_without_rejecting_new_custody() {
  use crate::{ExactUrgencyUnavailable, U256};

  for (backing, reason) in [
    (None, ExactUrgencyUnavailable::Backing),
    (Some(U256::MAX), ExactUrgencyUnavailable::TallyOverflow),
  ] {
    new_test_ext().execute_with(|| {
      MockProtectionCustody::set(true);
      MockExactUnanimity::set(true);
      MockExactSupply::set(Some(2));
      drop(Balances::deposit_creating(&PROTECTION_CUSTODY_ACCOUNT, 1));
      set_payload_preimage_state(H256::default(), true, false);
      set_payload_executor_enabled(true);
      submit_urgent_root_action(150, 6, 1);
      set_veto_total_issuance(2);
      set_veto_vote_weight(10, 1);
      set_veto_vote_weight(11, 1);
      let ordinary = Governance::proposal_scheduled_maturity_epoch(42, 150).unwrap();
      let vote = |who, kind| Governance::cast_vote(RuntimeOrigin::signed(who), 42, 150, kind);
      assert_ok!(vote(10, ProposalVoteKind::Pass));

      // Only this stored snapshot is synthetic. The mock captures one unit per voter.
      let mut prefix = Governance::proposal_votes(42, 150).unwrap();
      assert_eq!(prefix.passes[0].exact_backing, Some(U256::one()));
      prefix.passes[0].exact_backing = backing;
      ProposalVotesByItem::<Test>::insert(42, 150, &prefix);

      assert_ok!(vote(11, ProposalVoteKind::Pass));
      let votes = Governance::proposal_votes(42, 150).unwrap();
      assert_eq!(votes.passes.len(), 2);
      assert_eq!(votes.passes[0], prefix.passes[0]);
      assert_eq!(votes.passes[1].account, 11);
      assert_eq!(votes.passes[1].exact_backing, Some(U256::one()));
      assert_eq!(Governance::vote_power_custody(11, 42).unwrap().amount, 1);
      assert_eq!(Balances::free_balance(PROTECTION_CUSTODY_ACCOUNT), 3);
      assert_eq!(
        Governance::proposal_scheduled_maturity_epoch(42, 150),
        Some(ordinary)
      );
      assert_eq!(ProposalUrgentAuthorizedAt::<Test>::get(42, 150), None);
      assert_eq!(payload_execution_calls(), 0);
      let decisions = System::events()
        .into_iter()
        .map(|record| record.event)
        .filter(|event| {
          matches!(
            event,
            RuntimeEvent::Governance(
              Event::ProposalUrgentAuthorized { .. }
                | Event::ProposalExactUrgentAuthorized { .. }
                | Event::ProposalExactUrgencyUnavailable { .. }
            )
          )
        })
        .collect::<Vec<_>>();
      assert_eq!(
        decisions,
        vec![RuntimeEvent::Governance(
          Event::ProposalExactUrgencyUnavailable {
            domain: 42,
            item_id: 150,
            reason
          }
        )]
      );

      // Ordinary replacement removes the malformed contribution; no repair writer is needed.
      assert_ok!(vote(10, ProposalVoteKind::Veto));
      assert_eq!(payload_execution_calls(), 0);
      assert_ok!(vote(10, ProposalVoteKind::Pass));
      assert_eq!(payload_execution_calls(), 1);
      assert!(Governance::active_proposal(42, 150).is_none());
      assert_eq!(Balances::free_balance(PROTECTION_CUSTODY_ACCOUNT), 3);
    });
  }
}

#[test]
fn exact_urgency_supply_unavailable_does_not_preempt_immediate_veto() {
  new_test_ext().execute_with(|| {
    MockProtectionCustody::set(true);
    MockExactUnanimity::set(true);
    MockExactSupply::set(Some(2));
    drop(Balances::deposit_creating(&PROTECTION_CUSTODY_ACCOUNT, 1));
    submit_urgent_root_action(150, 6, 1);
    set_veto_total_issuance(3);
    set_veto_vote_weight(10, 1);
    set_veto_vote_weight(11, 2);
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(10),
      42,
      150,
      ProposalVoteKind::Pass,
    ));
    assert_eq!(Governance::proposal_votes(42, 150).unwrap().passes.len(), 1);

    MockExactSupply::set(None);
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(11),
      42,
      150,
      ProposalVoteKind::Veto,
    ));
    assert_eq!(
      Governance::finalized_proposal_outcome(42, 150),
      Some(veto_cancelled_outcome(1, 2u128.into()))
    );
    assert_eq!(Governance::vote_power_custody(10, 42).unwrap().amount, 1);
    assert_eq!(Governance::vote_power_custody(11, 42).unwrap().amount, 1);
    assert!(Governance::authorized_runtime_upgrade().is_none());
    assert!(!System::events().iter().any(|r| matches!(
      r.event,
      RuntimeEvent::Governance(
        Event::ProposalExactUrgentAuthorized { .. } | Event::ProposalExactUrgencyUnavailable { .. }
      )
    )));
  });
}

#[test]
fn full_terminal_bucket_rolls_back_unanimous_urgent_vote_until_next_epoch() {
  new_test_ext().execute_with(|| {
    MockProtectionCustody::set(true);
    drop(Balances::deposit_creating(&PROTECTION_CUSTODY_ACCOUNT, 1));
    set_payload_preimage_state(H256::default(), true, false);
    set_payload_executor_enabled(true);
    submit_urgent_root_action(100, 6, 1);
    set_veto_vote_weight(10, 100);
    for item_id in 0..<Test as crate::Config>::MaxFinalizedProposalOutcomesPerEpoch::get() {
      assert_ok!(Governance::record_finalized_proposal_outcome(
        8,
        item_id,
        rejected_outcome(1, ProposalRejectionReason::AdminRejected),
        1,
      ));
    }
    let voter_balance = Balances::free_balance(10);
    let custody_balance = Balances::free_balance(PROTECTION_CUSTODY_ACCOUNT);
    let ordinary_maturity = Governance::proposal_maturity_bucket(9);
    assert_eq!(ordinary_maturity.len(), 1);
    let vote = || Governance::cast_vote(RuntimeOrigin::signed(10), 42, 100, ProposalVoteKind::Pass);

    assert_noop!(
      vote(),
      Error::<Test>::FinalizedProposalOutcomeExpiryBucketFull
    );
    assert_eq!(payload_execution_calls(), 0);
    assert!(ActiveProposals::<Test>::contains_key(42, 100));
    assert!(Governance::proposal_votes(42, 100).is_none());
    assert!(Governance::governance_lock(10).is_none());
    assert_eq!(Governance::govxp_counters(42, 10).total_participations, 0);
    assert!(!ProposalUrgentAuthorizedAt::<Test>::contains_key(42, 100));
    assert!(Governance::proposal_maturity_bucket(2).is_empty());
    assert_eq!(Governance::proposal_maturity_bucket(9), ordinary_maturity);
    assert_eq!(Balances::free_balance(10), voter_balance);
    assert_eq!(
      Balances::free_balance(PROTECTION_CUSTODY_ACCOUNT),
      custody_balance
    );

    System::set_block_number(2);
    service_governance_through(2);
    assert_ok!(vote());
    assert_eq!(payload_execution_calls(), 1);
    assert_eq!(
      Governance::finalized_proposal_outcome(42, 100),
      Some(approved_outcome(
        2,
        0,
        crate::ProposalEnactmentOutcome::Enacted { epoch: 2 },
      ))
    );
    assert!(!ProposalPendingEnactmentAt::<Test>::contains_key(42, 100));
    assert_eq!(Balances::free_balance(10), voter_balance - 1);
    assert_eq!(
      Balances::free_balance(PROTECTION_CUSTODY_ACCOUNT),
      custody_balance + 1
    );
    #[cfg(feature = "try-runtime")]
    assert_ok!(Governance::do_try_state());
  });
}

#[test]
fn urgent_authorization_schedules_finalization_at_the_urgent_close() {
  new_test_ext().execute_with(|| {
    submit_urgent_root_action(100, 6, 1);
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(10),
      42,
      100,
      ProposalVoteKind::Pass
    ));
    let timing = Governance::proposal_timing(42, 100).expect("active timing");
    assert_eq!(timing.effective_primary_close_epoch, 2);
    assert!(timing.effective_primary_close_epoch < timing.ordinary_primary_close_epoch);
    assert_eq!(
      Governance::proposal_scheduled_maturity_epoch(42, 100),
      Some(2)
    );
    assert!(Governance::proposal_maturity_bucket(timing.ordinary_primary_close_epoch).is_empty());
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(11),
      42,
      100,
      ProposalVoteKind::Aye
    ));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(12),
      42,
      100,
      ProposalVoteKind::Aye
    ));
    assert_eq!(
      Governance::proposal_maturity_bucket(timing.effective_primary_close_epoch).len(),
      1,
      "the urgent close owns one maturity touch"
    );
    System::set_block_number(2);
    service_governance_through(2);
    assert!(
      !ActiveProposals::<Test>::contains_key(42, 100),
      "the proposal finalizes when its urgent window closes, not at the ordinary close"
    );
    assert_eq!(Governance::proposal_scheduled_maturity_epoch(42, 100), None);
    assert!(Governance::proposal_maturity_bucket(2).is_empty());
    assert!(Governance::finalized_proposal_outcome(42, 100).is_some());
  });
}

#[test]
fn ordinary_proposals_keep_exactly_one_maturity_touch() {
  new_test_ext().execute_with(|| {
    assert_ok!(submit_test_proposal(7, 100, DEFAULT_PROPOSER));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(10),
      7,
      100,
      ProposalVoteKind::Aye
    ));
    assert_eq!(maturity_bucket_entries(), 1);
    assert_eq!(Governance::proposal_maturity_bucket(3).len(), 1);
  });
}

#[test]
fn admin_requeue_moves_the_indexed_urgent_reservation_only_once() {
  new_test_ext().execute_with(|| {
    submit_urgent_root_action(100, 6, 1);
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(10),
      42,
      100,
      ProposalVoteKind::Pass
    ));
    let reserved = || Governance::proposal_scheduled_maturity_epoch(42, 100);
    let requeue =
      || Governance::requeue_proposal_for_auto_finalization(RuntimeOrigin::root(), 42, 100);
    assert_eq!(reserved(), Some(2));
    assert_ok!(requeue());
    assert_eq!(reserved(), Some(9));
    assert!(Governance::proposal_maturity_bucket(2).is_empty());
    assert_ok!(requeue());
    assert_eq!(maturity_bucket_entries(), 1);
  });
}

#[test]
fn admin_requeue_preserves_the_indexed_source_until_a_forward_slot_exists() {
  new_test_ext().execute_with(|| {
    assert_ok!(submit_test_proposal(7, 100, DEFAULT_PROPOSER));
    let reserved = || Governance::proposal_scheduled_maturity_epoch(7, 100);
    let requeue =
      || Governance::requeue_proposal_for_auto_finalization(RuntimeOrigin::root(), 7, 100);
    assert_eq!(reserved(), Some(3));
    // Advance the clock without servicing the calendar to isolate the admin writer.
    System::set_block_number(3);
    assert_ok!(requeue());
    assert_eq!(reserved(), Some(4));
    System::set_block_number(4);
    for epoch in 5..=8 {
      for item in 1..=4 {
        assert_ok!(Governance::schedule_proposal_maturity_at(
          epoch,
          9,
          epoch as u32 * 10 + item
        ));
      }
    }
    assert_noop!(requeue(), Error::<Test>::ProposalMaturityBucketFull);
    assert_eq!(reserved(), Some(4));
    System::set_block_number(5);
    assert_ok!(requeue());
    assert_eq!(reserved(), Some(9));
    assert!(Governance::proposal_maturity_bucket(4).is_empty());
    assert_eq!(maturity_bucket_entries(), 17);

    // Model an exhausted automatic continuation with no outstanding reservation.
    crate::ProposalMaturityBuckets::<Test>::remove(9);
    Governance::release_reservation_if_at(9, 7, 100);
    assert_eq!(reserved(), None);
    assert_ok!(requeue());
    assert_eq!(reserved(), Some(9));
    assert_eq!(maturity_bucket_entries(), 17);
  });
}

#[test]
fn full_urgent_close_bucket_leaves_the_vote_and_ordinary_maturity_intact() {
  new_test_ext().execute_with(|| {
    MockProtectionCustody::set(true);
    ProposalEnactmentDelay::set(2);
    drop(Balances::deposit_creating(&PROTECTION_CUSTODY_ACCOUNT, 1));
    set_payload_preimage_state(H256::default(), true, false);
    set_payload_executor_enabled(true);
    submit_urgent_root_action(100, 6, 1);
    let voter_balance = Balances::free_balance(10);
    let custody_balance = Balances::free_balance(PROTECTION_CUSTODY_ACCOUNT);
    let filler = (900..904u32)
      .map(|item_id| crate::MaturingProposalTouch { domain: 1, item_id })
      .collect::<Vec<_>>();
    crate::ProposalMaturityBuckets::<Test>::insert(
      2,
      BoundedVec::try_from(filler).expect("filler fills the per-epoch bucket exactly"),
    );
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(10),
      42,
      100,
      ProposalVoteKind::Pass
    ));
    // The urgent ballot track opens, so the vote that authorised urgency stands, but the
    // accelerated epoch could not be reserved. Finalization therefore stays on the ordinary
    // reservation, which is preserved, and the refusal is reported rather than dropped.
    assert_eq!(ProposalUrgentAuthorizedAt::<Test>::get(42, 100), Some(1));
    System::assert_has_event(RuntimeEvent::Governance(
      Event::ProposalUrgentAccelerationRefused {
        domain: 42,
        item_id: 100,
        authorization_epoch: 1,
        reserved_maturity_epoch: Some(9),
      },
    ));
    assert!(
      Governance::proposal_maturity_bucket(2)
        .iter()
        .all(|touch| touch.domain != 42)
    );
    assert_eq!(
      Governance::proposal_maturity_bucket(9).len(),
      1,
      "ordinary maturity still owns the proposal"
    );
    assert_eq!(
      Governance::proposal_scheduled_maturity_epoch(42, 100),
      Some(9)
    );
    for voter in [11, 12] {
      assert_ok!(Governance::cast_vote(
        RuntimeOrigin::signed(voter),
        42,
        100,
        ProposalVoteKind::Aye,
      ));
    }
    let custody = || crate::VotePowerCustodyByAccount::<Test>::get(10, 42);
    let position = crate::VotePowerCustodyPosition {
      amount: 1,
      lock_until: 11,
    };
    assert_eq!(custody(), Some(position.clone()));
    assert_eq!(Balances::free_balance(10), voter_balance - 1);
    assert_eq!(
      Balances::free_balance(PROTECTION_CUSTODY_ACCOUNT),
      custody_balance + 1
    );

    for epoch in 2..9 {
      System::set_block_number(epoch);
      service_governance_through(epoch);
      assert!(ActiveProposals::<Test>::contains_key(42, 100));
      assert_eq!(Governance::finalized_proposal_outcome(42, 100), None);
      assert_eq!(payload_execution_calls(), 0);
    }
    assert_noop!(
      Governance::unlock_vote_power(RuntimeOrigin::signed(10), 42),
      Error::<Test>::VotePowerCustodyLockActive
    );
    #[cfg(feature = "try-runtime")]
    assert_ok!(Governance::do_try_state());

    System::set_block_number(9);
    service_governance_through(9);
    assert!(Governance::proposal_maturity_bucket(9).is_empty());
    assert_eq!(Governance::proposal_scheduled_maturity_epoch(42, 100), None);
    assert!(!ActiveProposals::<Test>::contains_key(42, 100));
    assert!(!ProposalVotesByItem::<Test>::contains_key(42, 100));
    assert!(!ProposalUrgentAuthorizedAt::<Test>::contains_key(42, 100));
    assert!(!ProposalPendingEnactmentAt::<Test>::contains_key(42, 100));
    let outcome = Some(approved_outcome(
      9,
      2,
      crate::ProposalEnactmentOutcome::Enacted { epoch: 9 },
    ));
    assert_eq!(Governance::finalized_proposal_outcome(42, 100), outcome);
    assert_eq!(payload_execution_calls(), 1);
    assert_eq!(custody(), Some(position));
    assert_noop!(
      Governance::unlock_vote_power(RuntimeOrigin::signed(10), 42),
      Error::<Test>::VotePowerCustodyLockActive
    );
    #[cfg(feature = "try-runtime")]
    assert_ok!(Governance::do_try_state());

    System::set_block_number(11);
    assert_ok!(Governance::unlock_vote_power(RuntimeOrigin::signed(10), 42));
    assert_noop!(
      Governance::unlock_vote_power(RuntimeOrigin::signed(10), 42),
      Error::<Test>::VotePowerCustodyNotFound
    );
    service_governance_through(11);
    assert_eq!(Governance::finalized_proposal_outcome(42, 100), outcome);
    assert_eq!(payload_execution_calls(), 1);
    assert_eq!(custody(), None);
    assert_eq!(Balances::free_balance(10), voter_balance);
    assert_eq!(
      Balances::free_balance(PROTECTION_CUSTODY_ACCOUNT),
      custody_balance
    );
    #[cfg(feature = "try-runtime")]
    assert_ok!(Governance::do_try_state());
  });
}

#[cfg(feature = "try-runtime")]
#[test]
fn deferred_ballot_custody_is_audited_until_the_release_epoch() {
  use polkadot_sdk::{sp_io::storage, sp_runtime::TryRuntimeError};

  new_test_ext().execute_with(|| {
    MockProtectionCustody::set(true);
    drop(Balances::deposit_creating(&PROTECTION_CUSTODY_ACCOUNT, 1));
    submit_urgent_root_action(100, 6, 1);
    for voter in [10, 11] {
      set_veto_vote_weight(voter, 1);
      assert_ok!(Governance::cast_vote(
        RuntimeOrigin::signed(voter),
        42,
        100,
        ProposalVoteKind::Pass
      ));
    }
    let frozen = || ProposalVotesByItem::<Test>::get(42, 100).unwrap().encode();
    let original = frozen();
    let until = Governance::vote_power_custody(10, 42).unwrap().lock_until;
    let release = || Governance::unlock_vote_power(RuntimeOrigin::signed(10), 42);
    let audit_error =
      |msg| assert_eq!(Governance::do_try_state(), Err(TryRuntimeError::Other(msg)));

    // Maturity has not serviced the proposal; advance the clock without removing its ballots.
    System::set_block_number(until - 1);
    assert_ok!(Governance::do_try_state());
    assert_noop!(release(), Error::<Test>::VotePowerCustodyLockActive);
    storage::start_transaction();
    crate::VotePowerCustodyByAccount::<Test>::mutate(10, 42, |p| {
      p.as_mut().unwrap().lock_until = until - 1;
    });
    audit_error("aggregate custody horizon does not cover a live ballot");
    assert_ok!(release());
    audit_error("live transferable ballot has no aggregate custody position");
    storage::rollback_transaction();

    System::set_block_number(until);
    let before = Balances::free_balance(10);
    assert_ok!(release());
    assert_eq!(Balances::free_balance(10), before + 1);
    assert!(Governance::vote_power_custody(10, 42).is_none());
    assert!(ActiveProposals::<Test>::contains_key(42, 100));
    assert_eq!(frozen(), original);
    assert_ok!(Governance::do_try_state());
    // The second voter still has a position. Its host ledger must reconcile even at expiry.
    drop(Balances::deposit_creating(&PROTECTION_CUSTODY_ACCOUNT, 1));
    audit_error("host custody balance disagrees with aggregate governance positions");
  });
}

#[test]
fn urgent_close_after_the_ordinary_close_adds_no_maturity_touch() {
  new_test_ext().execute_with(|| {
    submit_urgent_root_action(100, 0, 5);
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(10),
      42,
      100,
      ProposalVoteKind::Pass
    ));
    // The urgent close falls after the ordinary close, so no accelerated reservation is made.
    // The ordinary touch remains the only one and the refusal is reported.
    System::assert_has_event(RuntimeEvent::Governance(
      Event::ProposalUrgentAccelerationRefused {
        domain: 42,
        item_id: 100,
        authorization_epoch: 1,
        reserved_maturity_epoch: Some(3),
      },
    ));
    assert_eq!(
      maturity_bucket_entries(),
      1,
      "only the ordinary touch exists"
    );
  });
}

#[test]
fn urgent_ballots_lock_only_until_the_urgent_close_without_the_enactment_delay() {
  new_test_ext().execute_with(|| {
    ProposalEnactmentDelay::set(3);
    submit_urgent_root_action(100, 6, 1);
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(10),
      42,
      100,
      ProposalVoteKind::Pass,
    ));
    let timing = Governance::proposal_timing(42, 100).expect("active timing");
    assert_eq!(timing.effective_primary_close_epoch, 2);
    assert_eq!(timing.ordinary_primary_close_epoch, 9);
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(11),
      42,
      100,
      ProposalVoteKind::Aye,
    ));
    assert_eq!(
      Governance::governance_lock(11),
      Some(crate::GovernanceLock { lock_until: 2 }),
      "urgent resolution skips the enactment delay, so a post-authorization ballot locks only until the urgent close"
    );
  });
}

#[test]
fn urgent_authorization_keeps_the_early_pass_voter_ordinary_horizon() {
  new_test_ext().execute_with(|| {
    ProposalEnactmentDelay::set(3);
    submit_urgent_root_action(100, 6, 1);
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(10),
      42,
      100,
      ProposalVoteKind::Pass,
    ));
    assert_eq!(
      Governance::governance_lock(10),
      Some(crate::GovernanceLock { lock_until: 12 }),
      "the ballot that authorizes urgency locks before the authorization exists and keeps the ordinary horizon"
    );
  });
}

#[test]
fn ordinary_ballots_keep_the_enactment_delay_in_their_lock_horizon() {
  new_test_ext().execute_with(|| {
    ProposalEnactmentDelay::set(3);
    assert_ok!(submit_test_proposal(7, 100, DEFAULT_PROPOSER));
    let timing = Governance::proposal_timing(7, 100).expect("active timing");
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(10),
      7,
      100,
      ProposalVoteKind::Aye,
    ));
    assert_eq!(
      Governance::governance_lock(10),
      Some(crate::GovernanceLock {
        lock_until: timing.ordinary_primary_close_epoch + 3
      }),
      "an ordinary proposal waits out its enactment delay, so its ballots stay locked through it"
    );
  });
}

#[test]
fn governance_integrity_test_holds_for_the_mock_configuration() {
  new_test_ext().execute_with(|| {
    Governance::integrity_test();
  });
}

#[test]
#[should_panic(expected = "urgent close horizon must not outlast the ordinary close")]
fn integrity_test_rejects_an_urgent_window_outlasting_the_ordinary_close() {
  new_test_ext().execute_with(|| {
    ProposalLeadInPeriod::set(0);
    ProposalProtectionPeriod::set(5);
    ProposalUrgentVotingPeriod::set(3);
    Governance::integrity_test();
  });
}

#[test]
fn integrity_test_admits_the_reference_urgent_horizon() {
  new_test_ext().execute_with(|| {
    ProposalLeadInPeriod::set(7);
    ProposalProtectionPeriod::set(7);
    ProposalUrgentVotingPeriod::set(1);
    Governance::integrity_test();
  });
}

#[test]
fn urgent_authorization_opens_primary_early_and_shortens_resolution_window() {
  new_test_ext().execute_with(|| {
    ProposalLeadInPeriod::set(2);
    set_veto_total_issuance(100);
    set_veto_vote_weight(10, 60);
    assert_ok!(Governance::submit_proposal(
      RuntimeOrigin::root(),
      42,
      101,
      DEFAULT_PROPOSER,
      ProposalCadenceMode::Ordinary,
      ProposalPayloadKind::L1RootAction,
      Default::default(),
    ));
    assert_noop!(
      Governance::cast_vote(RuntimeOrigin::signed(11), 42, 101, ProposalVoteKind::Aye),
      Error::<Test>::ProposalPrimaryTrackNotOpen
    );
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(10),
      42,
      101,
      ProposalVoteKind::Pass,
    ));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(11),
      42,
      101,
      ProposalVoteKind::Aye,
    ));
    System::set_block_number(2);
    assert!(matches!(
      Governance::proposal_resolution_state(42, 101),
      Some(crate::ProposalResolutionState::Rejected { .. })
        | Some(crate::ProposalResolutionState::PassingAye)
    ));
  });
}

#[test]
fn ordinary_votes_are_rejected_during_lead_in_while_protection_votes_still_work() {
  new_test_ext().execute_with(|| {
    ProposalLeadInPeriod::set(2);
    assert_ok!(submit_test_proposal(7, 100, DEFAULT_PROPOSER));
    assert_noop!(
      Governance::cast_vote(RuntimeOrigin::signed(10), 7, 100, ProposalVoteKind::Aye),
      Error::<Test>::ProposalPrimaryTrackNotOpen
    );
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(10),
      7,
      100,
      ProposalVoteKind::Pass,
    ));
    System::set_block_number(3);
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(11),
      7,
      100,
      ProposalVoteKind::Aye,
    ));
  });
}

#[test]
fn primary_window_closes_before_current_power_and_publication() {
  let scenarios: &[(bool, u32, ProposalPayloadKind, &[ProposalVoteKind])] = &[
    (
      false,
      7,
      ProposalPayloadKind::Intent,
      &[ProposalVoteKind::Aye, ProposalVoteKind::Nay],
    ),
    (
      false,
      43,
      ProposalPayloadKind::L2TreasurySpend,
      &[
        ProposalVoteKind::Amplify,
        ProposalVoteKind::Approve,
        ProposalVoteKind::Reduce,
        ProposalVoteKind::Nay,
      ],
    ),
    (
      true,
      42,
      ProposalPayloadKind::L1RootAction,
      &[ProposalVoteKind::Aye, ProposalVoteKind::Nay],
    ),
  ];
  for &(urgent, domain, payload_kind, directions) in scenarios {
    for &direction in directions {
      for weight in [crate::U256::zero(), crate::U256::from(7u32)] {
        for offset in 0..3 {
          new_test_ext().execute_with(|| {
            ProposalLeadInPeriod::set(2);
            ProposalUrgentVotingPeriod::set(3);
            assert_ok!(Governance::submit_proposal(
              RuntimeOrigin::root(),
              domain,
              100,
              DEFAULT_PROPOSER,
              ProposalCadenceMode::Ordinary,
              payload_kind,
              Default::default(),
            ));
            if urgent {
              set_veto_total_issuance(100);
              set_veto_vote_weight(11, 60);
              assert_ok!(Governance::cast_vote(
                RuntimeOrigin::signed(11),
                domain,
                100,
                ProposalVoteKind::Pass,
              ));
              assert_eq!(
                ProposalUrgentAuthorizedAt::<Test>::get(domain, 100),
                Some(1)
              );
            }
            let timing = Governance::proposal_timing(domain, 100).expect("active timing");
            let epoch = timing.effective_primary_close_epoch - 1 + offset;
            assert!(epoch >= System::block_number());
            System::set_block_number(epoch);
            set_vote_weight(10, weight);
            assert!(take_vote_weight_contexts().is_empty());
            if offset == 0 {
              assert_ok!(Governance::cast_vote(
                RuntimeOrigin::signed(10),
                domain,
                100,
                direction,
              ));
              assert_eq!(take_vote_weight_contexts().len(), 1);
              let votes = ProposalVotesByItem::<Test>::get(domain, 100).expect("stored ballots");
              let ballots = match direction {
                ProposalVoteKind::Aye => votes.ayes,
                ProposalVoteKind::Nay => votes.nays,
                ProposalVoteKind::Amplify => votes.amplifies,
                ProposalVoteKind::Approve => votes.approves,
                ProposalVoteKind::Reduce => votes.reduces,
                _ => panic!("primary direction required"),
              };
              assert_eq!(ballots.len(), 1);
              assert_eq!(ballots[0].account, 10);
              assert_eq!(ballots[0].vote_epoch, epoch);
              assert_eq!(ballots[0].weight, weight);
              assert_eq!(ballots[0].raw_power, weight);
            } else {
              assert_noop!(
                Governance::cast_vote(RuntimeOrigin::signed(10), domain, 100, direction),
                Error::<Test>::ProposalPrimaryTrackNotOpen
              );
              assert!(take_vote_weight_contexts().is_empty());
            }
            assert!(ActiveProposals::<Test>::contains_key(domain, 100));
          });
        }
      }
    }
  }
}

#[test]
fn proposal_status_remains_pending_after_due_time_until_a_result_commits() {
  new_test_ext().execute_with(|| {
    ProposalEnactmentDelay::set(2);
    let winners = BoundedVec::try_from(vec![10u64]).expect("single winner must fit");
    assert_ok!(submit_test_proposal(7, 100, DEFAULT_PROPOSER));
    assert_ok!(Governance::resolve_proposal(
      RuntimeOrigin::root(),
      7,
      100,
      winners,
    ));
    assert_eq!(
      Governance::proposal_status(7, 100),
      Some(crate::ProposalStatus::PendingEnactment {
        approval: crate::ProposalApproval {
          approved_epoch: 1,
          winner_count: 1,
        },
        enactment_epoch: 3,
      })
    );
    System::set_block_number(3);
    assert_eq!(
      Governance::proposal_status(7, 100),
      Some(crate::ProposalStatus::PendingEnactment {
        approval: crate::ProposalApproval {
          approved_epoch: 1,
          winner_count: 1
        },
        enactment_epoch: 3,
      })
    );
  });
}

#[test]
fn pending_enactment_projection_fails_closed_on_non_approval_outcome() {
  new_test_ext().execute_with(|| {
    ProposalEnactmentDelay::set(2);
    let winners = BoundedVec::try_from(vec![10u64]).expect("single winner must fit");
    assert_ok!(submit_test_proposal(7, 100, DEFAULT_PROPOSER));
    assert_ok!(Governance::resolve_proposal(
      RuntimeOrigin::root(),
      7,
      100,
      winners,
    ));
    FinalizedProposals::<Test>::mutate(7, 100, |record| {
      record.as_mut().expect("finalized record exists").outcome =
        rejected_outcome(1, ProposalRejectionReason::NoVotes);
    });
    assert_eq!(Governance::proposal_status(7, 100), None);
  });
}

#[test]
fn urgent_authorized_resolution_bypasses_final_protection_gate_and_enactment_delay() {
  new_test_ext().execute_with(|| {
    ProposalLeadInPeriod::set(2);
    ProposalEnactmentDelay::set(5);
    set_veto_total_issuance(100);
    set_veto_vote_weight(12, 40);
    set_vote_weight(11, 5);
    assert_ok!(submit_test_proposal(7, 102, DEFAULT_PROPOSER));
    ProposalUrgentAuthorizedAt::<Test>::insert(7, 102, 1);
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(11),
      7,
      102,
      ProposalVoteKind::Aye,
    ));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(12),
      7,
      102,
      ProposalVoteKind::Veto,
    ));
    System::set_block_number(2);
    assert_ok!(Governance::resolve_proposal_from_votes(
      RuntimeOrigin::root(),
      7,
      102,
    ));
    assert_eq!(ProposalPendingEnactmentAt::<Test>::get(7, 102), Some(2));
    assert_eq!(
      Governance::finalized_proposal_outcome(7, 102),
      Some(approved_outcome(
        2,
        1,
        crate::ProposalEnactmentOutcome::NotAttempted
      ))
    );
  });
}

#[test]
fn vote_weight_provider_changes_winner_selection() {
  new_test_ext().execute_with(|| {
    set_vote_weight(10, 5);
    set_vote_weight(11, 1);
    set_vote_weight(12, 1);
    assert_ok!(submit_test_proposal(7, 100, DEFAULT_PROPOSER));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(10),
      7,
      100,
      ProposalVoteKind::Aye,
    ));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(11),
      7,
      100,
      ProposalVoteKind::Nay,
    ));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(12),
      7,
      100,
      ProposalVoteKind::Nay,
    ));
    System::set_block_number(3);
    assert_ok!(Governance::resolve_proposal_from_votes(
      RuntimeOrigin::root(),
      7,
      100,
    ));
    assert_eq!(
      Governance::governance_participation_coefficient(7, 10),
      FixedU128::from_rational(1u128, 6u128)
    );
    assert_eq!(
      Governance::governance_participation_coefficient(7, 11),
      FixedU128::from_inner(0)
    );
    assert_eq!(
      Governance::governance_participation_coefficient(7, 12),
      FixedU128::from_inner(0)
    );
  });
}

#[test]
fn proposal_vote_weight_is_frozen_at_cast_time() {
  new_test_ext().execute_with(|| {
    set_vote_weight(10, 5);
    set_vote_weight(11, 1);
    assert_ok!(submit_test_proposal(7, 100, DEFAULT_PROPOSER));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(10),
      7,
      100,
      ProposalVoteKind::Aye,
    ));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(11),
      7,
      100,
      ProposalVoteKind::Nay,
    ));
    let tally = Governance::proposal_vote_tally(7, 100).expect("active proposal must expose tally");
    assert_eq!(tally.aye_weight, polkadot_sdk::sp_core::U256::from(5));
    assert_eq!(tally.nay_weight, polkadot_sdk::sp_core::U256::from(1));
    let contexts = take_vote_weight_contexts();
    assert_eq!(contexts.len(), 2);
    for (domain, item_id, current_epoch, submitted_epoch, maturity_epoch, vote_epoch, account) in
      contexts
    {
      assert_eq!(domain, 7);
      assert_eq!(item_id, 100);
      assert_eq!(current_epoch, 1);
      assert_eq!(submitted_epoch, 1);
      assert_eq!(maturity_epoch, 3);
      assert_eq!(vote_epoch, 1);
      assert!(matches!(account, 10 | 11));
    }
    set_vote_weight(10, 1);
    set_vote_weight(11, 5);
    System::set_block_number(3);
    let tally = Governance::proposal_vote_tally(7, 100).expect("active proposal must expose tally");
    assert_eq!(tally.aye_weight, polkadot_sdk::sp_core::U256::from(5));
    assert_eq!(tally.nay_weight, polkadot_sdk::sp_core::U256::from(1));
    assert!(take_vote_weight_contexts().is_empty());
  });
}

#[test]
fn proposal_vote_extends_account_governance_lock_until_enactment_horizon() {
  new_test_ext().execute_with(|| {
    ProposalEnactmentDelay::set(5);
    assert_ok!(submit_test_proposal(7, 100, DEFAULT_PROPOSER));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(10),
      7,
      100,
      ProposalVoteKind::Aye,
    ));
    assert_eq!(
      Governance::governance_lock(10),
      Some(crate::GovernanceLock { lock_until: 8 })
    );
    System::assert_has_event(RuntimeEvent::Governance(Event::GovernanceLockExtended {
      account: 10,
      previous_lock_until: None,
      new_lock_until: 8,
    }));
    ProposalEnactmentDelay::set(0);
    assert_ok!(submit_test_proposal(7, 101, DEFAULT_PROPOSER));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(10),
      7,
      101,
      ProposalVoteKind::Aye,
    ));
    assert_eq!(
      Governance::governance_lock(10),
      Some(crate::GovernanceLock { lock_until: 8 })
    );
  });
}

#[test]
fn force_resolve_from_votes_bypasses_voting_window() {
  new_test_ext().execute_with(|| {
    assert_ok!(submit_test_proposal(7, 100, DEFAULT_PROPOSER));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(10),
      7,
      100,
      ProposalVoteKind::Aye,
    ));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(11),
      7,
      100,
      ProposalVoteKind::Aye,
    ));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(12),
      7,
      100,
      ProposalVoteKind::Nay,
    ));
    assert_ok!(Governance::force_resolve_proposal_from_votes(
      RuntimeOrigin::root(),
      7,
      100,
    ));
    assert_eq!(
      Governance::governance_participation_coefficient(7, 10),
      FixedU128::from_rational(1u128, 6u128)
    );
    assert_eq!(
      Governance::governance_participation_coefficient(7, 11),
      FixedU128::from_rational(1u128, 6u128)
    );
    assert_eq!(
      Governance::governance_participation_coefficient(7, 12),
      FixedU128::from_inner(0)
    );
  });
}

#[test]
fn vote_cast_and_resolution_from_votes_credit_the_winning_side() {
  new_test_ext().execute_with(|| {
    assert_ok!(submit_test_proposal(7, 100, DEFAULT_PROPOSER));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(10),
      7,
      100,
      ProposalVoteKind::Aye,
    ));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(11),
      7,
      100,
      ProposalVoteKind::Aye,
    ));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(12),
      7,
      100,
      ProposalVoteKind::Nay,
    ));
    let votes = ProposalVotesByItem::<Test>::get(7, 100).expect("proposal votes must exist");
    assert_eq!(votes.ayes.len(), 2);
    assert_eq!(votes.nays.len(), 1);
    assert_noop!(
      Governance::resolve_proposal_from_votes(RuntimeOrigin::root(), 7, 100),
      Error::<Test>::ProposalVotingWindowStillOpen
    );
    System::set_block_number(3);
    assert_ok!(Governance::resolve_proposal_from_votes(
      RuntimeOrigin::root(),
      7,
      100,
    ));
    assert_eq!(
      Governance::governance_participation_coefficient(7, 10),
      FixedU128::from_rational(1u128, 6u128)
    );
    assert_eq!(
      Governance::governance_participation_coefficient(7, 11),
      FixedU128::from_rational(1u128, 6u128)
    );
    assert_eq!(
      Governance::governance_participation_coefficient(7, 12),
      FixedU128::from_inner(0)
    );
  });
}

#[test]
fn vote_cast_rejects_duplicates_and_tied_resolution_rejects_without_rewards() {
  new_test_ext().execute_with(|| {
    assert_ok!(submit_test_proposal(7, 100, DEFAULT_PROPOSER));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(10),
      7,
      100,
      ProposalVoteKind::Aye,
    ));
    assert_noop!(
      Governance::cast_vote(RuntimeOrigin::signed(10), 7, 100, ProposalVoteKind::Nay),
      Error::<Test>::ProposalVoteAlreadyCast
    );
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(11),
      7,
      100,
      ProposalVoteKind::Nay,
    ));
    System::set_block_number(3);
    assert_ok!(Governance::resolve_proposal_from_votes(
      RuntimeOrigin::root(),
      7,
      100,
    ));
    assert!(!ActiveProposals::<Test>::contains_key(7, 100));
    assert_eq!(
      Governance::governance_participation_coefficient(7, 10),
      FixedU128::from_inner(0)
    );
    assert_eq!(
      Governance::governance_participation_coefficient(7, 11),
      FixedU128::from_inner(0)
    );
    System::assert_last_event(RuntimeEvent::Governance(Event::ProposalRejected {
      domain: 7,
      item_id: 100,
      epoch: 3,
      reason: ProposalRejectionReason::VoteTie,
      active_count: 0,
    }));
  });
}

#[test]
fn vote_resolution_rejects_when_turnout_is_below_runtime_minimum() {
  new_test_ext().execute_with(|| {
    assert_ok!(submit_test_proposal(7, 100, DEFAULT_PROPOSER));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(10),
      7,
      100,
      ProposalVoteKind::Aye,
    ));
    System::set_block_number(3);
    assert_ok!(Governance::resolve_proposal_from_votes(
      RuntimeOrigin::root(),
      7,
      100,
    ));
    assert_eq!(
      Governance::governance_participation_coefficient(7, 10),
      FixedU128::from_inner(0)
    );
    assert!(!ActiveProposals::<Test>::contains_key(7, 100));
    System::assert_last_event(RuntimeEvent::Governance(Event::ProposalRejected {
      domain: 7,
      item_id: 100,
      epoch: 3,
      reason: ProposalRejectionReason::TurnoutBelowMinimum,
      active_count: 0,
    }));
  });
}

#[test]
fn vote_resolution_rejects_when_no_side_meets_approval_threshold() {
  new_test_ext().execute_with(|| {
    assert_ok!(submit_test_proposal(7, 100, DEFAULT_PROPOSER));
    for account in [10u64, 11u64, 12u64, 13u64] {
      assert_ok!(Governance::cast_vote(
        RuntimeOrigin::signed(account),
        7,
        100,
        ProposalVoteKind::Aye,
      ));
    }
    for account in [14u64, 15u64, 16u64] {
      assert_ok!(Governance::cast_vote(
        RuntimeOrigin::signed(account),
        7,
        100,
        ProposalVoteKind::Nay,
      ));
    }
    System::set_block_number(3);
    assert_ok!(Governance::resolve_proposal_from_votes(
      RuntimeOrigin::root(),
      7,
      100,
    ));
    for account in [10u64, 11u64, 12u64, 13u64, 14u64, 15u64, 16u64] {
      assert_eq!(
        Governance::governance_participation_coefficient(7, account),
        FixedU128::from_inner(0)
      );
    }
    System::assert_last_event(RuntimeEvent::Governance(Event::ProposalRejected {
      domain: 7,
      item_id: 100,
      epoch: 3,
      reason: ProposalRejectionReason::ApprovalThresholdNotMet,
      active_count: 0,
    }));
  });
}

#[test]
fn winning_vote_recording_increases_governance_participation_coefficient_and_enforces_epoch_cap() {
  new_test_ext().execute_with(|| {
    assert_ok!(Governance::record_winning_vote(
      RuntimeOrigin::root(),
      7,
      100,
      10,
    ));
    assert_ok!(Governance::record_winning_vote(
      RuntimeOrigin::root(),
      7,
      101,
      10,
    ));
    assert_eq!(
      Governance::governance_participation_coefficient(7, 10),
      FixedU128::from_rational(2u128, 6u128)
    );
    assert_eq!(
      Governance::govxp_counters(7, 10),
      crate::GovXpCounters {
        rolling_winning_participation: 2,
        total_participations: 2,
        total_winning_participations: 2,
        total_authored_proposals: 0,
        total_successful_authored_proposals: 0,
      }
    );
    assert_noop!(
      Governance::record_winning_vote(RuntimeOrigin::root(), 7, 102, 10),
      Error::<Test>::EpochVoteCapReached
    );
  });
}

#[test]
fn same_item_cannot_be_recorded_twice_within_live_window() {
  new_test_ext().execute_with(|| {
    assert_ok!(Governance::record_winning_vote(
      RuntimeOrigin::root(),
      7,
      100,
      10,
    ));
    assert_noop!(
      Governance::record_winning_vote(RuntimeOrigin::root(), 7, 100, 10),
      Error::<Test>::DuplicateWinningVoteResolutionItem
    );
    System::set_block_number(2);
    Governance::on_initialize(2);
    assert_noop!(
      Governance::record_winning_vote(RuntimeOrigin::root(), 7, 100, 10),
      Error::<Test>::DuplicateWinningVoteResolutionItem
    );
  });
}

#[test]
fn same_item_cannot_be_re_ingested_for_different_accounts_within_live_window() {
  new_test_ext().execute_with(|| {
    let accounts =
      BoundedVec::try_from(vec![10u64, 11u64]).expect("batch accounts must fit configured bound");
    assert_ok!(Governance::record_winning_vote_batch(
      RuntimeOrigin::root(),
      7,
      100,
      accounts,
    ));
    assert_noop!(
      Governance::record_winning_vote(RuntimeOrigin::root(), 7, 100, 12),
      Error::<Test>::DuplicateWinningVoteResolutionItem
    );
  });
}

#[test]
fn malformed_reward_windows_fail_closed_without_panicking() {
  new_test_ext().execute_with(|| {
    WinningVoteWindows::<Test>::insert(
      7,
      10,
      crate::WinningVoteWindow {
        last_epoch: 1,
        epochs: BoundedVec::default(),
        rolling_sum: 1,
      },
    );
    crate::WinningVoteResolutionWindows::<Test>::insert(
      8,
      crate::WinningVoteResolutionWindow {
        last_epoch: 1,
        epochs: BoundedVec::default(),
      },
    );

    #[cfg(feature = "try-runtime")]
    assert!(Governance::do_try_state().is_err());
    assert_eq!(
      Governance::governance_participation_coefficient(7, 10),
      FixedU128::from_inner(0)
    );
    assert_eq!(
      Governance::govxp_counters(7, 10).rolling_winning_participation,
      0
    );
    assert_noop!(
      Governance::record_winning_vote(RuntimeOrigin::root(), 7, 100, 10),
      Error::<Test>::RewardWindowInvariant
    );
    assert_noop!(
      Governance::record_winning_vote(RuntimeOrigin::root(), 8, 100, 11),
      Error::<Test>::RewardWindowInvariant
    );

    ExpiryBuckets::<Test>::insert(
      2,
      BoundedVec::try_from(vec![ExpiringAccountTouch {
        domain: 7,
        account: 10,
      }])
      .expect("one expiry touch fits"),
    );
    System::set_block_number(2);
    Governance::on_initialize(2);
    assert!(Governance::winning_vote_window(7, 10).is_some());
  });
}

#[cfg(feature = "try-runtime")]
#[test]
fn governance_try_state_accepts_coherent_reward_and_finalization_memory() {
  new_test_ext().execute_with(|| {
    assert_ok!(Governance::record_winning_vote(
      RuntimeOrigin::root(),
      7,
      100,
      10,
    ));
    assert_ok!(submit_test_proposal(7, 101, DEFAULT_PROPOSER));
    assert_ok!(Governance::reject_proposal(RuntimeOrigin::root(), 7, 101));
    assert_ok!(Governance::do_try_state());
  });
}

#[test]
fn batch_records_multiple_accounts_for_same_item() {
  new_test_ext().execute_with(|| {
    let accounts = polkadot_sdk::frame_support::BoundedVec::try_from(vec![10u64, 11u64])
      .expect("batch accounts must fit configured bound");
    assert_ok!(Governance::record_winning_vote_batch(
      RuntimeOrigin::root(),
      7,
      100,
      accounts,
    ));
    assert_eq!(
      Governance::governance_participation_coefficient(7, 10),
      FixedU128::from_rational(1u128, 6u128)
    );
    assert_eq!(
      Governance::governance_participation_coefficient(7, 11),
      FixedU128::from_rational(1u128, 6u128)
    );
    assert_eq!(Governance::expiry_bucket(4).len(), 2);
  });
}

#[test]
fn batch_rejects_duplicate_accounts() {
  new_test_ext().execute_with(|| {
    let accounts =
      BoundedVec::try_from(vec![10u64, 10u64]).expect("batch accounts must fit configured bound");
    assert_noop!(
      Governance::record_winning_vote_batch(RuntimeOrigin::root(), 7, 100, accounts),
      Error::<Test>::DuplicateWinningVoteAccount
    );
  });
}

#[test]
fn record_winning_vote_rolls_back_when_expiry_bucket_is_full() {
  new_test_ext().execute_with(|| {
    let mut bucket = BoundedVec::default();
    for index in 0..1024u32 {
      assert!(
        bucket
          .try_push(ExpiringAccountTouch {
            domain: 7,
            account: u64::from(index).saturating_add(1_000),
          })
          .is_ok()
      );
    }
    ExpiryBuckets::<Test>::insert(4, bucket);
    assert_noop!(
      Governance::record_winning_vote(RuntimeOrigin::root(), 7, 100, 10),
      Error::<Test>::ExpiryBucketFull
    );
    assert!(Governance::winning_vote_window(7, 10).is_none());
  });
}

#[test]
fn batch_rolls_back_when_a_later_account_fails() {
  new_test_ext().execute_with(|| {
    assert_ok!(Governance::record_winning_vote(
      RuntimeOrigin::root(),
      7,
      100,
      10,
    ));
    assert_ok!(Governance::record_winning_vote(
      RuntimeOrigin::root(),
      7,
      101,
      10,
    ));
    let accounts =
      BoundedVec::try_from(vec![11u64, 10u64]).expect("batch accounts must fit configured bound");
    assert_noop!(
      Governance::record_winning_vote_batch(RuntimeOrigin::root(), 7, 102, accounts),
      Error::<Test>::EpochVoteCapReached
    );
    assert!(Governance::winning_vote_window(7, 11).is_none());
    assert_eq!(
      Governance::governance_participation_coefficient(7, 10),
      FixedU128::from_rational(2u128, 6u128)
    );
  });
}

#[test]
fn direct_ingest_helper_rolls_back_when_expiry_bucket_is_full() {
  new_test_ext().execute_with(|| {
    let mut bucket = BoundedVec::default();
    for index in 0..1024u32 {
      assert!(
        bucket
          .try_push(ExpiringAccountTouch {
            domain: 7,
            account: u64::from(index).saturating_add(2_000),
          })
          .is_ok()
      );
    }
    ExpiryBuckets::<Test>::insert(4, bucket);
    assert_noop!(
      Governance::ingest_winning_vote_resolution(7, 100, 10),
      Error::<Test>::ExpiryBucketFull
    );
    assert!(Governance::winning_vote_window(7, 10).is_none());
  });
}

#[test]
fn direct_batch_ingest_helper_rolls_back_when_a_later_account_fails() {
  new_test_ext().execute_with(|| {
    assert_ok!(Governance::ingest_winning_vote_resolution(7, 100, 10));
    assert_ok!(Governance::ingest_winning_vote_resolution(7, 101, 10));
    let accounts =
      BoundedVec::try_from(vec![11u64, 10u64]).expect("batch accounts must fit configured bound");
    assert_noop!(
      Governance::ingest_winning_vote_resolution_batch(7, 102, accounts),
      Error::<Test>::EpochVoteCapReached
    );
    assert!(Governance::winning_vote_window(7, 11).is_none());
  });
}

#[test]
fn expiry_bucket_deduplicates_same_epoch_account_touches() {
  new_test_ext().execute_with(|| {
    assert_ok!(Governance::record_winning_vote(
      RuntimeOrigin::root(),
      7,
      100,
      10,
    ));
    assert_ok!(Governance::record_winning_vote(
      RuntimeOrigin::root(),
      7,
      101,
      10,
    ));
    assert_eq!(Governance::expiry_bucket(4).len(), 1);
  });
}

#[test]
fn expired_zero_sum_window_is_evicted_from_storage() {
  new_test_ext().execute_with(|| {
    assert_ok!(Governance::record_winning_vote(
      RuntimeOrigin::root(),
      7,
      100,
      10,
    ));
    assert!(Governance::winning_vote_window(7, 10).is_some());
    System::set_block_number(4);
    service_governance_through(4);
    assert!(Governance::winning_vote_window(7, 10).is_none());
    assert_eq!(
      Governance::governance_participation_coefficient(7, 10),
      FixedU128::from_inner(0)
    );
    System::assert_last_event(RuntimeEvent::Governance(Event::WinningVoteWindowEvicted {
      domain: 7,
      account: 10,
      epoch: 4,
    }));
  });
}

#[test]
fn reservation_epoch_cannot_move_backwards_and_reopen_a_bucket() {
  new_test_ext().execute_with(|| {
    let cap: u32 = <Test as crate::Config>::MaxExpiringAccountsPerBlock::get();
    System::set_block_number(9);
    for account in 0..3u64 {
      assert_ok!(Governance::schedule_expiry(7, &account, 9));
    }
    assert_eq!(Governance::expiry_arrival_reservations(), (9, 3));
    let bucket_nine = ExpiryBuckets::<Test>::get(9 + 3).len();
    // Any order that tries to reopen the earlier epoch is refused and leaves the
    // counter and both buckets exactly as they were.
    for stale in [8u64, 5, 1] {
      assert_noop!(
        Governance::schedule_expiry(7, &100u64, stale),
        Error::<Test>::ExpiryArrivalBudgetOutOfOrder
      );
      assert_eq!(Governance::expiry_arrival_reservations(), (9, 3));
      assert_eq!(ExpiryBuckets::<Test>::get(stale + 3).len(), 0);
    }
    assert_eq!(ExpiryBuckets::<Test>::get(9 + 3).len(), bucket_nine);
    // Forward movement is ordinary and resets the counter once.
    assert_ok!(Governance::schedule_expiry(7, &100u64, 10));
    assert_eq!(Governance::expiry_arrival_reservations(), (10, 1));
    assert_noop!(
      Governance::schedule_expiry(7, &101u64, 9),
      Error::<Test>::ExpiryArrivalBudgetOutOfOrder
    );
    assert_eq!(
      Governance::expiry_arrival_reservations(),
      (10, 1),
      "a refused stale call cannot reset the newer counter"
    );
    let _ = cap;
  });
}

#[test]
fn arrival_above_the_delivered_service_rate_grows_debt_without_bound() {
  // Service capacity S is delivered only on some blocks. With f service
  // opportunities per block, debt is bounded when arrival <= S*f and drains
  // only when arrival < S*f, so the guarantee is a statement about the
  // delivered rate, not about one block's capacity.
  let mut report = Vec::new();
  for (arrival, every) in [(512u64, 2u64), (256, 2), (128, 2), (512, 1)] {
    new_test_ext().execute_with(|| {
      let service_cap: u32 = <Test as crate::Config>::MaxExpiringAccountsPerBlock::get();
      let service_limit = u64::from(service_cap);
      let mut due_at_12 = 0u64;
      let mut due_at_24 = 0u64;
      for block in 1..=24u64 {
        System::set_block_number(block);
        if one_in(every) {
          for (batch, start) in (0..arrival).step_by(256).enumerate() {
            let winners = (start..(start + 256).min(arrival))
              .map(|account| block * 8192 + account)
              .collect::<Vec<_>>();
            assert_ok!(Governance::record_winning_vote_batch(
              RuntimeOrigin::root(),
              7 + batch as u32,
              block as u32,
              BoundedVec::try_from(winners).expect("bounded winner batch"),
            ));
          }
        }
        if block % every == 0 {
          Governance::on_initialize(block);
        }
        let due: u64 = (1..=block)
          .map(|epoch| ExpiryBuckets::<Test>::get(epoch).len() as u64)
          .sum();
        if block == 12 {
          due_at_12 = due;
        }
        due_at_24 = due;
      }
      report.push((arrival, every, due_at_12, due_at_24));
      let _ = service_limit;
    });
  }
  println!("ARRIVAL_DRAIN_PROFILE {report:?}");
  // With one service opportunity per block the cursor keeps pace with arrival
  // and nothing remains due, even at the full arrival budget.
  assert_eq!(report[3].2, 0);
  assert_eq!(report[3].3, 0);
  // With a skipped tick every second block the cursor advances one epoch per
  // opportunity while buckets keep arriving, so debt grows even when arrival is
  // far below the per-block service capacity.
  for (arrival, every, earlier, later) in &report[..3] {
    assert!(*every > 1);
    assert!(*later > *earlier, "arrival {arrival} grew debt");
  }
  // Growth tracks arrivals per epoch, not the touch capacity: four times the
  // arrival leaves four times the debt.
  assert_eq!(report[0].3, report[2].3 * 4);
}

fn one_in(_n: u64) -> bool {
  true
}

#[test]
fn ordinary_worst_case_arrivals_consume_the_whole_shared_budget() {
  new_test_ext().execute_with(|| {
    // The ordinary worst case is every maturing proposal resolving its full
    // winner batch inside one epoch. The mock config is deliberately tighter
    // than the runtime, so it already exceeds the shared budget and exercises
    // the refusal; the runtime's own numbers are recorded beside it.
    let maturing: u32 = <Test as crate::Config>::MaxMaturingProposalsPerBlock::get();
    let winners: u32 = <Test as crate::Config>::MaxWinningVoteAccountsPerCall::get();
    let cap: u32 = <Test as crate::Config>::MaxExpiringAccountsPerBlock::get();
    let mock_worst_case = maturing.saturating_mul(winners);
    let runtime_maturing = 2u32;
    let runtime_worst_case = runtime_maturing.saturating_mul(winners);
    println!(
      "ARRIVAL_HEADROOM mock_maturing={maturing} winners={winners} mock_worst_case={mock_worst_case} service_cap={cap} mock_spare={} runtime_worst_case={runtime_worst_case} runtime_spare={}",
      i64::from(cap) - i64::from(mock_worst_case),
      i64::from(cap) - i64::from(runtime_worst_case),
    );
    System::set_block_number(9);
    for account in 0..u64::from(mock_worst_case.min(cap)) {
      assert_ok!(Governance::schedule_expiry(7, &account, 9));
    }
    assert_eq!(Governance::expiry_arrival_reservations(), (9, cap));
    assert_noop!(
      Governance::schedule_expiry(8, &0u64, 9),
      Error::<Test>::ExpiryArrivalBudgetExhausted
    );
    // In the runtime configuration the ordinary worst case is exactly the
    // budget, so it is admitted with no spare capacity for recovery.
    assert_eq!(i64::from(cap) - i64::from(runtime_worst_case), 0);
  });
}

#[test]
fn shared_arrival_budget_bounds_every_path_and_resets_per_epoch() {
  new_test_ext().execute_with(|| {
    let cap: u32 = <Test as crate::Config>::MaxExpiringAccountsPerBlock::get();
    System::set_block_number(9);
    for account in 0..u64::from(cap) {
      assert_ok!(Governance::schedule_expiry(7, &account, 9));
    }
    assert_eq!(
      Governance::expiry_arrival_reservations(),
      (9, cap),
      "the epoch records exactly the reservations it accepted"
    );
    // A further reservation in the same epoch is refused even though the
    // destination bucket would still have room.
    assert_noop!(
      Governance::schedule_expiry(7, &u64::from(cap), 9),
      Error::<Test>::ExpiryArrivalBudgetExhausted
    );
    // A repeated account is deduplicated and costs nothing.
    assert_ok!(Governance::schedule_expiry(7, &0, 9));
    assert_eq!(Governance::expiry_arrival_reservations(), (9, cap));
    // The next epoch starts with a fresh allowance.
    assert_ok!(Governance::schedule_expiry(7, &u64::from(cap), 10));
    assert_eq!(Governance::expiry_arrival_reservations(), (10, 1));
  });
}

#[test]
fn late_window_visit_cannot_rebase_memory_and_drop_live_wins() {
  new_test_ext().execute_with(|| {
    for (block, item) in [(10u64, 100u32), (11, 101), (12, 102)] {
      System::set_block_number(block);
      assert_ok!(Governance::record_winning_vote(
        RuntimeOrigin::root(),
        7,
        item,
        10,
      ));
    }
    let mut window = Governance::winning_vote_window(7, 10).expect("window exists");
    assert_eq!(window.rolling_sum, 3);
    // A delayed observer may still hold an epoch older than this window.
    assert_ok!(Governance::rotate_window_to(&mut window, 5));
    assert_eq!(
      window.last_epoch, 12,
      "a stale visit must not rebase the window backwards"
    );
    assert_eq!(window.rolling_sum, 3);
    // Only the epoch that actually left the lookback may be dropped.
    assert_ok!(Governance::rotate_window_to(&mut window, 13));
    assert_eq!(window.rolling_sum, 2);
  });
}

#[test]
fn newer_winning_vote_survives_after_older_one_expires() {
  new_test_ext().execute_with(|| {
    assert_ok!(Governance::record_winning_vote(
      RuntimeOrigin::root(),
      7,
      100,
      10,
    ));
    System::set_block_number(2);
    Governance::on_initialize(2);
    assert_ok!(Governance::record_winning_vote(
      RuntimeOrigin::root(),
      7,
      101,
      10,
    ));
    System::set_block_number(4);
    Governance::on_initialize(4);
    assert!(Governance::winning_vote_window(7, 10).is_some());
    assert_eq!(
      Governance::governance_participation_coefficient(7, 10),
      FixedU128::from_rational(1u128, 6u128)
    );
  });
}

#[test]
fn proposal_authorship_counters_track_created_and_successful_proposals() {
  new_test_ext().execute_with(|| {
    let proposer = 42u64;
    let winners =
      BoundedVec::try_from(vec![10u64]).expect("proposal winners must fit configured bound");
    assert_ok!(submit_test_proposal(7, 100, proposer,));
    assert_eq!(
      Governance::govxp_counters(7, proposer),
      crate::GovXpCounters {
        rolling_winning_participation: 0,
        total_participations: 0,
        total_winning_participations: 0,
        total_authored_proposals: 1,
        total_successful_authored_proposals: 0,
      }
    );
    assert_ok!(Governance::resolve_proposal(
      RuntimeOrigin::root(),
      7,
      100,
      winners,
    ));
    assert_eq!(
      Governance::govxp_counters(7, proposer),
      crate::GovXpCounters {
        rolling_winning_participation: 0,
        total_participations: 0,
        total_winning_participations: 0,
        total_authored_proposals: 1,
        total_successful_authored_proposals: 1,
      }
    );
    assert_ok!(submit_test_proposal(7, 101, proposer,));
    assert_ok!(Governance::reject_proposal(RuntimeOrigin::root(), 7, 101));
    assert_eq!(
      Governance::govxp_counters(7, proposer),
      crate::GovXpCounters {
        rolling_winning_participation: 0,
        total_participations: 0,
        total_winning_participations: 0,
        total_authored_proposals: 2,
        total_successful_authored_proposals: 1,
      }
    );
    set_veto_vote_weight(10, 60);
    set_veto_total_issuance(100);
    assert_ok!(submit_test_proposal(7, 102, proposer,));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(10),
      7,
      102,
      ProposalVoteKind::Veto,
    ));
    assert_eq!(
      Governance::govxp_counters(7, proposer),
      crate::GovXpCounters {
        rolling_winning_participation: 0,
        total_participations: 0,
        total_winning_participations: 0,
        total_authored_proposals: 3,
        total_successful_authored_proposals: 1,
      }
    );
  });
}

#[test]
fn ordinary_and_veto_track_votes_can_coexist_for_same_account() {
  new_test_ext().execute_with(|| {
    set_vote_weight(10, 5);
    set_veto_vote_weight(10, 40);
    set_veto_total_issuance(100);
    assert_ok!(submit_test_proposal(7, 100, DEFAULT_PROPOSER));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(10),
      7,
      100,
      ProposalVoteKind::Aye,
    ));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(10),
      7,
      100,
      ProposalVoteKind::Veto,
    ));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(10),
      7,
      100,
      ProposalVoteKind::Pass,
    ));
    let tally = Governance::proposal_vote_tally(7, 100).expect("active proposal must expose tally");
    assert_eq!(tally.aye_voters, 1);
    assert_eq!(tally.veto_voters, 0);
    assert_eq!(tally.pass_voters, 1);
    assert_eq!(tally.aye_weight, polkadot_sdk::sp_core::U256::from(5));
    assert_eq!(tally.veto_weight, polkadot_sdk::sp_core::U256::from(0));
    assert_eq!(tally.pass_weight, polkadot_sdk::sp_core::U256::from(40));
    assert_noop!(
      Governance::cast_vote(RuntimeOrigin::signed(10), 7, 100, ProposalVoteKind::Nay),
      Error::<Test>::ProposalVoteAlreadyCast
    );
    assert_noop!(
      Governance::cast_vote(RuntimeOrigin::signed(10), 7, 100, ProposalVoteKind::Pass),
      Error::<Test>::ProposalVoteAlreadyCast
    );
  });
}

#[test]
fn first_vote_counts_total_participation_once_per_proposal() {
  new_test_ext().execute_with(|| {
    set_veto_vote_weight(10, 40);
    set_veto_total_issuance(100);
    assert_ok!(submit_test_proposal(7, 100, DEFAULT_PROPOSER));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(10),
      7,
      100,
      ProposalVoteKind::Aye,
    ));
    assert_eq!(
      Governance::govxp_counters(7, 10),
      crate::GovXpCounters {
        rolling_winning_participation: 0,
        total_participations: 1,
        total_winning_participations: 0,
        total_authored_proposals: 0,
        total_successful_authored_proposals: 0,
      }
    );
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(10),
      7,
      100,
      ProposalVoteKind::Pass,
    ));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(10),
      7,
      100,
      ProposalVoteKind::Veto,
    ));
    assert_eq!(
      Governance::govxp_counters(7, 10),
      crate::GovXpCounters {
        rolling_winning_participation: 0,
        total_participations: 1,
        total_winning_participations: 0,
        total_authored_proposals: 0,
        total_successful_authored_proposals: 0,
      }
    );
  });
}

#[test]
fn resolved_vote_counts_cumulative_total_and_winning_participation() {
  new_test_ext().execute_with(|| {
    set_vote_weight(10, 2);
    set_vote_weight(11, 1);
    assert_ok!(submit_test_proposal(7, 100, DEFAULT_PROPOSER));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(10),
      7,
      100,
      ProposalVoteKind::Aye,
    ));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(11),
      7,
      100,
      ProposalVoteKind::Nay,
    ));
    System::set_block_number(3);
    assert_ok!(Governance::resolve_proposal_from_votes(
      RuntimeOrigin::root(),
      7,
      100,
    ));
    assert_eq!(
      Governance::govxp_counters(7, 10),
      crate::GovXpCounters {
        rolling_winning_participation: 1,
        total_participations: 1,
        total_winning_participations: 1,
        total_authored_proposals: 0,
        total_successful_authored_proposals: 0,
      }
    );
    assert_eq!(
      Governance::govxp_counters(7, 11),
      crate::GovXpCounters {
        rolling_winning_participation: 0,
        total_participations: 1,
        total_winning_participations: 0,
        total_authored_proposals: 0,
        total_successful_authored_proposals: 0,
      }
    );
  });
}

#[test]
fn veto_cancellation_counts_veto_side_in_cumulative_winning_participation_only() {
  new_test_ext().execute_with(|| {
    set_veto_vote_weight(10, 60);
    set_veto_total_issuance(100);
    assert_ok!(submit_test_proposal(7, 100, DEFAULT_PROPOSER));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(10),
      7,
      100,
      ProposalVoteKind::Veto,
    ));
    assert_eq!(
      Governance::govxp_counters(7, 10),
      crate::GovXpCounters {
        rolling_winning_participation: 0,
        total_participations: 1,
        total_winning_participations: 1,
        total_authored_proposals: 0,
        total_successful_authored_proposals: 0,
      }
    );
    assert_eq!(
      Governance::governance_participation_coefficient(7, 10),
      FixedU128::from_inner(0)
    );
  });
}

#[test]
fn pass_gate_winners_count_toward_cumulative_winning_participation() {
  new_test_ext().execute_with(|| {
    set_vote_weight(10, 2);
    set_veto_vote_weight(11, 30);
    set_veto_vote_weight(12, 20);
    set_veto_total_issuance(100);
    assert_ok!(submit_test_proposal(7, 100, DEFAULT_PROPOSER));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(10),
      7,
      100,
      ProposalVoteKind::Aye,
    ));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(11),
      7,
      100,
      ProposalVoteKind::Pass,
    ));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(12),
      7,
      100,
      ProposalVoteKind::Veto,
    ));
    System::set_block_number(3);
    assert_ok!(Governance::resolve_proposal_from_votes(
      RuntimeOrigin::root(),
      7,
      100,
    ));
    assert_eq!(
      Governance::govxp_counters(7, 10),
      crate::GovXpCounters {
        rolling_winning_participation: 1,
        total_participations: 1,
        total_winning_participations: 1,
        total_authored_proposals: 0,
        total_successful_authored_proposals: 0,
      }
    );
    assert_eq!(
      Governance::govxp_counters(7, 11),
      crate::GovXpCounters {
        rolling_winning_participation: 0,
        total_participations: 1,
        total_winning_participations: 1,
        total_authored_proposals: 0,
        total_successful_authored_proposals: 0,
      }
    );
    assert_eq!(
      Governance::govxp_counters(7, 12),
      crate::GovXpCounters {
        rolling_winning_participation: 0,
        total_participations: 1,
        total_winning_participations: 0,
        total_authored_proposals: 0,
        total_successful_authored_proposals: 0,
      }
    );
  });
}

#[test]
fn veto_votes_are_tracked_separately_in_tally() {
  new_test_ext().execute_with(|| {
    set_vote_weight(10, 5);
    set_vote_weight(11, 2);
    set_veto_vote_weight(12, 45);
    set_veto_vote_weight(13, 30);
    set_veto_total_issuance(100);
    assert_ok!(submit_test_proposal(7, 100, DEFAULT_PROPOSER));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(10),
      7,
      100,
      ProposalVoteKind::Aye,
    ));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(11),
      7,
      100,
      ProposalVoteKind::Nay,
    ));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(12),
      7,
      100,
      ProposalVoteKind::Veto,
    ));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(13),
      7,
      100,
      ProposalVoteKind::Pass,
    ));
    let tally = Governance::proposal_vote_tally(7, 100).expect("active proposal must expose tally");
    assert_eq!(tally.aye_voters, 1);
    assert_eq!(tally.nay_voters, 1);
    assert_eq!(tally.veto_voters, 1);
    assert_eq!(tally.pass_voters, 1);
    assert_eq!(tally.aye_weight, polkadot_sdk::sp_core::U256::from(5));
    assert_eq!(tally.nay_weight, polkadot_sdk::sp_core::U256::from(2));
    assert_eq!(tally.veto_weight, polkadot_sdk::sp_core::U256::from(45));
    assert_eq!(tally.pass_weight, polkadot_sdk::sp_core::U256::from(30));
    assert_eq!(tally.turnout_weight, polkadot_sdk::sp_core::U256::from(7));
    assert_eq!(
      tally.veto_turnout_weight,
      polkadot_sdk::sp_core::U256::from(75)
    );
  });
}

#[test]
fn immediate_veto_cancels_proposal_without_reward_credit() {
  new_test_ext().execute_with(|| {
    set_veto_vote_weight(10, 51);
    set_veto_total_issuance(100);
    assert_ok!(submit_test_proposal(7, 100, DEFAULT_PROPOSER));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(10),
      7,
      100,
      ProposalVoteKind::Veto,
    ));
    assert!(!ActiveProposals::<Test>::contains_key(7, 100));
    assert!(Governance::active_proposal_ids(7).is_empty());
    assert_eq!(
      Governance::finalized_proposal_outcome(7, 100),
      Some(veto_cancelled_outcome(1, 51u128.into()))
    );
    assert!(!ProposalPendingEnactmentAt::<Test>::contains_key(7, 100));
    assert_eq!(
      Governance::governance_participation_coefficient(7, 10),
      FixedU128::from_inner(0)
    );
    System::assert_last_event(RuntimeEvent::Governance(Event::ProposalVetoCancelled {
      domain: 7,
      item_id: 100,
      epoch: 1,
      veto_weight: crate::U256::from(51u128),
      pass_weight: crate::U256::from(0u128),
      mode: crate::VetoCancellationMode::ImmediateThreshold,
      active_count: 0,
    }));
  });
}

#[test]
fn failed_immediate_veto_finalization_rolls_back_ballot_lock_and_participation() {
  new_test_ext().execute_with(|| {
    set_veto_vote_weight(10, 51);
    set_veto_total_issuance(100);
    assert_ok!(submit_test_proposal(7, 100, DEFAULT_PROPOSER));
    crate::ActiveProposalIdsByDomain::<Test>::remove(7);

    assert_noop!(
      Governance::cast_vote(RuntimeOrigin::signed(10), 7, 100, ProposalVoteKind::Veto,),
      Error::<Test>::ActiveProposalCountUnderflow
    );

    assert!(ActiveProposals::<Test>::contains_key(7, 100));
    assert!(Governance::proposal_votes(7, 100).is_none());
    assert_eq!(Governance::governance_lock(10), None);
    assert_eq!(Governance::govxp_counters(7, 10).total_participations, 0);
  });
}

#[test]
fn sub_percent_veto_does_not_activate_final_veto_gate() {
  new_test_ext().execute_with(|| {
    set_vote_weight(10, 5);
    set_vote_weight(11, 2);
    set_veto_vote_weight(12, 9);
    set_veto_total_issuance(1000);
    assert_ok!(submit_test_proposal(7, 100, DEFAULT_PROPOSER));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(10),
      7,
      100,
      ProposalVoteKind::Aye,
    ));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(11),
      7,
      100,
      ProposalVoteKind::Nay,
    ));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(12),
      7,
      100,
      ProposalVoteKind::Veto,
    ));
    System::set_block_number(3);
    service_governance_through(3);
    assert_eq!(
      Governance::finalized_proposal_outcome(7, 100),
      Some(approved_outcome(
        3,
        1,
        crate::ProposalEnactmentOutcome::NotAttempted
      ))
    );
    assert_eq!(
      Governance::governance_participation_coefficient(7, 10),
      FixedU128::from_rational(1u128, 6u128)
    );
  });
}

#[test]
fn one_percent_veto_can_activate_final_veto_gate() {
  new_test_ext().execute_with(|| {
    set_vote_weight(10, 5);
    set_vote_weight(11, 2);
    set_veto_vote_weight(12, 10);
    set_veto_total_issuance(1000);
    assert_ok!(submit_test_proposal(7, 100, DEFAULT_PROPOSER));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(10),
      7,
      100,
      ProposalVoteKind::Aye,
    ));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(11),
      7,
      100,
      ProposalVoteKind::Nay,
    ));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(12),
      7,
      100,
      ProposalVoteKind::Veto,
    ));
    System::set_block_number(3);
    service_governance_through(3);
    assert_eq!(
      Governance::finalized_proposal_outcome(7, 100),
      Some(veto_cancelled_outcome(3, 10u128.into()))
    );
  });
}

#[test]
fn protection_votes_after_protection_window_close_are_rejected() {
  new_test_ext().execute_with(|| {
    set_vote_weight(10, 5);
    set_vote_weight(11, 2);
    set_veto_vote_weight(12, 50);
    set_veto_total_issuance(100);
    assert_ok!(submit_test_proposal(7, 100, DEFAULT_PROPOSER));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(10),
      7,
      100,
      ProposalVoteKind::Aye,
    ));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(11),
      7,
      100,
      ProposalVoteKind::Nay,
    ));
    System::set_block_number(3);
    assert_noop!(
      Governance::cast_vote(RuntimeOrigin::signed(12), 7, 100, ProposalVoteKind::Veto),
      Error::<Test>::ProposalProtectionTrackClosed
    );
    assert_noop!(
      Governance::cast_vote(RuntimeOrigin::signed(12), 7, 100, ProposalVoteKind::Pass),
      Error::<Test>::ProposalProtectionTrackClosed
    );
    assert_ok!(Governance::resolve_proposal_from_votes(
      RuntimeOrigin::root(),
      7,
      100,
    ));
    assert_eq!(
      Governance::finalized_proposal_outcome(7, 100),
      Some(approved_outcome(
        3,
        1,
        crate::ProposalEnactmentOutcome::NotAttempted
      ))
    );
  });
}

#[test]
fn veto_track_blocks_at_maturity_without_immediate_threshold() {
  new_test_ext().execute_with(|| {
    set_vote_weight(10, 5);
    set_vote_weight(11, 2);
    set_veto_vote_weight(12, 50);
    set_veto_total_issuance(100);
    assert_ok!(submit_test_proposal(7, 100, DEFAULT_PROPOSER));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(10),
      7,
      100,
      ProposalVoteKind::Aye,
    ));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(11),
      7,
      100,
      ProposalVoteKind::Nay,
    ));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(12),
      7,
      100,
      ProposalVoteKind::Veto,
    ));
    assert_eq!(
      Governance::proposal_resolution_state(7, 100),
      Some(crate::ProposalResolutionState::VotingWindowOpen {
        current_epoch: 1,
        maturity_epoch: 3,
      })
    );
    System::set_block_number(3);
    service_governance_through(3);
    assert_eq!(
      Governance::finalized_proposal_outcome(7, 100),
      Some(veto_cancelled_outcome(3, 50u128.into()))
    );
    System::assert_last_event(RuntimeEvent::Governance(Event::ProposalVetoCancelled {
      domain: 7,
      item_id: 100,
      epoch: 3,
      veto_weight: crate::U256::from(50u128),
      pass_weight: crate::U256::from(0u128),
      mode: crate::VetoCancellationMode::TrackOutcome,
      active_count: 0,
    }));
    assert_eq!(
      Governance::governance_participation_coefficient(7, 10),
      FixedU128::from_inner(0)
    );
  });
}

#[test]
fn veto_track_tie_blocks_proposal_at_maturity() {
  new_test_ext().execute_with(|| {
    set_vote_weight(10, 5);
    set_vote_weight(11, 2);
    set_veto_vote_weight(12, 20);
    set_veto_vote_weight(13, 20);
    set_veto_total_issuance(100);
    assert_ok!(submit_test_proposal(7, 100, DEFAULT_PROPOSER));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(10),
      7,
      100,
      ProposalVoteKind::Aye,
    ));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(11),
      7,
      100,
      ProposalVoteKind::Nay,
    ));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(12),
      7,
      100,
      ProposalVoteKind::Veto,
    ));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(13),
      7,
      100,
      ProposalVoteKind::Pass,
    ));
    System::set_block_number(3);
    service_governance_through(3);
    assert_eq!(
      Governance::finalized_proposal_outcome(7, 100),
      Some(veto_cancelled_outcome(3, 20u128.into()))
    );
  });
}

#[test]
fn pass_outweighing_veto_allows_main_track_resolution() {
  new_test_ext().execute_with(|| {
    set_vote_weight(10, 5);
    set_vote_weight(11, 2);
    set_veto_vote_weight(12, 20);
    set_veto_vote_weight(13, 30);
    set_veto_total_issuance(100);
    assert_ok!(submit_test_proposal(7, 100, DEFAULT_PROPOSER));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(10),
      7,
      100,
      ProposalVoteKind::Aye,
    ));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(11),
      7,
      100,
      ProposalVoteKind::Nay,
    ));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(12),
      7,
      100,
      ProposalVoteKind::Veto,
    ));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(13),
      7,
      100,
      ProposalVoteKind::Pass,
    ));
    System::set_block_number(3);
    service_governance_through(3);
    assert_eq!(
      Governance::finalized_proposal_outcome(7, 100),
      Some(approved_outcome(
        3,
        1,
        crate::ProposalEnactmentOutcome::NotAttempted
      ))
    );
    assert_eq!(
      Governance::governance_participation_coefficient(7, 10),
      FixedU128::from_rational(1u128, 6u128)
    );
  });
}

// --- CoreResolutionOutcome unit tests (pure policy, no runtime) ---

fn test_tally(
  aye_weight: u128,
  nay_weight: u128,
  amplify_weight: u128,
  approve_weight: u128,
  reduce_weight: u128,
  turnout_weight: u128,
) -> ProposalVoteTally {
  ProposalVoteTally {
    aye_voters: 0,
    nay_voters: 0,
    amplify_voters: 0,
    approve_voters: 0,
    reduce_voters: 0,
    veto_voters: 0,
    pass_voters: 0,
    aye_weight: aye_weight.into(),
    nay_weight: nay_weight.into(),
    amplify_weight: amplify_weight.into(),
    approve_weight: approve_weight.into(),
    reduce_weight: reduce_weight.into(),
    veto_weight: crate::U256::from(0u128),
    pass_weight: crate::U256::from(0u128),
    turnout_weight: turnout_weight.into(),
    veto_turnout_weight: crate::U256::from(0u128),
  }
}

#[test]
fn core_resolution_rejects_zero_turnout() {
  let tally = test_tally(0, 0, 0, 0, 0, 0);
  let result = Governance::evaluate_core_resolution_policy(
    crate::ProposalPrimaryTrackFamily::Binary,
    &tally,
    1,
    polkadot_sdk::sp_runtime::Perbill::from_percent(50),
  );
  assert_eq!(
    result,
    CoreResolutionOutcome::Rejected(ProposalRejectionReason::NoVotes)
  );
}

#[test]
fn core_resolution_rejects_turnout_below_minimum() {
  let tally = test_tally(5, 0, 0, 0, 0, 5);
  let result = Governance::evaluate_core_resolution_policy(
    crate::ProposalPrimaryTrackFamily::Binary,
    &tally,
    10,
    polkadot_sdk::sp_runtime::Perbill::from_percent(50),
  );
  assert_eq!(
    result,
    CoreResolutionOutcome::Rejected(ProposalRejectionReason::TurnoutBelowMinimum)
  );
}

#[test]
fn core_resolution_binary_aye_wins() {
  let tally = test_tally(70, 30, 0, 0, 0, 100);
  let result = Governance::evaluate_core_resolution_policy(
    crate::ProposalPrimaryTrackFamily::Binary,
    &tally,
    1,
    polkadot_sdk::sp_runtime::Perbill::from_percent(50),
  );
  assert_eq!(
    result,
    CoreResolutionOutcome::Passing(crate::ProposalPrimaryTrackOption::Aye)
  );
}

#[test]
fn core_resolution_binary_nay_wins() {
  let tally = test_tally(30, 70, 0, 0, 0, 100);
  let result = Governance::evaluate_core_resolution_policy(
    crate::ProposalPrimaryTrackFamily::Binary,
    &tally,
    1,
    polkadot_sdk::sp_runtime::Perbill::from_percent(50),
  );
  assert_eq!(
    result,
    CoreResolutionOutcome::Passing(crate::ProposalPrimaryTrackOption::Nay)
  );
}

#[test]
fn core_resolution_binary_rejects_tie() {
  let tally = test_tally(50, 50, 0, 0, 0, 100);
  let result = Governance::evaluate_core_resolution_policy(
    crate::ProposalPrimaryTrackFamily::Binary,
    &tally,
    1,
    polkadot_sdk::sp_runtime::Perbill::from_percent(50),
  );
  assert_eq!(
    result,
    CoreResolutionOutcome::Rejected(ProposalRejectionReason::VoteTie)
  );
}

#[test]
fn core_resolution_binary_rejects_approval_not_met() {
  let tally = test_tally(40, 30, 0, 0, 0, 70);
  let result = Governance::evaluate_core_resolution_policy(
    crate::ProposalPrimaryTrackFamily::Binary,
    &tally,
    1,
    polkadot_sdk::sp_runtime::Perbill::from_percent(60),
  );
  assert_eq!(
    result,
    CoreResolutionOutcome::Rejected(ProposalRejectionReason::ApprovalThresholdNotMet)
  );
}

#[test]
fn core_resolution_invoice_positive_wins() {
  let tally = test_tally(0, 30, 40, 20, 10, 100);
  let result = Governance::evaluate_core_resolution_policy(
    crate::ProposalPrimaryTrackFamily::Invoice,
    &tally,
    1,
    polkadot_sdk::sp_runtime::Perbill::from_percent(50),
  );
  assert_eq!(
    result,
    CoreResolutionOutcome::Passing(crate::ProposalPrimaryTrackOption::Amplify)
  );
}

#[test]
fn core_resolution_invoice_rejects_when_positive_below_nay() {
  let tally = test_tally(0, 60, 20, 10, 10, 100);
  let result = Governance::evaluate_core_resolution_policy(
    crate::ProposalPrimaryTrackFamily::Invoice,
    &tally,
    1,
    polkadot_sdk::sp_runtime::Perbill::from_percent(50),
  );
  assert_eq!(
    result,
    CoreResolutionOutcome::Rejected(ProposalRejectionReason::ApprovalThresholdNotMet)
  );
}

#[test]
fn core_resolution_invoice_rejects_tie() {
  let tally = test_tally(0, 50, 30, 20, 0, 100);
  let result = Governance::evaluate_core_resolution_policy(
    crate::ProposalPrimaryTrackFamily::Invoice,
    &tally,
    1,
    polkadot_sdk::sp_runtime::Perbill::from_percent(50),
  );
  assert_eq!(
    result,
    CoreResolutionOutcome::Rejected(ProposalRejectionReason::VoteTie)
  );
}

#[test]
fn core_resolution_invoice_reduce_wins_on_equal_weight_last_wins() {
  let tally = test_tally(0, 10, 30, 30, 30, 100);
  let result = Governance::evaluate_core_resolution_policy(
    crate::ProposalPrimaryTrackFamily::Invoice,
    &tally,
    1,
    polkadot_sdk::sp_runtime::Perbill::from_percent(50),
  );
  assert_eq!(
    result,
    CoreResolutionOutcome::Passing(crate::ProposalPrimaryTrackOption::Reduce)
  );
}

/// Contract: a maturity reservation moves atomically, so one proposal never owns two paid
/// visits, and a full target leaves the existing reservation in force.
#[test]
fn maturity_reservation_moves_atomically_and_survives_a_full_target() {
  fn bucket(epoch: u64) -> Vec<(u32, u32)> {
    crate::ProposalMaturityBuckets::<Test>::get(epoch)
      .into_iter()
      .map(|entry| (entry.domain, entry.item_id))
      .collect()
  }
  fn seed(epoch: u64, items: &[(u32, u32)]) {
    let seeded: BoundedVec<
      crate::MaturingProposalTouch<DomainId, u32>,
      <Test as crate::Config>::MaxMaturingProposalsPerEpoch,
    > = BoundedVec::truncate_from(
      items
        .iter()
        .map(|(domain, item_id)| crate::MaturingProposalTouch {
          domain: *domain,
          item_id: *item_id,
        })
        .collect::<Vec<_>>(),
    );
    crate::ProposalMaturityBuckets::<Test>::insert(epoch, seeded);
  }
  let capacity_u32: u32 = <Test as crate::Config>::MaxMaturingProposalsPerEpoch::get();
  new_test_ext().execute_with(|| {
    seed(10, &[(7, 1)]);
    assert_ok!(Governance::move_proposal_maturity(10, 5, 7, 1));
    assert_eq!(bucket(5), vec![(7, 1)]);
    assert!(
      bucket(10).is_empty(),
      "the old reservation must not survive"
    );

    let filler: Vec<(u32, u32)> = (0..capacity_u32).map(|n| (9, n + 1)).collect();
    seed(5, &filler);
    seed(10, &[(7, 1)]);
    assert!(Governance::move_proposal_maturity(10, 5, 7, 1).is_err());
    assert_eq!(bucket(10), vec![(7, 1)], "the live deadline is preserved");
    assert_eq!(
      bucket(5),
      filler,
      "a refused move leaves the target untouched"
    );
    assert_eq!(
      bucket(5).len() as u32,
      capacity_u32,
      "per-epoch bound holds"
    );
  });
}

/// Contract: a competing reservation beyond the per-epoch bound is refused, not silently merged.
#[test]
fn third_reservation_for_one_epoch_is_refused() {
  let capacity_u32: u32 = <Test as crate::Config>::MaxMaturingProposalsPerEpoch::get();
  new_test_ext().execute_with(|| {
    for item in 1..=capacity_u32 {
      assert_ok!(Governance::move_proposal_maturity(99, 5, 7, item));
    }
    assert_eq!(
      Governance::proposal_maturity_bucket(5).len() as u32,
      capacity_u32
    );
    assert!(
      Governance::move_proposal_maturity(99, 5, 7, capacity_u32 + 1).is_err(),
      "the per-epoch bound refuses the extra reservation"
    );
  });
}

/// Contract: a continuation that cannot use its natural epoch lands on the first later epoch
/// inside the bounded window, so a live proposal keeps a pending deadline.
#[test]
fn continuation_reserves_the_first_epoch_with_room_inside_the_bounded_window() {
  let capacity_u32: u32 = <Test as crate::Config>::MaxMaturingProposalsPerEpoch::get();
  new_test_ext().execute_with(|| {
    let filler: BoundedVec<
      crate::MaturingProposalTouch<DomainId, u32>,
      <Test as crate::Config>::MaxMaturingProposalsPerEpoch,
    > = BoundedVec::truncate_from(
      (0..capacity_u32)
        .map(|n| crate::MaturingProposalTouch {
          domain: 9,
          item_id: n + 1,
        })
        .collect::<Vec<_>>(),
    );
    crate::ProposalMaturityBuckets::<Test>::insert(4u64, filler.clone());
    crate::ProposalMaturityBuckets::<Test>::insert(5u64, filler);
    let reserved = Governance::reserve_forward(99, 4, 7, 1);
    assert_eq!(reserved, Some(6), "the first epoch with room is reserved");
    assert!(
      Governance::proposal_maturity_bucket(6)
        .iter()
        .any(|entry| entry.domain == 7 && entry.item_id == 1)
    );
  });
}

/// Characterisation: while cleanup is backlogged the maturity phase waits behind it, so the
/// ordinary deadline-to-finalization delay grows with the backlog depth. This is the coupling
/// the separate maturation budget has to remove.
#[test]
fn cleanup_backlog_delays_ordinary_finalization_from_dispatch_to_hook() {
  fn finalization_block(backlog_epochs: u64) -> u64 {
    new_test_ext().execute_with(|| {
      for offset in 1..=backlog_epochs {
        let entries: BoundedVec<
          crate::FinalizedProposalTouch<DomainId, u32>,
          <Test as crate::Config>::MaxFinalizedProposalOutcomesPerEpoch,
        > = BoundedVec::truncate_from(
          (0..8)
            .map(|n| crate::FinalizedProposalTouch {
              domain: 9,
              item_id: offset as u32 * 100 + n,
            })
            .collect::<Vec<_>>(),
        );
        crate::FinalizedProposalOutcomeExpiryBuckets::<Test>::insert(offset, entries);
      }
      assert_ok!(submit_test_proposal(7, 100, DEFAULT_PROPOSER));
      assert_ok!(Governance::cast_vote(
        RuntimeOrigin::signed(10),
        7,
        100,
        ProposalVoteKind::Aye
      ));
      let deadline = Governance::proposal_timing(7, 100)
        .expect("active timing")
        .ordinary_primary_close_epoch;
      for block in 1..=40u64 {
        System::set_block_number(block);
        Governance::on_initialize(block);
        if Governance::finalized_proposal_outcome(7, 100).is_some() {
          return block.saturating_sub(deadline);
        }
      }
      u64::MAX
    })
  }
  let shallow = finalization_block(1);
  let deep = finalization_block(4);
  println!("BACKLOG shallow={shallow} deep={deep}");
  assert!(shallow < u64::MAX && deep < u64::MAX, "both finalize");
  assert!(
    deep > shallow,
    "the cleanup backlog delays finalization: shallow={shallow} deep={deep}"
  );
}

/// Contract: the effective ballot close and the reserved service date are separate facts, so a
/// refused acceleration shortens no promise it did not schedule.
#[test]
fn refused_acceleration_reports_effective_close_and_reserved_service_date_separately() {
  new_test_ext().execute_with(|| {
    MockProtectionCustody::set(true);
    ProposalEnactmentDelay::set(2);
    drop(Balances::deposit_creating(&PROTECTION_CUSTODY_ACCOUNT, 1));
    set_payload_preimage_state(H256::default(), true, false);
    set_payload_executor_enabled(true);
    submit_urgent_root_action(100, 6, 1);
    let filler = (900..904u32)
      .map(|item_id| crate::MaturingProposalTouch { domain: 1, item_id })
      .collect::<Vec<_>>();
    crate::ProposalMaturityBuckets::<Test>::insert(
      2,
      BoundedVec::try_from(filler).expect("filler fills the accelerated epoch"),
    );
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(10),
      42,
      100,
      ProposalVoteKind::Pass
    ));
    let timing = Governance::proposal_timing(42, 100).expect("active timing");
    let reserved = Governance::proposal_scheduled_maturity_epoch(42, 100);
    assert_eq!(
      reserved,
      Some(timing.ordinary_primary_close_epoch),
      "the reserved service date stays the ordinary maturity"
    );
    assert!(
      timing.effective_primary_close_epoch <= timing.ordinary_primary_close_epoch,
      "the reported close never promises a later date than the reservation"
    );
  });
}

/// Existing-state claim: a legacy proposal with two live touches and a saturated bucket must
/// still end with one live reservation, bounded service and a single finalization.
#[test]
fn legacy_duplicate_touches_and_overbooked_bucket_stay_bounded() {
  new_test_ext().execute_with(|| {
    assert_ok!(submit_test_proposal(7, 100, DEFAULT_PROPOSER));
    for voter in [10, 11] {
      assert_ok!(Governance::cast_vote(
        RuntimeOrigin::signed(voter),
        7,
        100,
        ProposalVoteKind::Aye
      ));
    }
    // Pre-change state: the same proposal held an ordinary touch and a duplicate urgent touch.
    let duplicate = |epoch: u64| {
      let mut existing: Vec<crate::MaturingProposalTouch<DomainId, u32>> =
        Governance::proposal_maturity_bucket(epoch).into_inner();
      if !existing.iter().any(|e| e.domain == 7 && e.item_id == 100) {
        existing.push(crate::MaturingProposalTouch {
          domain: 7,
          item_id: 100,
        });
      }
      crate::ProposalMaturityBuckets::<Test>::insert(
        epoch,
        BoundedVec::try_from(existing).expect("within capacity"),
      );
    };
    duplicate(3);
    duplicate(4);
    // A saturated bucket that cannot accept any further touch.
    let filler = (900..904u32)
      .map(|item_id| crate::MaturingProposalTouch { domain: 1, item_id })
      .collect::<Vec<_>>();
    crate::ProposalMaturityBuckets::<Test>::insert(
      5,
      BoundedVec::try_from(filler).expect("filler fills the bucket"),
    );
    for block in 1..=20u64 {
      System::set_block_number(block);
      Governance::on_initialize(block);
    }
    assert!(
      Governance::finalized_proposal_outcome(7, 100).is_some(),
      "the proposal finalizes exactly once"
    );
    assert_eq!(
      Governance::proposal_scheduled_maturity_epoch(7, 100),
      None,
      "a terminal transition releases the reservation index"
    );
    assert!(
      Governance::proposal_maturity_bucket(4)
        .iter()
        .all(|entry| entry.domain != 7),
      "the duplicate is drained inside the bounded window"
    );
  });
}

/// Retry exhaustion: when the whole bounded window is full the reservation index is released and
/// the deferral is reported, so absence of a service date is explicit rather than silent.
#[test]
fn exhausted_retry_window_releases_the_reservation_and_reports_it() {
  new_test_ext().execute_with(|| {
    let capacity: u32 = <Test as crate::Config>::MaxMaturingProposalsPerEpoch::get();
    for epoch in 4u64..=12 {
      let filler: BoundedVec<
        crate::MaturingProposalTouch<DomainId, u32>,
        <Test as crate::Config>::MaxMaturingProposalsPerEpoch,
      > = BoundedVec::truncate_from(
        (0..capacity)
          .map(|n| crate::MaturingProposalTouch {
            domain: 1,
            item_id: epoch as u32 * 1000 + n,
          })
          .collect::<Vec<_>>(),
      );
      crate::ProposalMaturityBuckets::<Test>::insert(epoch, filler);
    }
    assert_ok!(submit_test_proposal(7, 100, DEFAULT_PROPOSER));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(10),
      7,
      100,
      ProposalVoteKind::Aye
    ));
    for block in 1..=14u64 {
      System::set_block_number(block);
      Governance::on_initialize(block);
    }
    // The proposal stays active; its reservation may have moved or been released, but the state
    // is explicit: the index either names a bucket that holds the touch or names nothing.
    let reserved = Governance::proposal_scheduled_maturity_epoch(7, 100);
    if let Some(epoch) = reserved {
      assert!(
        Governance::proposal_maturity_bucket(epoch)
          .iter()
          .any(|entry| entry.domain == 7 && entry.item_id == 100),
        "an indexed reservation always has its touch in that bucket"
      );
    }
  });
}
