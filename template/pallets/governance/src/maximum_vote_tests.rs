use super::*;
use crate::{ProposalPrimaryTrackOption, ProposalVotes, U256};

const ITEM: u32 = 100;
const VOTER: u64 = 10_000;

#[test]
fn funded_maximum_pass_uses_exact_backing_instead_of_normalized_unanimity() {
  let limit = <<Test as crate::Config>::MaxWinningVoteAccountsPerCall as Get<u32>>::get();
  assert_eq!(limit, 256);
  let count = u64::from(limit);
  for unanimous in [true, false] {
    new_test_ext().execute_with(|| {
      MockProtectionCustody::set(true);
      MockExactUnanimity::set(true);
      MockExactSupply::set(Some(u128::from(count) + u128::from(!unanimous)));
      drop(Balances::deposit_creating(&PROTECTION_CUSTODY_ACCOUNT, 1));
      set_payload_preimage_state(H256::default(), true, false);
      set_payload_executor_enabled(true);
      submit_urgent_root_action(ITEM, 6, 1);
      // Deliberately invert the normalized signal: neither prefilter nor fallback is valid.
      set_veto_total_issuance(if unanimous { count * 2 } else { count });
      let ordinary = Governance::proposal_scheduled_maturity_epoch(42, ITEM).unwrap();
      let pass =
        |who| Governance::cast_vote(RuntimeOrigin::signed(who), 42, ITEM, ProposalVoteKind::Pass);
      let last = VOTER + count;
      for who in VOTER..last + u64::from(!unanimous) {
        drop(Balances::deposit_creating(&who, 2));
        set_veto_vote_weight(who, 1);
      }
      for who in VOTER..last {
        assert_ok!(pass(who));
        assert_eq!(Balances::free_balance(who), 1);
        assert_eq!(Governance::vote_power_custody(who, 42).unwrap().amount, 1);
      }
      assert_eq!(
        Balances::free_balance(PROTECTION_CUSTODY_ACCOUNT),
        u128::from(count) + 1
      );
      let authorization = RuntimeEvent::Governance(Event::ProposalExactUrgentAuthorized {
        domain: 42,
        item_id: ITEM,
        authorization_epoch: 1,
        exact_pass_backing: U256::from(count),
        exact_eligible_supply: U256::from(count),
      });
      let decisions = System::events()
        .into_iter()
        .map(|record| record.event)
        .filter(|event| {
          matches!(
            event,
            RuntimeEvent::Governance(
              Event::ProposalExactUrgentAuthorized { .. }
                | Event::ProposalUrgentAuthorized { .. }
                | Event::ProposalExactUrgencyUnavailable { .. }
            )
          )
        })
        .collect::<Vec<_>>();
      assert_eq!(decisions, vec![authorization; usize::from(unanimous)]);
      if unanimous {
        assert_eq!(payload_execution_calls(), 1);
        assert!(Governance::active_proposal(42, ITEM).is_none());
        assert!(Governance::proposal_votes(42, ITEM).is_none());
        assert_eq!(
          Governance::finalized_proposal_outcome(42, ITEM),
          Some(approved_outcome(
            1,
            0,
            crate::ProposalEnactmentOutcome::Enacted { epoch: 1 }
          ))
        );
      } else {
        assert_eq!(payload_execution_calls(), 0);
        assert_eq!(ProposalUrgentAuthorizedAt::<Test>::get(42, ITEM), None);
        assert_eq!(
          Governance::proposal_scheduled_maturity_epoch(42, ITEM),
          Some(ordinary)
        );
        let votes = Governance::proposal_votes(42, ITEM).unwrap();
        assert_eq!(votes.passes.len(), limit as usize);
        assert!(
          votes
            .passes
            .iter()
            .all(|ballot| ballot.exact_backing == Some(U256::one()))
        );
        assert_noop!(pass(last), Error::<Test>::ProposalVoteSetFull);
        assert!(Governance::vote_power_custody(last, 42).is_none());
      }
    });
  }
}

#[test]
fn funded_exact_replacement_preserves_order_and_custody_at_every_veto_index() {
  for target in [1, 2] {
    new_test_ext().execute_with(|| check_funded_replacement(target));
  }
}

fn check_funded_replacement(target: u64) {
  let limit: u32 = <Test as crate::Config>::MaxWinningVoteAccountsPerCall::get();
  let count = u64::from(limit);
  let electorate = 2 * count;
  MockProtectionCustody::set(true);
  MockExactUnanimity::set(true);
  drop(Balances::deposit_creating(&PROTECTION_CUSTODY_ACCOUNT, 1));
  submit_urgent_root_action(ITEM, 6, 1);
  // Exactly half the supply cannot cancel. Even a full Pass vector cannot
  // authorize here, so the complete ballot order remains observable.
  let cast = |who, kind| Governance::cast_vote(RuntimeOrigin::signed(who), 42, ITEM, kind);
  let spare = VOTER + electorate - 1;
  let fund = |power, deposit| {
    for who in VOTER..=spare {
      drop(Balances::deposit_creating(&who, deposit));
      set_veto_vote_weight(who, power);
    }
    set_veto_total_issuance(electorate * power);
    MockExactSupply::set(Some(u128::from(electorate * power)));
  };
  fund(1, 2);
  for who in VOTER..VOTER + count {
    assert_ok!(cast(who, ProposalVoteKind::Veto));
  }
  for who in VOTER + count..spare {
    assert_ok!(cast(who, ProposalVoteKind::Pass));
  }
  let votes = || Governance::proposal_votes(42, ITEM).unwrap();
  let mut expected = votes();
  let custody = || Balances::free_balance(PROTECTION_CUSTODY_ACCOUNT);
  let mut total = u128::from(electorate); // 511 positions and the account seed.
  assert_eq!(custody(), total);
  MockProtectionTarget::set(u128::from(target));
  if target == 2 {
    // The first attempt would consume the account survival balance. After
    // funding, capture refusal must instead undo the successful transfer.
    assert_noop!(
      cast(VOTER, ProposalVoteKind::Pass),
      polkadot_sdk::sp_runtime::TokenError::NotExpendable
    );
    fund(target, 1);
    MockExactBackingAvailable::set(false);
    assert_noop!(
      cast(VOTER, ProposalVoteKind::Pass),
      Error::<Test>::ExactPassBackingUnavailable
    );
    MockExactBackingAvailable::set(true);
  }
  // Descend so each original voter replaces once. Reversing appends to the
  // tail and restores the full source without changing the next index.
  for index in (0..limit as usize).rev() {
    let mut ballot = expected.vetoes.remove(index);
    let who = ballot.account;
    assert_eq!(who, VOTER + index as u64);
    let mut position = Governance::vote_power_custody(who, 42).unwrap();
    assert_eq!(position.amount, 1);
    assert_ok!(cast(who, ProposalVoteKind::Pass));
    total += u128::from(target) - position.amount;
    position.amount = u128::from(target);
    assert_eq!(Balances::free_balance(who), 1);
    assert_eq!(custody(), total);
    assert_eq!(Governance::vote_power_custody(who, 42).unwrap(), position);
    ballot.weight = target;
    ballot.raw_power = target;
    ballot.exact_backing = Some(U256::from(target));
    expected.passes.try_push(ballot).unwrap();
    assert_eq!(votes().encode(), expected.encode());
    assert_ok!(cast(who, ProposalVoteKind::Veto));
    let mut ballot = expected.passes.pop().unwrap();
    ballot.exact_backing = None;
    expected.vetoes.try_push(ballot).unwrap();
    assert_eq!(votes().encode(), expected.encode());
    assert_eq!(Balances::free_balance(who), 1);
    assert_eq!(custody(), total);
    assert_eq!(Governance::vote_power_custody(who, 42).unwrap(), position);
    assert_eq!(
      ParticipationTotalsByAccount::<Test>::get(42, who).total_participations,
      1
    );
  }
  for peer in VOTER + count..spare {
    assert_eq!(Balances::free_balance(peer), u128::from(target));
    assert_eq!(Governance::vote_power_custody(peer, 42).unwrap().amount, 1);
  }
  assert_ok!(cast(spare, ProposalVoteKind::Pass));
  assert_eq!(custody(), total + u128::from(target));
  if target == 2 {
    // Every replacement would have one more transferable unit if admitted.
    fund(3, 1);
    MockProtectionTarget::set(3);
  }
  polkadot_sdk::frame_support::assert_storage_noop!({
    for ballot in expected.vetoes {
      assert_eq!(
        cast(ballot.account, ProposalVoteKind::Pass),
        Err(Error::<Test>::ProposalVoteSetFull.into())
      );
    }
  });
}

// Frozen value-domain fixtures: family-valid distinct accounts and legal individual
// primary power, not jointly backed public histories or physical resource prices.
fn prepare(
  invoice: bool,
) -> (
  u32,
  ProposalVotes<u64, u64, <Test as crate::Config>::MaxWinningVoteAccountsPerCall>,
) {
  let domain = if invoice { 43 } else { 7 };
  assert_ok!(Governance::submit_proposal(
    RuntimeOrigin::root(),
    domain,
    ITEM,
    DEFAULT_PROPOSER,
    ProposalCadenceMode::Ordinary,
    if invoice {
      ProposalPayloadKind::L2TreasurySpend
    } else {
      ProposalPayloadKind::L2ParameterChange
    },
    H256::default(),
  ));
  let maximum: u32 = <Test as crate::Config>::MaxWinningVoteAccountsPerCall::get();
  let power = U256::from(u128::MAX) * U256::from(7);
  set_vote_weight(VOTER, power);
  set_veto_total_issuance(100);
  let ballots = |direction: u64| {
    BoundedVec::try_from(
      (0..maximum)
        .map(|index| ProposalBallot {
          account: direction * u64::from(maximum) + u64::from(index) + 1,
          vote_epoch: 1,
          weight: power,
          raw_power: power,
        })
        .collect::<Vec<_>>(),
    )
    .unwrap()
  };
  let protection = |direction: u64| {
    BoundedVec::try_from(
      (0..maximum)
        .map(|index| crate::ProtectionBallot {
          account: direction * u64::from(maximum) + u64::from(index) + 1,
          vote_epoch: 1,
          weight: 0,
          raw_power: 0,
          exact_backing: None,
        })
        .collect::<Vec<_>>(),
    )
    .unwrap()
  };
  let votes = ProposalVotes {
    ayes: if invoice {
      BoundedVec::default()
    } else {
      ballots(0)
    },
    nays: ballots(1),
    amplifies: if invoice {
      ballots(2)
    } else {
      BoundedVec::default()
    },
    approves: if invoice {
      ballots(3)
    } else {
      BoundedVec::default()
    },
    reduces: if invoice {
      ballots(4)
    } else {
      BoundedVec::default()
    },
    vetoes: protection(5),
    passes: protection(6),
  };
  let primary = if invoice { 4 } else { 2 };
  let full = |width: usize| codec::Compact(maximum).encoded_size() + maximum as usize * width;
  assert_eq!(
    votes.encoded_size(),
    primary * full(votes.nays[0].encoded_size())
      + 2 * full(votes.passes[0].encoded_size())
      + (5 - primary)
  );
  assert!(
    Governance::current_veto_cancellation(domain, ITEM, &votes, false)
      .unwrap()
      .is_none()
  );
  (domain, votes)
}

#[test]
fn maximum_family_initial_primary_dispatch_preserves_full_wide_value() {
  for invoice in [false, true] {
    new_test_ext().execute_with(|| {
      let (domain, mut votes) = prepare(invoice);
      let target = if invoice {
        &mut votes.reduces
      } else {
        &mut votes.ayes
      };
      target.pop().unwrap();
      let before = votes.encoded_size();
      ProposalVotesByItem::<Test>::insert(domain, ITEM, votes);
      let vote = if invoice {
        ProposalVoteKind::Reduce
      } else {
        ProposalVoteKind::Aye
      };
      assert_ok!(Governance::cast_vote(
        RuntimeOrigin::signed(VOTER),
        domain,
        ITEM,
        vote
      ));
      let after = ProposalVotesByItem::<Test>::get(domain, ITEM).unwrap();
      let target = if invoice { &after.reduces } else { &after.ayes };
      assert_eq!(target.len(), 256);
      let ballot = target.last().unwrap();
      assert_eq!(ballot.account, VOTER);
      assert_eq!(ballot.weight, U256::from(u128::MAX) * U256::from(7));
      assert_eq!(ballot.raw_power, ballot.weight);
      assert_eq!(after.encoded_size(), before + ballot.encoded_size());
      assert!(ActiveProposals::<Test>::contains_key(domain, ITEM));
      assert_eq!(
        ParticipationTotalsByAccount::<Test>::get(domain, VOTER).total_participations,
        1
      );
      assert_eq!(
        Governance::proposal_vote_tally(domain, ITEM)
          .unwrap()
          .turnout_weight,
        ballot.weight * U256::from(if invoice { 4 * 256 } else { 2 * 256 })
      );
    });
  }
}

#[test]
fn maximum_family_protection_replacement_and_cancellation_dispatch_are_distinct() {
  for invoice in [false, true] {
    for (replacement, cancel) in [(false, true), (true, true), (true, false)] {
      for vote in [ProposalVoteKind::Veto, ProposalVoteKind::Pass] {
        if cancel && vote == ProposalVoteKind::Pass {
          continue;
        }
        new_test_ext().execute_with(|| {
          let (domain, mut votes) = prepare(invoice);
          let maximum: u32 = <Test as crate::Config>::MaxWinningVoteAccountsPerCall::get();
          let target = if vote == ProposalVoteKind::Veto { &mut votes.vetoes } else { &mut votes.passes };
          target.pop().unwrap();
          if replacement {
            let source = if vote == ProposalVoteKind::Veto { &mut votes.passes } else { &mut votes.vetoes };
            source.last_mut().unwrap().account = VOTER;
          }
          let before = votes.encoded_size();
          ProposalVotesByItem::<Test>::insert(domain, ITEM, &votes);
          set_veto_vote_weight(VOTER, if cancel { 100 } else { 1 });
          assert_ok!(Governance::cast_vote(RuntimeOrigin::signed(VOTER), domain, ITEM, vote));
          assert_eq!(ParticipationTotalsByAccount::<Test>::get(domain, VOTER).total_participations, u64::from(!replacement));
          assert!(System::events().iter().any(|record| matches!(
            &record.event,
            RuntimeEvent::Governance(Event::ProposalVoteCast { account, replaced_vote, .. })
              if *account == VOTER && *replaced_vote == if replacement {
                Some(if vote == ProposalVoteKind::Veto { ProposalVoteKind::Pass } else { ProposalVoteKind::Veto })
              } else { None }
          )));
          if cancel {
            assert!(!ActiveProposals::<Test>::contains_key(domain, ITEM));
            assert!(!ProposalVotesByItem::<Test>::contains_key(domain, ITEM));
            assert!(matches!(FinalizedProposals::<Test>::get(domain, ITEM).unwrap().outcome,
              FinalizedProposalOutcome::VetoCancelled { finalized_epoch: 1, veto_weight } if veto_weight == U256::from(100)));
            assert_eq!(crate::ActiveProposalIdsByDomain::<Test>::get(domain).len(), 0);
            assert_eq!(ParticipationTotalsByAccount::<Test>::get(domain, VOTER).winning_participations, 1);
          } else {
            let after = ProposalVotesByItem::<Test>::get(domain, ITEM).unwrap();
            let (target, source) = if vote == ProposalVoteKind::Veto { (&after.vetoes, &after.passes) } else { (&after.passes, &after.vetoes) };
            assert_eq!(target.len(), maximum as usize);
            assert_eq!(source.len(), (maximum - 1) as usize);
            assert_eq!(target.last().unwrap().account, VOTER);
            assert_eq!(target.last().unwrap().exact_backing, None);
            assert_eq!(after.encoded_size(), before);
            assert!(ActiveProposals::<Test>::contains_key(domain, ITEM));
            assert!(!FinalizedProposals::<Test>::contains_key(domain, ITEM));
          }
        });
      }
    }
  }
}

#[test]
fn maximum_family_full_destination_replacement_refuses_without_losing_source_ballot() {
  for invoice in [false, true] {
    for vote in [ProposalVoteKind::Veto, ProposalVoteKind::Pass] {
      new_test_ext().execute_with(|| {
        let (domain, mut votes) = prepare(invoice);
        let source = if vote == ProposalVoteKind::Veto {
          &mut votes.passes
        } else {
          &mut votes.vetoes
        };
        source.last_mut().unwrap().account = VOTER;
        ProposalVotesByItem::<Test>::insert(domain, ITEM, &votes);
        set_veto_vote_weight(VOTER, 1);
        assert_noop!(
          Governance::cast_vote(RuntimeOrigin::signed(VOTER), domain, ITEM, vote),
          Error::<Test>::ProposalVoteSetFull
        );
        assert_eq!(
          ProposalVotesByItem::<Test>::get(domain, ITEM)
            .unwrap()
            .encode(),
          votes.encode()
        );
      });
    }
  }
}

#[test]
fn maximum_family_cancellation_retention_refusal_restores_complete_vote_state() {
  for invoice in [false, true] {
    new_test_ext().execute_with(|| {
      let (domain, mut votes) = prepare(invoice);
      votes.vetoes.pop().unwrap();
      votes.passes.last_mut().unwrap().account = VOTER;
      ProposalVotesByItem::<Test>::insert(domain, ITEM, &votes);
      set_veto_vote_weight(VOTER, 100);
      let retention: u32 = <Test as crate::Config>::FinalizedProposalOutcomeRetentionEpochs::get();
      let expiry = 1 + u64::from(retention);
      let capacity: u32 = <Test as crate::Config>::MaxFinalizedProposalOutcomesPerEpoch::get();
      crate::FinalizedProposalOutcomeExpiryBuckets::<Test>::insert(
        expiry,
        BoundedVec::try_from(
          (0..capacity)
            .map(|item_id| crate::FinalizedProposalTouch {
              domain,
              item_id: item_id + 1000,
            })
            .collect::<Vec<_>>(),
        )
        .unwrap(),
      );
      assert_noop!(
        Governance::cast_vote(
          RuntimeOrigin::signed(VOTER),
          domain,
          ITEM,
          ProposalVoteKind::Veto
        ),
        Error::<Test>::FinalizedProposalOutcomeExpiryBucketFull
      );
      assert_eq!(
        ProposalVotesByItem::<Test>::get(domain, ITEM)
          .unwrap()
          .encode(),
        votes.encode()
      );
      assert!(ActiveProposals::<Test>::contains_key(domain, ITEM));
      assert!(!FinalizedProposals::<Test>::contains_key(domain, ITEM));
    });
  }
}

// This captures the complete dispatch and V1 root materialization on one original
// backend. Mock custody/lock callbacks are not production-provider evidence.
fn assert_family_dispatch_original_witness_survives_root_and_commit(invoice: bool) {
  use polkadot_sdk::sp_core::storage::StateVersion;
  use polkadot_sdk::sp_io::storage;

  for case in 0..5 {
    let prepare_case = || {
      let (domain, mut votes) = prepare(invoice);
      let vote = if case == 0 {
        if invoice {
          votes.reduces.pop().unwrap();
          ProposalVoteKind::Reduce
        } else {
          votes.ayes.pop().unwrap();
          ProposalVoteKind::Aye
        }
      } else {
        if case != 3 {
          votes.vetoes.pop().unwrap();
        }
        if case >= 2 {
          votes.passes.last_mut().unwrap().account = VOTER;
        }
        set_veto_vote_weight(VOTER, 100);
        ProposalVoteKind::Veto
      };
      ProposalVotesByItem::<Test>::insert(domain, ITEM, &votes);
      if case == 4 {
        let retention: u32 =
          <Test as crate::Config>::FinalizedProposalOutcomeRetentionEpochs::get();
        let capacity: u32 = <Test as crate::Config>::MaxFinalizedProposalOutcomesPerEpoch::get();
        crate::FinalizedProposalOutcomeExpiryBuckets::<Test>::insert(
          1 + u64::from(retention),
          BoundedVec::try_from(
            (0..capacity)
              .map(|item_id| crate::FinalizedProposalTouch {
                domain,
                item_id: item_id + 1000,
              })
              .collect::<Vec<_>>(),
          )
          .unwrap(),
        );
      }
      (domain, vote, votes.encode())
    };
    let dispatch =
      |domain, vote| Governance::cast_vote(RuntimeOrigin::signed(VOTER), domain, ITEM, vote);
    let mut plain = new_test_ext();
    plain.state_version = StateVersion::V1;
    let (domain, vote, original_votes) = plain.execute_with(prepare_case);
    plain.commit_all().unwrap();
    let original_root = plain.execute_with(|| storage::root(StateVersion::V1));
    let (parent, parent_root) = plain.into_raw_snapshot();
    assert_eq!(parent_root.as_bytes(), original_root.as_slice());
    let mut plain = polkadot_sdk::sp_io::TestExternalities::from_raw_snapshot(
      parent.clone(),
      parent_root,
      StateVersion::V1,
    );
    let plain_result = plain.execute_with(|| dispatch(domain, vote));
    let plain_root = plain.execute_with(|| storage::root(StateVersion::V1));
    plain.commit_all().unwrap();
    assert_eq!(
      plain.execute_with(|| storage::root(StateVersion::V1)),
      plain_root
    );

    let mut recorded = polkadot_sdk::sp_io::TestExternalities::from_raw_snapshot(
      parent.clone(),
      parent_root,
      StateVersion::V1,
    );
    assert_eq!(
      recorded.execute_with(|| storage::root(StateVersion::V1)),
      original_root
    );
    let ((result, root), proof) = recorded.execute_and_prove(|| {
      let result = dispatch(domain, vote);
      let root = storage::root(StateVersion::V1);
      (result, root)
    });
    assert_eq!(result, plain_result);
    assert_eq!(root, plain_root);
    // LayoutV1 externalizes this large value: the original full ballot bytes
    // must be witnessed even when dispatch deletes/replaces it or rolls back.
    assert!(proof.iter_nodes().any(|node| node == &original_votes));
    let compact = proof
      .to_compact_proof::<polkadot_sdk::sp_core::Blake2Hasher>(parent_root)
      .unwrap();
    let (decoded, decoded_root) = compact
      .to_storage_proof::<polkadot_sdk::sp_core::Blake2Hasher>(&parent_root)
      .unwrap();
    assert_eq!(decoded_root, parent_root);
    assert!(
      compact
        .to_storage_proof::<polkadot_sdk::sp_core::Blake2Hasher>(&H256::repeat_byte(99))
        .is_err()
    );
    // Retain original trie prefixes only; every replayed node value must come
    // from the compact-decoded witness, never an unrecorded parent value.
    let proof_parent = parent
      .into_iter()
      .filter_map(|(key, (value, refs))| {
        decoded
          .iter_nodes()
          .find(|node| *node == &value)
          .map(|node| (key, (node.clone(), refs)))
      })
      .collect();
    let mut replay = polkadot_sdk::sp_io::TestExternalities::from_raw_snapshot(
      proof_parent,
      decoded_root,
      StateVersion::V1,
    );
    let replay_result = replay.execute_with(|| dispatch(domain, vote));
    assert_eq!(replay_result, result);
    assert_eq!(
      replay.execute_with(|| storage::root(StateVersion::V1)),
      root
    );
    replay.commit_all().unwrap();
    assert_eq!(
      replay.execute_with(|| storage::root(StateVersion::V1)),
      root
    );
    let witness = proof.encode();
    recorded.commit_all().unwrap();
    assert_eq!(
      recorded.execute_with(|| storage::root(StateVersion::V1)),
      root
    );
    assert_eq!(proof.encode(), witness);
    recorded.execute_with(|| match case {
      0 => {
        assert_ok!(result);
        let votes = ProposalVotesByItem::<Test>::get(domain, ITEM).unwrap();
        assert_eq!(
          if invoice {
            votes.reduces.len()
          } else {
            votes.ayes.len()
          },
          256
        );
        assert_eq!(
          ParticipationTotalsByAccount::<Test>::get(domain, VOTER).total_participations,
          1
        );
      }
      1 | 2 => {
        assert_ok!(result);
        assert!(!ActiveProposals::<Test>::contains_key(domain, ITEM));
        assert!(!ProposalVotesByItem::<Test>::contains_key(domain, ITEM));
        assert_eq!(
          ParticipationTotalsByAccount::<Test>::get(domain, VOTER).winning_participations,
          1
        );
        assert_eq!(
          ParticipationTotalsByAccount::<Test>::get(domain, VOTER).total_participations,
          u64::from(case == 1)
        );
      }
      _ => {
        assert_eq!(
          result,
          Err(if case == 3 {
            Error::<Test>::ProposalVoteSetFull.into()
          } else {
            Error::<Test>::FinalizedProposalOutcomeExpiryBucketFull.into()
          })
        );
        assert_eq!(root, original_root);
        assert_eq!(
          ProposalVotesByItem::<Test>::get(domain, ITEM)
            .unwrap()
            .encode(),
          original_votes
        );
        assert!(!crate::GovernanceLocks::<Test>::contains_key(VOTER));
        assert_eq!(
          ParticipationTotalsByAccount::<Test>::get(domain, VOTER).total_participations,
          0
        );
        assert!(!FinalizedProposals::<Test>::contains_key(domain, ITEM));
      }
    });
  }
}

#[test]
fn maximum_invoice_dispatch_original_witness_survives_root_and_commit() {
  assert_family_dispatch_original_witness_survives_root_and_commit(true);
}

#[test]
fn maximum_binary_dispatch_original_witness_survives_root_and_commit() {
  assert_family_dispatch_original_witness_survives_root_and_commit(false);
}

// Root-authored reward history is built through dispatch, independently of the
// frozen ballot overapproximation. It is not production backing or signed ancestry.
#[test]
fn maximum_family_resolution_populated_history_original_witness_and_late_refusal() {
  use polkadot_sdk::{sp_core::storage::StateVersion, sp_io::storage};

  for invoice in [false, true] {
    for route in 0..3 {
      for late_refusal in [false, true] {
        let mut ext = new_test_ext();
        ext.state_version = StateVersion::V1;
        let (domain, winners, original_votes, original_history) = ext.execute_with(|| {
          let (domain, mut votes) = prepare(invoice);
          // Preserve full Binary geometry while making Aye pass deterministically.
          if !invoice {
            for ballot in &mut votes.nays {
              ballot.weight = U256::one();
              ballot.raw_power = U256::one();
            }
          }
          let winners: BoundedVec<_, <Test as crate::Config>::MaxWinningVoteAccountsPerCall> =
            (if invoice { &votes.reduces } else { &votes.ayes })
              .iter()
              .map(|ballot| ballot.account)
              .collect::<Vec<_>>()
              .try_into()
              .unwrap();
          ProposalVotesByItem::<Test>::insert(domain, ITEM, &votes);
          let lookback: u32 = <Test as crate::Config>::WinningVoteLookbackEpochs::get();
          let account_cap: u16 = <Test as crate::Config>::MaxWinningVotesPerEpoch::get();
          let account_cap = u32::from(account_cap);
          let resolution_cap: u32 =
            <Test as crate::Config>::MaxWinningVoteResolutionItemsPerEpoch::get();
          for epoch in 1..=lookback {
            System::set_block_number(u64::from(epoch));
            let occupied = resolution_cap
              - if epoch == lookback {
                1 + u32::from(late_refusal)
              } else {
                0
              };
            for index in 0..occupied {
              let accounts = if index < account_cap - u32::from(epoch == lookback) {
                winners.clone()
              } else {
                BoundedVec::default()
              };
              assert_ok!(Governance::record_winning_vote_batch(
                RuntimeOrigin::root(),
                domain,
                1000 + epoch * resolution_cap + index,
                accounts
              ));
            }
          }
          if late_refusal {
            // Only the last winner is full: refusal follows all preceding updates.
            assert_ok!(Governance::record_winning_vote(
              RuntimeOrigin::root(),
              domain,
              2000,
              *winners.last().unwrap()
            ));
          }
          let original_history = vec![
            crate::WinningVoteResolutionWindows::<Test>::get(domain)
              .unwrap()
              .encode(),
            crate::WinningVoteWindows::<Test>::get(domain, winners[0])
              .unwrap()
              .encode(),
            crate::WinningVoteWindows::<Test>::get(domain, *winners.last().unwrap())
              .unwrap()
              .encode(),
          ];
          (domain, winners, votes.encode(), original_history)
        });
        ext.commit_all().unwrap();
        let original_root = ext.execute_with(|| storage::root(StateVersion::V1));
        let (parent, parent_root) = ext.into_raw_snapshot();
        let mut ext = polkadot_sdk::sp_io::TestExternalities::from_raw_snapshot(
          parent.clone(),
          parent_root,
          StateVersion::V1,
        );
        let dispatch = || match route {
          0 => Governance::resolve_proposal_from_votes(RuntimeOrigin::root(), domain, ITEM),
          1 => Governance::force_resolve_proposal_from_votes(RuntimeOrigin::root(), domain, ITEM),
          _ => Governance::resolve_proposal(RuntimeOrigin::root(), domain, ITEM, winners.clone()),
        };
        let ((result, root), proof) = ext.execute_and_prove(|| {
          let result = dispatch();
          (result, storage::root(StateVersion::V1))
        });
        if late_refusal {
          assert_eq!(result, Err(Error::<Test>::EpochVoteCapReached.into()));
          assert_eq!(root, original_root);
        } else {
          assert_ok!(result);
          ext.execute_with(|| {
            let lookback: u32 = <Test as crate::Config>::WinningVoteLookbackEpochs::get();
            let account_cap: u16 = <Test as crate::Config>::MaxWinningVotesPerEpoch::get();
            let account_cap = u32::from(account_cap);
            assert!(!ActiveProposals::<Test>::contains_key(domain, ITEM));
            assert!(!ProposalVotesByItem::<Test>::contains_key(domain, ITEM));
            assert_eq!(
              crate::ProposalWinningPrimaryOptionByItem::<Test>::get(domain, ITEM),
              Some(if invoice {
                ProposalPrimaryTrackOption::Reduce
              } else {
                ProposalPrimaryTrackOption::Aye
              })
            );
            for account in &winners {
              let window = crate::WinningVoteWindows::<Test>::get(domain, account).unwrap();
              assert_eq!(window.rolling_sum, lookback * account_cap);
              assert!(
                window
                  .epochs
                  .iter()
                  .all(|slot| slot.item_ids.len() == account_cap as usize)
              );
              assert_eq!(
                ParticipationTotalsByAccount::<Test>::get(domain, account).winning_participations,
                u64::from(lookback * account_cap)
              );
            }
            let window = crate::WinningVoteResolutionWindows::<Test>::get(domain).unwrap();
            let resolution_cap: u32 =
              <Test as crate::Config>::MaxWinningVoteResolutionItemsPerEpoch::get();
            assert!(
              window
                .epochs
                .iter()
                .all(|slot| slot.item_ids.len() == resolution_cap as usize)
            );
          });
        }
        assert!(proof.iter_nodes().any(|node| node == &original_votes));
        for value in &original_history {
          assert!(proof.iter_nodes().any(|node| node == value));
        }
        let compact = proof
          .to_compact_proof::<polkadot_sdk::sp_core::Blake2Hasher>(parent_root)
          .unwrap();
        let (decoded, decoded_root) = compact
          .to_storage_proof::<polkadot_sdk::sp_core::Blake2Hasher>(&parent_root)
          .unwrap();
        let proof_parent = parent
          .into_iter()
          .filter_map(|(key, (value, refs))| {
            decoded
              .iter_nodes()
              .find(|node| *node == &value)
              .map(|node| (key, (node.clone(), refs)))
          })
          .collect();
        let mut replay = polkadot_sdk::sp_io::TestExternalities::from_raw_snapshot(
          proof_parent,
          decoded_root,
          StateVersion::V1,
        );
        assert_eq!(replay.execute_with(dispatch), result);
        assert_eq!(
          replay.execute_with(|| storage::root(StateVersion::V1)),
          root
        );
        replay.commit_all().unwrap();
        assert_eq!(
          replay.execute_with(|| storage::root(StateVersion::V1)),
          root
        );
        ext.commit_all().unwrap();
        assert_eq!(ext.execute_with(|| storage::root(StateVersion::V1)), root);
      }
    }
  }
}

#[test]
fn maximum_family_resolution_dispatch_preserves_invoice_tie_rule_and_binary_rejection() {
  for invoice in [false, true] {
    new_test_ext().execute_with(|| {
      let (domain, votes) = prepare(invoice);
      ProposalVotesByItem::<Test>::insert(domain, ITEM, votes);
      System::set_block_number(3);
      assert_ok!(Governance::resolve_proposal_from_votes(
        RuntimeOrigin::root(),
        domain,
        ITEM
      ));
      assert!(!ActiveProposals::<Test>::contains_key(domain, ITEM));
      assert!(!ProposalVotesByItem::<Test>::contains_key(domain, ITEM));
      let result = FinalizedProposals::<Test>::get(domain, ITEM).unwrap();
      if invoice {
        assert!(matches!(
          result.outcome,
          FinalizedProposalOutcome::Approved { .. }
        ));
        assert_eq!(
          crate::ProposalWinningPrimaryOptionByItem::<Test>::get(domain, ITEM),
          Some(ProposalPrimaryTrackOption::Reduce)
        );
        for account in 4 * 256 + 1..=5 * 256 {
          assert_eq!(
            ParticipationTotalsByAccount::<Test>::get(domain, account).winning_participations,
            1
          );
        }
      } else {
        assert!(matches!(
          result.outcome,
          FinalizedProposalOutcome::Rejected {
            reason: ProposalRejectionReason::VoteTie,
            ..
          }
        ));
      }
    });
  }
}
