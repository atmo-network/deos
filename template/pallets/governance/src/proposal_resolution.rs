use crate::*;

use crate::U256;
use alloc::{collections::BTreeSet, vec::Vec};
use frame::prelude::*;
use polkadot_sdk::frame_support::transactional;
use polkadot_sdk::sp_runtime::Perbill;

// Preserve Perbill floor rounding without narrowing raw voting power.
fn primary_approval(numerator: U256, denominator: U256) -> Perbill {
  Perbill::from_parts(((numerator * U256::from(1_000_000_000u64)) / denominator).low_u32())
}

/// Core policy outcome for a proposal given its vote weights.
/// This is the single source of truth for turnout, tie, approval, and winner selection.
#[derive(Debug, PartialEq)]
pub(crate) enum CoreResolutionOutcome {
  Rejected(ProposalRejectionReason),
  Passing(ProposalPrimaryTrackOption),
}

enum UrgentDecision {
  NotAuthorized,
  Authorized(UrgentAuthorization),
  ExactUnavailable(ExactUrgencyUnavailable),
}

impl<T: Config> Pallet<T> {
  /// Returns an empty proposal votes struct with all directions defaulted.
  fn empty_proposal_votes()
  -> ProposalVotes<T::AccountId, T::Epoch, T::MaxWinningVoteAccountsPerCall> {
    ProposalVotes {
      ayes: BoundedVec::default(),
      nays: BoundedVec::default(),
      amplifies: BoundedVec::default(),
      approves: BoundedVec::default(),
      reduces: BoundedVec::default(),
      vetoes: BoundedVec::default(),
      passes: BoundedVec::default(),
    }
  }

  /// Projects a winner bounded vec from an iterator of ballots.
  fn project_winners(
    ballots: impl Iterator<Item = ProposalBallot<T::AccountId, T::Epoch>>,
  ) -> Result<BoundedVec<T::AccountId, T::MaxWinningVoteAccountsPerCall>, DispatchError> {
    let mut winners = BoundedVec::default();
    for ballot in ballots {
      winners
        .try_push(ballot.account)
        .map_err(|_| Error::<T>::ProposalVoteSetFull)?;
    }
    Ok(winners)
  }

  /// Checks whether the given account has already cast an ordinary-track vote.
  fn ordinary_track_contains_account(
    votes: &ProposalVotes<T::AccountId, T::Epoch, T::MaxWinningVoteAccountsPerCall>,
    account: &T::AccountId,
  ) -> bool {
    Self::proposal_ballots_contain_account(&votes.ayes, account)
      || Self::proposal_ballots_contain_account(&votes.nays, account)
      || Self::proposal_ballots_contain_account(&votes.amplifies, account)
      || Self::proposal_ballots_contain_account(&votes.approves, account)
      || Self::proposal_ballots_contain_account(&votes.reduces, account)
  }

  /// Checks whether the given account has already cast a veto-track vote.
  fn veto_track_contains_account(
    votes: &ProposalVotes<T::AccountId, T::Epoch, T::MaxWinningVoteAccountsPerCall>,
    account: &T::AccountId,
  ) -> bool {
    votes
      .vetoes
      .iter() // deos-bypass: bounded-iter — both protection vectors are capped per proposal
      .chain(&votes.passes)
      .any(|ballot| ballot.account == *account)
  }

  /// Shared storage cleanup for terminal proposal states.
  /// Returns the proposer account and decremented domain occupancy.
  fn remove_active_proposal_storage(
    domain: T::DomainId,
    item_id: T::WinningVoteItemId,
    remove_pending_enactment: bool,
    remove_winning_option: bool,
  ) -> Result<(Option<T::AccountId>, u32), DispatchError> {
    ActiveProposals::<T>::remove(domain, item_id);
    ProposalConfirmStartedAt::<T>::remove(domain, item_id);
    ProposalUrgentAuthorizedAt::<T>::remove(domain, item_id);
    ProposalMaturityReservedAt::<T>::remove(domain, item_id);
    if remove_pending_enactment {
      ProposalPendingEnactmentAt::<T>::remove(domain, item_id);
    }
    if remove_winning_option {
      ProposalWinningPrimaryOptionByItem::<T>::remove(domain, item_id);
    }
    let proposer = ProposalAuthorsByItem::<T>::take(domain, item_id);
    let active_count = Self::remove_active_proposal_id(domain, item_id)?;
    ProposalVotesByItem::<T>::remove(domain, item_id);
    Ok((proposer, active_count))
  }

  /// Attempts to schedule pending enactment, or executes immediately if no delay is needed.
  fn resolve_enactment_or_execute(
    domain: T::DomainId,
    item_id: T::WinningVoteItemId,
    current_epoch: T::Epoch,
    winner_count: u32,
    urgent_authorized: bool,
  ) -> DispatchResult {
    let enactment_scheduled = if urgent_authorized {
      ProposalPendingEnactmentAt::<T>::remove(domain, item_id);
      false
    } else {
      Self::schedule_pending_enactment_if_needed(domain, item_id, current_epoch)?
    };
    if !enactment_scheduled {
      Self::maybe_execute_proposal_payload(
        domain,
        item_id,
        current_epoch,
        winner_count,
        current_epoch,
      )?;
    }
    if ProposalPendingEnactmentAt::<T>::get(domain, item_id).is_none()
      && matches!(
        FinalizedProposals::<T>::get(domain, item_id).map(|record| record.outcome),
        Some(FinalizedProposalOutcome::Approved {
          enactment: ProposalEnactmentOutcome::NotAttempted,
          ..
        })
      )
    {
      Self::admit_pending_enactment(domain, item_id, current_epoch)?;
    }
    Ok(())
  }

  #[transactional]
  pub fn cast_active_proposal_vote(
    domain: T::DomainId,
    item_id: T::WinningVoteItemId,
    account: T::AccountId,
    vote: ProposalVoteKind,
  ) -> DispatchResult {
    let proposal =
      ActiveProposals::<T>::get(domain, item_id).ok_or(Error::<T>::ProposalNotActive)?;
    let vote_lock_until =
      Self::proposal_governance_lock_until(domain, item_id, proposal.submitted_epoch)?;
    let current_epoch = T::EpochProvider::current_epoch();
    let protection_close_epoch = Self::proposal_protection_close_epoch(proposal.submitted_epoch)?;
    let payload_kind = ProposalMetadataByItem::<T>::get(domain, item_id)
      .ok_or(Error::<T>::ProposalNotActive)?
      .payload_kind;
    let primary_track_family = T::ProposalPrimaryTrackFamilyProvider::family(domain, payload_kind);
    let exact_unanimity =
      T::ProposalUrgentPolicyProvider::requires_exact_unanimity(domain, payload_kind);
    let capture_exact_pass = vote == ProposalVoteKind::Pass && exact_unanimity;
    let (
      aye_count,
      nay_count,
      veto_count,
      pass_count,
      replaced_vote,
      immediate_cancellation,
      urgent_decision,
      is_first_participation,
    ) = ProposalVotesByItem::<T>::try_mutate(
      domain,
      item_id,
      |maybe_votes| -> Result<
        (
          u32,
          u32,
          u32,
          u32,
          Option<ProposalVoteKind>,
          Option<VetoCancellation>,
          UrgentDecision,
          bool,
        ),
        DispatchError,
      > {
        let mut votes = maybe_votes.take().unwrap_or(Self::empty_proposal_votes());
        let ordinary_track_vote_exists = Self::ordinary_track_contains_account(&votes, &account);
        let veto_track_vote_exists = Self::veto_track_contains_account(&votes, &account);
        let is_first_participation = !ordinary_track_vote_exists && !veto_track_vote_exists;
        let mut replaced_vote = None;
        match vote {
          ProposalVoteKind::Aye => {
            ensure!(
              primary_track_family == crate::ProposalPrimaryTrackFamily::Binary,
              Error::<T>::ProposalVoteKindNotAllowedForPrimaryTrackFamily
            );
            ensure!(
              current_epoch
                >= Self::proposal_effective_primary_open_epoch(
                  domain,
                  item_id,
                  proposal.submitted_epoch,
                )?,
              Error::<T>::ProposalPrimaryTrackNotOpen
            );
            ensure!(
              !ordinary_track_vote_exists,
              Error::<T>::ProposalVoteAlreadyCast
            );
            let ballot =
              Self::ordinary_proposal_ballot(domain, item_id, &proposal, current_epoch, &account)?;
            votes
              .ayes
              .try_push(ballot)
              .map_err(|_| Error::<T>::ProposalVoteSetFull)?;
          }
          ProposalVoteKind::Nay => {
            ensure!(
              current_epoch
                >= Self::proposal_effective_primary_open_epoch(
                  domain,
                  item_id,
                  proposal.submitted_epoch,
                )?,
              Error::<T>::ProposalPrimaryTrackNotOpen
            );
            ensure!(
              !ordinary_track_vote_exists,
              Error::<T>::ProposalVoteAlreadyCast
            );
            let ballot =
              Self::ordinary_proposal_ballot(domain, item_id, &proposal, current_epoch, &account)?;
            votes
              .nays
              .try_push(ballot)
              .map_err(|_| Error::<T>::ProposalVoteSetFull)?;
          }
          ProposalVoteKind::Amplify => {
            ensure!(
              primary_track_family == crate::ProposalPrimaryTrackFamily::Invoice,
              Error::<T>::ProposalVoteKindNotAllowedForPrimaryTrackFamily
            );
            ensure!(
              current_epoch
                >= Self::proposal_effective_primary_open_epoch(
                  domain,
                  item_id,
                  proposal.submitted_epoch,
                )?,
              Error::<T>::ProposalPrimaryTrackNotOpen
            );
            ensure!(
              !ordinary_track_vote_exists,
              Error::<T>::ProposalVoteAlreadyCast
            );
            let ballot =
              Self::ordinary_proposal_ballot(domain, item_id, &proposal, current_epoch, &account)?;
            votes
              .amplifies
              .try_push(ballot)
              .map_err(|_| Error::<T>::ProposalVoteSetFull)?;
          }
          ProposalVoteKind::Approve => {
            ensure!(
              primary_track_family == crate::ProposalPrimaryTrackFamily::Invoice,
              Error::<T>::ProposalVoteKindNotAllowedForPrimaryTrackFamily
            );
            ensure!(
              current_epoch
                >= Self::proposal_effective_primary_open_epoch(
                  domain,
                  item_id,
                  proposal.submitted_epoch,
                )?,
              Error::<T>::ProposalPrimaryTrackNotOpen
            );
            ensure!(
              !ordinary_track_vote_exists,
              Error::<T>::ProposalVoteAlreadyCast
            );
            let ballot =
              Self::ordinary_proposal_ballot(domain, item_id, &proposal, current_epoch, &account)?;
            votes
              .approves
              .try_push(ballot)
              .map_err(|_| Error::<T>::ProposalVoteSetFull)?;
          }
          ProposalVoteKind::Reduce => {
            ensure!(
              primary_track_family == crate::ProposalPrimaryTrackFamily::Invoice,
              Error::<T>::ProposalVoteKindNotAllowedForPrimaryTrackFamily
            );
            ensure!(
              current_epoch
                >= Self::proposal_effective_primary_open_epoch(
                  domain,
                  item_id,
                  proposal.submitted_epoch,
                )?,
              Error::<T>::ProposalPrimaryTrackNotOpen
            );
            ensure!(
              !ordinary_track_vote_exists,
              Error::<T>::ProposalVoteAlreadyCast
            );
            let ballot =
              Self::ordinary_proposal_ballot(domain, item_id, &proposal, current_epoch, &account)?;
            votes
              .reduces
              .try_push(ballot)
              .map_err(|_| Error::<T>::ProposalVoteSetFull)?;
          }
          ProposalVoteKind::Veto => {
            ensure!(
              !Self::proposal_protection_track_is_closed(current_epoch, protection_close_epoch,),
              Error::<T>::ProposalProtectionTrackClosed
            );
            if let Some(position) = votes
              .passes
              .iter() // deos-bypass: bounded-iter — MaxVotesPerProposal ballots
              .position(|existing| existing.account == account)
            {
              votes.passes.remove(position);
              replaced_vote = Some(ProposalVoteKind::Pass);
            } else {
              ensure!(
                !votes
                  .vetoes
                  .iter() // deos-bypass: bounded-iter — MaxVotesPerProposal ballots
                  .any(|existing| existing.account == account),
                Error::<T>::ProposalVoteAlreadyCast
              );
            }
            let ballot = Self::protection_proposal_ballot(
              domain,
              item_id,
              &proposal,
              current_epoch,
              protection_close_epoch,
              &account,
            );
            votes
              .vetoes
              .try_push(ballot)
              .map_err(|_| Error::<T>::ProposalVoteSetFull)?;
          }
          ProposalVoteKind::Pass => {
            ensure!(
              !Self::proposal_protection_track_is_closed(current_epoch, protection_close_epoch,),
              Error::<T>::ProposalProtectionTrackClosed
            );
            if let Some(position) = votes
              .vetoes
              .iter() // deos-bypass: bounded-iter — MaxVotesPerProposal ballots
              .position(|existing| existing.account == account)
            {
              votes.vetoes.remove(position);
              replaced_vote = Some(ProposalVoteKind::Veto);
            } else {
              ensure!(
                !votes
                  .passes
                  .iter() // deos-bypass: bounded-iter — MaxVotesPerProposal ballots
                  .any(|existing| existing.account == account),
                Error::<T>::ProposalVoteAlreadyCast
              );
            }
            let ballot = Self::protection_proposal_ballot(
              domain,
              item_id,
              &proposal,
              current_epoch,
              protection_close_epoch,
              &account,
            );
            votes
              .passes
              .try_push(ballot)
              .map_err(|_| Error::<T>::ProposalVoteSetFull)?;
          }
        }
        let aye_count = votes.ayes.len() as u32;
        let nay_count = votes.nays.len() as u32;
        let veto_count = votes.vetoes.len() as u32;
        let pass_count = votes.passes.len() as u32;
        let immediate_cancellation =
          Self::current_veto_cancellation(domain, item_id, &votes, false)?;
        if capture_exact_pass {
          let (lock_id, amount) = Self::update_vote_power_custody(
            domain,
            ProposalTrackFamily::Veto,
            &account,
            vote_lock_until,
          )?
          .ok_or(Error::<T>::ExactPassBackingUnavailable)?;
          let exact = T::VotePowerCustody::exact_protection_backing(domain, lock_id, amount)
            .ok_or(Error::<T>::ExactPassBackingUnavailable)?;
          votes
            .passes
            .last_mut()
            .ok_or(Error::<T>::ExactPassBackingUnavailable)?
            .exact_backing = Some(exact);
        }
        let urgent_decision = if immediate_cancellation.is_none() {
          Self::current_urgent_authorization(
            domain,
            item_id,
            payload_kind,
            exact_unanimity,
            &votes,
          )?
        } else {
          UrgentDecision::NotAuthorized
        };
        *maybe_votes = Some(votes);
        Ok((
          aye_count,
          nay_count,
          veto_count,
          pass_count,
          replaced_vote,
          immediate_cancellation,
          urgent_decision,
          is_first_participation,
        ))
      },
    )?;
    let track = if matches!(vote, ProposalVoteKind::Veto | ProposalVoteKind::Pass) {
      ProposalTrackFamily::Veto
    } else {
      ProposalTrackFamily::Ordinary
    };
    if !capture_exact_pass {
      Self::update_vote_power_custody(domain, track, &account, vote_lock_until)?;
    }
    Self::extend_governance_lock(account.clone(), vote_lock_until);
    if is_first_participation {
      Self::note_total_participation(domain, &account)?;
    }
    Self::deposit_event(Event::ProposalVoteCast {
      domain,
      item_id,
      account,
      vote,
      replaced_vote,
      vote_epoch: current_epoch,
      aye_count,
      nay_count,
      veto_count,
      pass_count,
    });
    if let Some(cancellation) = immediate_cancellation {
      return Self::veto_cancel_active_proposal(domain, item_id, cancellation);
    }
    match urgent_decision {
      UrgentDecision::Authorized(authorization) => {
        Self::authorize_urgent_fast_track(domain, item_id, current_epoch, authorization);
        if authorization.execute_immediately {
          return Self::resolve_active_proposal_without_winners(domain, item_id);
        }
      }
      UrgentDecision::ExactUnavailable(reason) => {
        Self::deposit_event(Event::ProposalExactUrgencyUnavailable {
          domain,
          item_id,
          reason,
        });
      }
      UrgentDecision::NotAuthorized => {}
    }
    // Reset confirm timer if a new vote changes the passing state during confirm
    if !T::ProposalConfirmPeriod::get().is_zero()
      && ProposalConfirmStartedAt::<T>::contains_key(domain, item_id)
    {
      match Self::proposal_resolution_state(domain, item_id) {
        Some(ProposalResolutionState::Confirming { .. }) => {
          // Still passing — keep confirm timer running
        }
        _ => {
          // No longer passing — reset confirm, re-schedule maturity
          let reset_epoch = T::EpochProvider::current_epoch();
          ProposalConfirmStartedAt::<T>::remove(domain, item_id);
          let next_epoch = Self::add_epochs(reset_epoch, 1u32.into())?;
          Self::schedule_proposal_maturity_at(next_epoch, domain, item_id)?;
          Self::deposit_event(Event::ProposalConfirmReset {
            domain,
            item_id,
            epoch: reset_epoch,
          });
        }
      }
    }
    Ok(())
  }

  pub(crate) fn proposal_vote_context(
    item_id: T::WinningVoteItemId,
    submitted_epoch: T::Epoch,
    current_epoch: T::Epoch,
    maturity_epoch: T::Epoch,
    vote_epoch: T::Epoch,
  ) -> crate::ProposalVoteContext<T::WinningVoteItemId, T::Epoch> {
    crate::ProposalVoteContext {
      item_id,
      current_epoch,
      submitted_epoch,
      maturity_epoch,
      vote_epoch,
    }
  }

  /// Governance lock horizon for ballots on one proposal. Urgent resolution executes without the
  /// enactment delay, so an urgent proposal locks its ballots only until the urgent primary close,
  /// the same epoch its payload may enact. Ballots cast before urgent authorization keep the longer
  /// ordinary horizon; the asymmetry is deliberate and never releases power before the primary close.
  pub(crate) fn proposal_governance_lock_until(
    domain: T::DomainId,
    item_id: T::WinningVoteItemId,
    submitted_epoch: T::Epoch,
  ) -> Result<T::Epoch, DispatchError> {
    let primary_close_epoch =
      Self::proposal_effective_primary_close_epoch(domain, item_id, submitted_epoch)?;
    if ProposalUrgentAuthorizedAt::<T>::contains_key(domain, item_id) {
      return Ok(primary_close_epoch);
    }
    Self::add_epochs(primary_close_epoch, T::ProposalEnactmentDelay::get())
  }

  fn update_vote_power_custody(
    domain: T::DomainId,
    track: ProposalTrackFamily,
    account: &T::AccountId,
    lock_until: T::Epoch,
  ) -> Result<Option<(T::VotePowerLockId, BalanceOf<T>)>, DispatchError> {
    let Some(lock_id) = T::VotePowerCustody::lock_id(domain, track) else {
      return Ok(None);
    };
    let previous = VotePowerCustodyByAccount::<T>::get(account, lock_id);
    let previous_amount = previous
      .as_ref()
      .map(|position| position.amount)
      .unwrap_or_default();
    let target = T::VotePowerCustody::target_amount(domain, track, account, previous_amount)?;
    ensure!(
      target >= previous_amount,
      Error::<T>::VotePowerCustodyTargetDecreased
    );
    let additional = target
      .checked_sub(&previous_amount)
      .ok_or(Error::<T>::VotePowerCustodyTargetDecreased)?;
    if !additional.is_zero() {
      T::VotePowerCustody::lock(account, lock_id, additional)?;
    }
    let new_lock_until = previous
      .as_ref()
      .map(|position| position.lock_until.max(lock_until))
      .unwrap_or(lock_until);
    if target.is_zero() {
      return Ok(None);
    }
    VotePowerCustodyByAccount::<T>::insert(
      account,
      lock_id,
      VotePowerCustodyPosition {
        amount: target,
        lock_until: new_lock_until,
      },
    );
    Self::deposit_event(Event::VotePowerCustodyUpdated {
      account: account.clone(),
      lock_id,
      previous_amount,
      new_amount: target,
      lock_until: new_lock_until,
    });
    Ok(Some((lock_id, target)))
  }

  fn extend_governance_lock(account: T::AccountId, lock_until: T::Epoch) {
    let previous_lock_until = GovernanceLocks::<T>::get(&account).map(|lock| lock.lock_until);
    if previous_lock_until.is_some_and(|previous| previous >= lock_until) {
      return;
    }
    GovernanceLocks::<T>::insert(&account, GovernanceLock { lock_until });
    Self::deposit_event(Event::GovernanceLockExtended {
      account,
      previous_lock_until,
      new_lock_until: lock_until,
    });
  }

  fn ordinary_proposal_ballot(
    domain: T::DomainId,
    item_id: T::WinningVoteItemId,
    proposal: &ActiveProposal<T::Epoch>,
    current_epoch: T::Epoch,
    account: &T::AccountId,
  ) -> Result<ProposalBallot<T::AccountId, T::Epoch>, DispatchError> {
    let primary_open_epoch =
      Self::proposal_effective_primary_open_epoch(domain, item_id, proposal.submitted_epoch)?;
    let primary_close_epoch =
      Self::proposal_effective_primary_close_epoch(domain, item_id, proposal.submitted_epoch)?;
    ensure!(
      current_epoch < primary_close_epoch,
      Error::<T>::ProposalPrimaryTrackNotOpen
    );
    let context = Self::proposal_vote_context(
      item_id,
      primary_open_epoch,
      current_epoch,
      primary_close_epoch,
      current_epoch,
    );
    let weight = T::ProposalVoteWeightProvider::vote_weight(domain, &context, account);
    Ok(ProposalBallot {
      account: account.clone(),
      vote_epoch: current_epoch,
      weight,
      raw_power: weight,
    })
  }

  fn protection_proposal_ballot(
    domain: T::DomainId,
    item_id: T::WinningVoteItemId,
    proposal: &ActiveProposal<T::Epoch>,
    current_epoch: T::Epoch,
    protection_close_epoch: T::Epoch,
    account: &T::AccountId,
  ) -> ProtectionBallot<T::AccountId, T::Epoch> {
    let context = Self::proposal_vote_context(
      item_id,
      proposal.submitted_epoch,
      current_epoch,
      protection_close_epoch,
      current_epoch,
    );
    ProtectionBallot {
      account: account.clone(),
      vote_epoch: current_epoch,
      weight: T::VetoVotePowerProvider::vote_weight(domain, &context, account),
      raw_power: T::VetoVotePowerProvider::raw_vote_weight(domain, account),
      exact_backing: None,
    }
  }

  pub(crate) fn proposal_ordinary_weighting_window(
    domain: T::DomainId,
    item_id: T::WinningVoteItemId,
  ) -> Option<(T::Epoch, T::Epoch, T::Epoch)> {
    let proposal = ActiveProposals::<T>::get(domain, item_id)?;
    let current_epoch = T::EpochProvider::current_epoch();
    let primary_open_epoch =
      Self::proposal_effective_primary_open_epoch(domain, item_id, proposal.submitted_epoch)
        .ok()?;
    let primary_close_epoch =
      Self::proposal_effective_primary_close_epoch(domain, item_id, proposal.submitted_epoch)
        .ok()?;
    Some((current_epoch, primary_open_epoch, primary_close_epoch))
  }

  pub(crate) fn proposal_protection_weighting_window(
    domain: T::DomainId,
    item_id: T::WinningVoteItemId,
  ) -> Option<(T::Epoch, T::Epoch, T::Epoch)> {
    let proposal = ActiveProposals::<T>::get(domain, item_id)?;
    let current_epoch = T::EpochProvider::current_epoch();
    let protection_close_epoch =
      Self::proposal_protection_close_epoch(proposal.submitted_epoch).ok()?;
    Some((
      current_epoch,
      proposal.submitted_epoch,
      protection_close_epoch,
    ))
  }

  pub(crate) fn proposal_vote_weight_sum(
    domain: T::DomainId,
    item_id: T::WinningVoteItemId,
    current_epoch: T::Epoch,
    submitted_epoch: T::Epoch,
    maturity_epoch: T::Epoch,
    ballots: &BoundedVec<ProposalBallot<T::AccountId, T::Epoch>, T::MaxWinningVoteAccountsPerCall>,
  ) -> Result<U256, DispatchError> {
    let _ = (
      domain,
      item_id,
      current_epoch,
      submitted_epoch,
      maturity_epoch,
    );
    ballots.iter().try_fold(U256::zero(), |total, ballot| {
      total
        .checked_add(ballot.weight)
        .ok_or(Error::<T>::ProposalVoteTallyOverflow.into())
    })
  }

  pub(crate) fn proposal_veto_weight_sum(
    domain: T::DomainId,
    item_id: T::WinningVoteItemId,
    current_epoch: T::Epoch,
    submitted_epoch: T::Epoch,
    maturity_epoch: T::Epoch,
    ballots: &BoundedVec<
      ProtectionBallot<T::AccountId, T::Epoch>,
      T::MaxWinningVoteAccountsPerCall,
    >,
  ) -> Result<U256, DispatchError> {
    let _ = (
      domain,
      item_id,
      current_epoch,
      submitted_epoch,
      maturity_epoch,
    );
    ballots.iter().try_fold(U256::zero(), |total, ballot| {
      total
        .checked_add(U256::from(ballot.weight))
        .ok_or(Error::<T>::ProposalVoteTallyOverflow.into())
    })
  }

  pub(crate) fn proposal_raw_protection_weight_sum(
    domain: T::DomainId,
    ballots: &BoundedVec<
      ProtectionBallot<T::AccountId, T::Epoch>,
      T::MaxWinningVoteAccountsPerCall,
    >,
  ) -> Result<U256, DispatchError> {
    let _ = domain;
    ballots.iter().try_fold(U256::zero(), |total, ballot| {
      total
        .checked_add(U256::from(ballot.raw_power))
        .ok_or(Error::<T>::ProposalVoteTallyOverflow.into())
    })
  }

  pub(crate) fn proposal_raw_veto_weight_sum(
    domain: T::DomainId,
    ballots: &BoundedVec<
      ProtectionBallot<T::AccountId, T::Epoch>,
      T::MaxWinningVoteAccountsPerCall,
    >,
  ) -> Result<U256, DispatchError> {
    Self::proposal_raw_protection_weight_sum(domain, ballots)
  }

  pub(crate) fn proposal_veto_track_weights(
    domain: T::DomainId,
    item_id: T::WinningVoteItemId,
    current_epoch: T::Epoch,
    submitted_epoch: T::Epoch,
    maturity_epoch: T::Epoch,
    votes: &ProposalVotes<T::AccountId, T::Epoch, T::MaxWinningVoteAccountsPerCall>,
  ) -> Result<(U256, U256), DispatchError> {
    Ok((
      Self::proposal_veto_weight_sum(
        domain,
        item_id,
        current_epoch,
        submitted_epoch,
        maturity_epoch,
        &votes.vetoes,
      )?,
      Self::proposal_veto_weight_sum(
        domain,
        item_id,
        current_epoch,
        submitted_epoch,
        maturity_epoch,
        &votes.passes,
      )?,
    ))
  }

  pub(crate) fn proposal_protection_track_is_closed(
    current_epoch: T::Epoch,
    protection_close_epoch: T::Epoch,
  ) -> bool {
    current_epoch >= protection_close_epoch
  }

  pub(crate) fn veto_weight_strictly_exceeds_threshold(
    veto_weight: U256,
    total_veto_issuance: U256,
  ) -> bool {
    if veto_weight == U256::zero() || total_veto_issuance == U256::zero() {
      return false;
    }
    let threshold_parts = U256::from(T::ProposalVetoThreshold::get().deconstruct());
    let veto_parts = veto_weight * U256::from(1_000_000_000u64);
    let threshold_weight = total_veto_issuance * threshold_parts;
    veto_parts > threshold_weight
  }

  pub(crate) fn veto_weight_meets_minimum_turnout(
    veto_weight: U256,
    total_veto_issuance: U256,
  ) -> bool {
    if veto_weight == U256::zero() || total_veto_issuance == U256::zero() {
      return false;
    }
    let threshold_parts = U256::from(T::ProposalVetoMinimumVetoTurnout::get().deconstruct());
    if threshold_parts == U256::zero() {
      return true;
    }
    let veto_parts = veto_weight * U256::from(1_000_000_000u64);
    let threshold_weight = total_veto_issuance * threshold_parts;
    veto_parts >= threshold_weight
  }

  pub(crate) fn pass_weight_meets_fast_track_threshold(
    pass_weight: U256,
    total_protection_supply: U256,
  ) -> bool {
    if pass_weight == U256::zero() || total_protection_supply == U256::zero() {
      return false;
    }
    let threshold = T::ProposalFastTrackPassThreshold::get();
    if threshold == Perbill::one() {
      return pass_weight == total_protection_supply;
    }
    let threshold_parts = U256::from(threshold.deconstruct());
    let pass_parts = pass_weight * U256::from(1_000_000_000u64);
    let threshold_weight = total_protection_supply * threshold_parts;
    pass_parts > threshold_weight
  }

  pub(crate) fn current_veto_cancellation(
    domain: T::DomainId,
    item_id: T::WinningVoteItemId,
    votes: &ProposalVotes<T::AccountId, T::Epoch, T::MaxWinningVoteAccountsPerCall>,
    allow_track_outcome: bool,
  ) -> Result<Option<VetoCancellation>, DispatchError> {
    let raw_veto_weight = Self::proposal_raw_veto_weight_sum(domain, &votes.vetoes)?;
    let total_veto_issuance = U256::from(T::VetoVotePowerProvider::total_issuance(domain));
    let Some((current_epoch, protection_open_epoch, protection_close_epoch)) =
      Self::proposal_protection_weighting_window(domain, item_id)
    else {
      return Ok(None);
    };
    let (veto_weight, pass_weight) = Self::proposal_veto_track_weights(
      domain,
      item_id,
      current_epoch,
      protection_open_epoch,
      protection_close_epoch,
      votes,
    )?;
    if Self::veto_weight_strictly_exceeds_threshold(raw_veto_weight, total_veto_issuance) {
      return Ok(Some(VetoCancellation {
        veto_weight,
        pass_weight,
        mode: VetoCancellationMode::ImmediateThreshold,
      }));
    }
    if allow_track_outcome
      && Self::veto_weight_meets_minimum_turnout(raw_veto_weight, total_veto_issuance)
      && veto_weight >= pass_weight
    {
      return Ok(Some(VetoCancellation {
        veto_weight,
        pass_weight,
        mode: VetoCancellationMode::TrackOutcome,
      }));
    }
    Ok(None)
  }

  pub(crate) fn proposal_is_urgent_authorized(
    domain: T::DomainId,
    item_id: T::WinningVoteItemId,
  ) -> bool {
    ProposalUrgentAuthorizedAt::<T>::contains_key(domain, item_id)
  }

  fn current_urgent_authorization(
    domain: T::DomainId,
    item_id: T::WinningVoteItemId,
    payload_kind: ProposalPayloadKind,
    exact_unanimity: bool,
    votes: &ProposalVotes<T::AccountId, T::Epoch, T::MaxWinningVoteAccountsPerCall>,
  ) -> Result<UrgentDecision, DispatchError> {
    if Self::proposal_is_urgent_authorized(domain, item_id)
      || !T::ProposalUrgentPolicyProvider::is_expeditable(domain, payload_kind)
    {
      return Ok(UrgentDecision::NotAuthorized);
    }
    let immediate_policy = || {
      T::ProposalUrgentPolicyProvider::executes_immediately_on_unanimous_pass(domain, payload_kind)
    };
    if exact_unanimity {
      if !immediate_policy() || votes.passes.is_empty() {
        return Ok(UrgentDecision::NotAuthorized);
      }
      let Some(supply) = T::VetoVotePowerProvider::exact_total_issuance(domain) else {
        return Ok(UrgentDecision::ExactUnavailable(
          ExactUrgencyUnavailable::Supply,
        ));
      };
      if supply.is_zero() {
        return Ok(UrgentDecision::NotAuthorized);
      }
      let backing = votes
        .passes
        .iter() // deos-bypass: bounded-iter — Pass vector is capped per proposal
        .try_fold(U256::zero(), |sum, ballot| {
          let backing = ballot
            .exact_backing
            .ok_or(ExactUrgencyUnavailable::Backing)?;
          sum
            .checked_add(backing)
            .ok_or(ExactUrgencyUnavailable::TallyOverflow)
        });
      return Ok(match backing {
        Ok(backing) if backing == supply => UrgentDecision::Authorized(UrgentAuthorization {
          pass_weight: backing,
          total_protection_supply: supply,
          execute_immediately: true,
          exact: true,
        }),
        Ok(_) => UrgentDecision::NotAuthorized,
        Err(reason) => UrgentDecision::ExactUnavailable(reason),
      });
    }
    let pass_weight = Self::proposal_raw_protection_weight_sum(domain, &votes.passes)?;
    let total_protection_supply = U256::from(T::VetoVotePowerProvider::total_issuance(domain));
    if !Self::pass_weight_meets_fast_track_threshold(pass_weight, total_protection_supply) {
      return Ok(UrgentDecision::NotAuthorized);
    }
    Ok(UrgentDecision::Authorized(UrgentAuthorization {
      pass_weight,
      total_protection_supply,
      execute_immediately: pass_weight == total_protection_supply && immediate_policy(),
      exact: false,
    }))
  }

  pub(crate) fn authorize_urgent_fast_track(
    domain: T::DomainId,
    item_id: T::WinningVoteItemId,
    authorization_epoch: T::Epoch,
    urgent_authorization: UrgentAuthorization,
  ) {
    // The urgent ballot track opens as soon as urgency is authorized, so votes already cast
    // against the shorter window stay valid. Acceleration is a separate promise: it takes
    // effect only when the accelerated epoch is actually reserved. A refused reservation keeps
    // the ordinary maturity reservation and the ordinary finalization epoch in force, and says
    // so, instead of silently dropping the acceleration.
    ProposalUrgentAuthorizedAt::<T>::insert(domain, item_id, authorization_epoch);
    let accelerated = Self::schedule_urgent_maturity(domain, item_id, authorization_epoch);
    Self::deposit_event(if urgent_authorization.exact {
      Event::ProposalExactUrgentAuthorized {
        domain,
        item_id,
        authorization_epoch,
        exact_pass_backing: urgent_authorization.pass_weight,
        exact_eligible_supply: urgent_authorization.total_protection_supply,
      }
    } else {
      Event::ProposalUrgentAuthorized {
        domain,
        item_id,
        authorization_epoch,
        pass_weight: urgent_authorization.pass_weight,
        total_protection_supply: urgent_authorization.total_protection_supply,
      }
    });
    if !accelerated {
      Self::deposit_event(Event::ProposalUrgentAccelerationRefused {
        domain,
        item_id,
        authorization_epoch,
        reserved_maturity_epoch: ProposalMaturityReservedAt::<T>::get(domain, item_id),
      });
    }
  }

  /// Move the ordinary reservation only after securing the earlier service epoch.
  /// A full destination preserves the ordinary touch without rejecting the authorizing vote.
  /// Immediate resolution can leave a stale bucket entry, not a live reservation.
  fn schedule_urgent_maturity(
    domain: T::DomainId,
    item_id: T::WinningVoteItemId,
    authorization_epoch: T::Epoch,
  ) -> bool {
    let Some(proposal) = ActiveProposals::<T>::get(domain, item_id) else {
      return false;
    };
    let Ok(ordinary_close) = Self::proposal_ordinary_primary_close_epoch(proposal.submitted_epoch)
    else {
      return false;
    };
    let Ok(urgent_close) = Self::proposal_urgent_primary_close_epoch(authorization_epoch) else {
      return false;
    };
    // An epoch already served would never be revisited, so schedule no earlier than the next epoch.
    let Ok(next_epoch) = Self::add_epochs(authorization_epoch, 1u32.into()) else {
      return false;
    };
    let service_epoch = urgent_close.max(next_epoch);
    if service_epoch < ordinary_close {
      // Reserve the urgent epoch first and move the reservation, so exactly one paid maturity
      // visit remains and a full target leaves the ordinary deadline in force.
      return Self::move_proposal_maturity(ordinary_close, service_epoch, domain, item_id).is_ok();
    }
    false
  }

  pub(crate) fn proposal_has_any_votes(
    votes: &ProposalVotes<T::AccountId, T::Epoch, T::MaxWinningVoteAccountsPerCall>,
  ) -> bool {
    !votes.ayes.is_empty()
      || !votes.nays.is_empty()
      || !votes.amplifies.is_empty()
      || !votes.approves.is_empty()
      || !votes.reduces.is_empty()
      || !votes.vetoes.is_empty()
      || !votes.passes.is_empty()
  }

  pub(crate) fn proposal_ballots_contain_account(
    ballots: &BoundedVec<ProposalBallot<T::AccountId, T::Epoch>, T::MaxWinningVoteAccountsPerCall>,
    account: &T::AccountId,
  ) -> bool {
    for ballot in ballots {
      if ballot.account == *account {
        return true;
      }
    }
    false
  }

  pub(crate) fn collect_unique_accounts<I>(accounts: I) -> Vec<T::AccountId>
  where
    I: IntoIterator<Item = T::AccountId>,
  {
    let mut seen_accounts = BTreeSet::new();
    let mut unique_accounts = Vec::new();
    for account in accounts {
      if seen_accounts.insert(account.encode()) {
        unique_accounts.push(account);
      }
    }
    unique_accounts
  }

  pub(crate) fn note_winning_participation_batch(
    domain: T::DomainId,
    accounts: impl IntoIterator<Item = T::AccountId>,
  ) -> DispatchResult {
    for account in Self::collect_unique_accounts(accounts) {
      Self::note_winning_participation(domain, &account)?;
    }
    Ok(())
  }

  pub(crate) fn note_pass_winning_participation(
    domain: T::DomainId,
    votes: &ProposalVotes<T::AccountId, T::Epoch, T::MaxWinningVoteAccountsPerCall>,
  ) -> DispatchResult {
    for ballot in &votes.passes {
      Self::note_winning_participation(domain, &ballot.account)?;
    }
    Ok(())
  }

  pub(crate) fn infer_winning_primary_option_from_winners(
    votes: &ProposalVotes<T::AccountId, T::Epoch, T::MaxWinningVoteAccountsPerCall>,
    winners: &BoundedVec<T::AccountId, T::MaxWinningVoteAccountsPerCall>,
  ) -> Option<ProposalPrimaryTrackOption> {
    if winners.is_empty() {
      return None;
    }
    let winners_match = |ballots: &BoundedVec<
      ProposalBallot<T::AccountId, T::Epoch>,
      T::MaxWinningVoteAccountsPerCall,
    >| {
      for winner in winners {
        if !Self::proposal_ballots_contain_account(ballots, winner) {
          return false;
        }
      }
      true
    };
    if winners_match(&votes.ayes) {
      return Some(ProposalPrimaryTrackOption::Aye);
    }
    if winners_match(&votes.amplifies) {
      return Some(ProposalPrimaryTrackOption::Amplify);
    }
    if winners_match(&votes.approves) {
      return Some(ProposalPrimaryTrackOption::Approve);
    }
    if winners_match(&votes.reduces) {
      return Some(ProposalPrimaryTrackOption::Reduce);
    }
    if winners_match(&votes.nays) {
      return Some(ProposalPrimaryTrackOption::Nay);
    }
    None
  }

  pub(crate) fn evaluate_core_resolution_policy(
    family: ProposalPrimaryTrackFamily,
    tally: &ProposalVoteTally,
    turnout_threshold: u64,
    approval_threshold: Perbill,
  ) -> CoreResolutionOutcome {
    if tally.turnout_weight == U256::zero() {
      return CoreResolutionOutcome::Rejected(ProposalRejectionReason::NoVotes);
    }
    if tally.turnout_weight < U256::from(turnout_threshold) {
      return CoreResolutionOutcome::Rejected(ProposalRejectionReason::TurnoutBelowMinimum);
    }
    match family {
      crate::ProposalPrimaryTrackFamily::Binary => {
        if tally.aye_weight == tally.nay_weight {
          return CoreResolutionOutcome::Rejected(ProposalRejectionReason::VoteTie);
        }
        let aye_approval = primary_approval(tally.aye_weight, tally.turnout_weight);
        let nay_approval = primary_approval(tally.nay_weight, tally.turnout_weight);
        if aye_approval >= approval_threshold {
          CoreResolutionOutcome::Passing(ProposalPrimaryTrackOption::Aye)
        } else if nay_approval >= approval_threshold {
          CoreResolutionOutcome::Passing(ProposalPrimaryTrackOption::Nay)
        } else {
          CoreResolutionOutcome::Rejected(ProposalRejectionReason::ApprovalThresholdNotMet)
        }
      }
      crate::ProposalPrimaryTrackFamily::Invoice => {
        let Some(positive_weight) = tally
          .amplify_weight
          .checked_add(tally.approve_weight)
          .and_then(|weight| weight.checked_add(tally.reduce_weight))
        else {
          return CoreResolutionOutcome::Rejected(ProposalRejectionReason::ApprovalThresholdNotMet);
        };
        if positive_weight == tally.nay_weight {
          return CoreResolutionOutcome::Rejected(ProposalRejectionReason::VoteTie);
        }
        if positive_weight < tally.nay_weight {
          return CoreResolutionOutcome::Rejected(ProposalRejectionReason::ApprovalThresholdNotMet);
        }
        let positive_approval = primary_approval(positive_weight, tally.turnout_weight);
        if positive_approval < approval_threshold {
          return CoreResolutionOutcome::Rejected(ProposalRejectionReason::ApprovalThresholdNotMet);
        }
        let (leading_positive_option, _) = Self::invoice_leading_positive_weights(
          tally.amplify_weight,
          tally.approve_weight,
          tally.reduce_weight,
        );
        match leading_positive_option {
          Some(opt) => CoreResolutionOutcome::Passing(opt),
          None => CoreResolutionOutcome::Rejected(ProposalRejectionReason::ApprovalThresholdNotMet),
        }
      }
    }
  }

  pub(crate) fn resolve_or_reject_from_current_votes(
    domain: T::DomainId,
    item_id: T::WinningVoteItemId,
    votes: ProposalVotes<T::AccountId, T::Epoch, T::MaxWinningVoteAccountsPerCall>,
  ) -> DispatchResult {
    let urgent_authorized = Self::proposal_is_urgent_authorized(domain, item_id);
    if let Some(cancellation) =
      Self::current_veto_cancellation(domain, item_id, &votes, !urgent_authorized)?
    {
      return Self::veto_cancel_active_proposal(domain, item_id, cancellation);
    }
    let (current_epoch, primary_open_epoch, primary_close_epoch) =
      Self::proposal_ordinary_weighting_window(domain, item_id)
        .ok_or(Error::<T>::ProposalNotActive)?;
    let family = Self::do_proposal_primary_track_family(domain, item_id)
      .ok_or(Error::<T>::ProposalNotActive)?;
    let (protection_current_epoch, protection_open_epoch, protection_close_epoch) =
      Self::proposal_protection_weighting_window(domain, item_id)
        .ok_or(Error::<T>::ProposalNotActive)?;
    let tally = Self::build_vote_tally(
      domain,
      item_id,
      &votes,
      (current_epoch, primary_open_epoch, primary_close_epoch),
      (
        protection_current_epoch,
        protection_open_epoch,
        protection_close_epoch,
      ),
    )?;
    match Self::evaluate_core_resolution_policy(
      family,
      &tally,
      T::ProposalMinimumTurnout::get(),
      T::ProposalApprovalThreshold::get(),
    ) {
      CoreResolutionOutcome::Rejected(reason) => {
        Self::reject_active_proposal(domain, item_id, reason)
      }
      CoreResolutionOutcome::Passing(option) => {
        if tally.pass_weight > tally.veto_weight {
          Self::note_pass_winning_participation(domain, &votes)?;
        }
        let winners = match option {
          ProposalPrimaryTrackOption::Aye => Self::project_winners(votes.ayes.into_iter()),
          ProposalPrimaryTrackOption::Nay => Self::project_winners(votes.nays.into_iter()),
          ProposalPrimaryTrackOption::Amplify => Self::project_winners(votes.amplifies.into_iter()),
          ProposalPrimaryTrackOption::Approve => Self::project_winners(votes.approves.into_iter()),
          ProposalPrimaryTrackOption::Reduce => Self::project_winners(votes.reduces.into_iter()),
        }?;
        Self::resolve_active_proposal(domain, item_id, winners, Some(option))
      }
    }
  }

  #[transactional]
  pub(crate) fn resolve_active_proposal_without_winners(
    domain: T::DomainId,
    item_id: T::WinningVoteItemId,
  ) -> DispatchResult {
    ensure!(
      ActiveProposals::<T>::contains_key(domain, item_id),
      Error::<T>::ProposalNotActive
    );
    let winner_count = 0;
    let urgent_authorized = Self::proposal_is_urgent_authorized(domain, item_id);
    let (proposer, active_count) =
      Self::remove_active_proposal_storage(domain, item_id, false, true)?;
    let current_epoch = T::EpochProvider::current_epoch();
    if let Some(ref proposer) = proposer {
      Self::note_successful_authored_proposal(domain, proposer)?;
    }
    Self::record_finalized_proposal_outcome(
      domain,
      item_id,
      FinalizedProposalOutcome::Approved {
        approval: ProposalApproval {
          approved_epoch: current_epoch,
          winner_count,
        },
        enactment: ProposalEnactmentOutcome::NotAttempted,
      },
      current_epoch,
    )?;
    Self::resolve_enactment_or_execute(
      domain,
      item_id,
      current_epoch,
      winner_count,
      urgent_authorized,
    )?;
    Self::deposit_event(Event::ProposalResolved {
      domain,
      item_id,
      epoch: current_epoch,
      winner_count,
      active_count,
    });
    Ok(())
  }

  #[transactional]
  pub fn resolve_active_proposal(
    domain: T::DomainId,
    item_id: T::WinningVoteItemId,
    winners: BoundedVec<T::AccountId, T::MaxWinningVoteAccountsPerCall>,
    winning_primary_option: Option<ProposalPrimaryTrackOption>,
  ) -> DispatchResult {
    ensure!(!winners.is_empty(), Error::<T>::ProposalWinnerSetEmpty);
    ensure!(
      ActiveProposals::<T>::contains_key(domain, item_id),
      Error::<T>::ProposalNotActive
    );
    let winner_count = winners.len() as u32;
    let votes = ProposalVotesByItem::<T>::get(domain, item_id);
    let count_total_participation = votes
      .as_ref()
      .map(Self::proposal_has_any_votes)
      .map(|has_votes| !has_votes)
      .unwrap_or(true);
    Self::ingest_winning_vote_resolution_batch_internal(
      domain,
      item_id,
      winners,
      count_total_participation,
    )?;
    let urgent_authorized = Self::proposal_is_urgent_authorized(domain, item_id);
    let (proposer, active_count) =
      Self::remove_active_proposal_storage(domain, item_id, false, false)?;
    if let Some(winning_primary_option) = winning_primary_option {
      ProposalWinningPrimaryOptionByItem::<T>::insert(domain, item_id, winning_primary_option);
    } else {
      ProposalWinningPrimaryOptionByItem::<T>::remove(domain, item_id);
    }
    let current_epoch = T::EpochProvider::current_epoch();
    if let Some(ref proposer) = proposer {
      Self::note_successful_authored_proposal(domain, proposer)?;
    }
    Self::record_finalized_proposal_outcome(
      domain,
      item_id,
      FinalizedProposalOutcome::Approved {
        approval: ProposalApproval {
          approved_epoch: current_epoch,
          winner_count,
        },
        enactment: ProposalEnactmentOutcome::NotAttempted,
      },
      current_epoch,
    )?;
    Self::resolve_enactment_or_execute(
      domain,
      item_id,
      current_epoch,
      winner_count,
      urgent_authorized,
    )?;
    Self::deposit_event(Event::ProposalResolved {
      domain,
      item_id,
      epoch: current_epoch,
      winner_count,
      active_count,
    });
    Ok(())
  }

  #[transactional]
  pub fn resolve_active_proposal_from_votes(
    domain: T::DomainId,
    item_id: T::WinningVoteItemId,
  ) -> DispatchResult {
    Self::resolve_active_proposal_from_votes_with_policy(domain, item_id, true)
  }

  #[transactional]
  pub(crate) fn resolve_active_proposal_from_votes_with_policy(
    domain: T::DomainId,
    item_id: T::WinningVoteItemId,
    enforce_voting_window: bool,
  ) -> DispatchResult {
    match Self::proposal_resolution_state(domain, item_id) {
      None => Err(Error::<T>::ProposalNotActive.into()),
      Some(ProposalResolutionState::VotingWindowOpen { .. }) if enforce_voting_window => {
        Err(Error::<T>::ProposalVotingWindowStillOpen.into())
      }
      Some(ProposalResolutionState::VotingWindowOpen { .. }) => {
        let votes =
          ProposalVotesByItem::<T>::get(domain, item_id).unwrap_or(Self::empty_proposal_votes());
        Self::resolve_or_reject_from_current_votes(domain, item_id, votes)
      }
      Some(ProposalResolutionState::VetoPassing {
        veto_weight,
        pass_weight,
        mode,
      }) => Self::veto_cancel_active_proposal(
        domain,
        item_id,
        VetoCancellation {
          veto_weight,
          pass_weight,
          mode,
        },
      ),
      Some(ProposalResolutionState::PassingAye)
      | Some(ProposalResolutionState::PassingAmplify)
      | Some(ProposalResolutionState::PassingApprove)
      | Some(ProposalResolutionState::PassingReduce)
      | Some(ProposalResolutionState::PassingNay)
      | Some(ProposalResolutionState::Confirming { .. })
      | Some(ProposalResolutionState::Rejected { .. }) => {
        let votes =
          ProposalVotesByItem::<T>::get(domain, item_id).unwrap_or(Self::empty_proposal_votes());
        Self::resolve_or_reject_from_current_votes(domain, item_id, votes)
      }
    }
  }

  #[transactional]
  pub fn reject_active_proposal(
    domain: T::DomainId,
    item_id: T::WinningVoteItemId,
    reason: ProposalRejectionReason,
  ) -> DispatchResult {
    ensure!(
      ActiveProposals::<T>::contains_key(domain, item_id),
      Error::<T>::ProposalNotActive
    );
    let (_, active_count) = Self::remove_active_proposal_storage(domain, item_id, true, true)?;
    let current_epoch = T::EpochProvider::current_epoch();
    Self::record_finalized_proposal_outcome(
      domain,
      item_id,
      FinalizedProposalOutcome::Rejected {
        finalized_epoch: current_epoch,
        reason,
      },
      current_epoch,
    )?;
    Self::deposit_event(Event::ProposalRejected {
      domain,
      item_id,
      epoch: current_epoch,
      reason,
      active_count,
    });
    Ok(())
  }

  #[transactional]
  pub(crate) fn veto_cancel_active_proposal(
    domain: T::DomainId,
    item_id: T::WinningVoteItemId,
    cancellation: VetoCancellation,
  ) -> DispatchResult {
    ensure!(
      ActiveProposals::<T>::contains_key(domain, item_id),
      Error::<T>::ProposalNotActive
    );
    let votes = ProposalVotesByItem::<T>::get(domain, item_id);
    if let Some(ref votes) = votes {
      Self::note_winning_participation_batch(
        domain,
        votes
          .vetoes
          .iter() // deos-bypass: bounded-iter — MaxVotesPerProposal ballots
          .map(|ballot| ballot.account.clone()),
      )?;
    }
    let (_, active_count) = Self::remove_active_proposal_storage(domain, item_id, true, true)?;
    let current_epoch = T::EpochProvider::current_epoch();
    Self::record_finalized_proposal_outcome(
      domain,
      item_id,
      FinalizedProposalOutcome::VetoCancelled {
        finalized_epoch: current_epoch,
        veto_weight: cancellation.veto_weight,
      },
      current_epoch,
    )?;
    Self::deposit_event(Event::ProposalVetoCancelled {
      domain,
      item_id,
      epoch: current_epoch,
      veto_weight: cancellation.veto_weight,
      pass_weight: cancellation.pass_weight,
      mode: cancellation.mode,
      active_count,
    });
    Ok(())
  }

  pub(crate) fn track_family_for_vote_kind(vote: ProposalVoteKind) -> crate::ProposalTrackFamily {
    match vote {
      ProposalVoteKind::Aye
      | ProposalVoteKind::Nay
      | ProposalVoteKind::Amplify
      | ProposalVoteKind::Approve
      | ProposalVoteKind::Reduce => crate::ProposalTrackFamily::Ordinary,
      ProposalVoteKind::Veto | ProposalVoteKind::Pass => crate::ProposalTrackFamily::Veto,
    }
  }

  pub(crate) fn do_proposal_vote_power_profile(
    domain: T::DomainId,
    item_id: T::WinningVoteItemId,
    vote: ProposalVoteKind,
  ) -> Option<crate::ProposalVotePowerProfile> {
    ActiveProposals::<T>::contains_key(domain, item_id).then(|| {
      T::ProposalTrackPowerProfileProvider::power_profile(
        domain,
        item_id,
        Self::track_family_for_vote_kind(vote),
      )
    })
  }

  pub(crate) fn invoice_leading_positive_weights(
    amplify_weight: U256,
    approve_weight: U256,
    reduce_weight: U256,
  ) -> (Option<ProposalPrimaryTrackOption>, U256) {
    let mut leading_option = None;
    let mut leading_weight = U256::zero();
    if amplify_weight > U256::zero() {
      leading_option = Some(ProposalPrimaryTrackOption::Amplify);
      leading_weight = amplify_weight;
    }
    if approve_weight > U256::zero() && approve_weight >= leading_weight {
      leading_option = Some(ProposalPrimaryTrackOption::Approve);
      leading_weight = approve_weight;
    }
    if reduce_weight > U256::zero() && reduce_weight >= leading_weight {
      leading_option = Some(ProposalPrimaryTrackOption::Reduce);
      leading_weight = reduce_weight;
    }
    (leading_option, leading_weight)
  }

  pub(crate) fn invoice_leading_positive_option(
    tally: &ProposalVoteTally,
  ) -> (Option<ProposalPrimaryTrackOption>, U256) {
    Self::invoice_leading_positive_weights(
      tally.amplify_weight,
      tally.approve_weight,
      tally.reduce_weight,
    )
  }

  pub(crate) fn do_proposal_primary_track_tally(
    domain: T::DomainId,
    item_id: T::WinningVoteItemId,
  ) -> Option<ProposalPrimaryTrackTally> {
    let family = Self::do_proposal_primary_track_family(domain, item_id)?;
    let tally = Self::do_proposal_vote_tally(domain, item_id)?;
    match family {
      crate::ProposalPrimaryTrackFamily::Binary => {
        let leading_option = if tally.aye_weight > tally.nay_weight {
          Some(ProposalPrimaryTrackOption::Aye)
        } else if tally.nay_weight > tally.aye_weight {
          Some(ProposalPrimaryTrackOption::Nay)
        } else {
          None
        };
        Some(ProposalPrimaryTrackTally::Binary {
          aye_voters: tally.aye_voters,
          nay_voters: tally.nay_voters,
          aye_weight: tally.aye_weight,
          nay_weight: tally.nay_weight,
          turnout_weight: tally.turnout_weight,
          leading_option,
        })
      }
      crate::ProposalPrimaryTrackFamily::Invoice => {
        let positive_weight = tally
          .amplify_weight
          .checked_add(tally.approve_weight)?
          .checked_add(tally.reduce_weight)?;
        let (leading_positive_option, leading_positive_weight) =
          Self::invoice_leading_positive_option(&tally);
        Some(ProposalPrimaryTrackTally::Invoice {
          amplify_voters: tally.amplify_voters,
          approve_voters: tally.approve_voters,
          reduce_voters: tally.reduce_voters,
          nay_voters: tally.nay_voters,
          amplify_weight: tally.amplify_weight,
          approve_weight: tally.approve_weight,
          reduce_weight: tally.reduce_weight,
          nay_weight: tally.nay_weight,
          positive_weight,
          turnout_weight: tally.turnout_weight,
          leading_positive_option,
          leading_positive_weight,
        })
      }
    }
  }

  /// Pure tally builder: computes a ProposalVoteTally from already-resolved votes and windows.
  /// Does not touch storage.
  fn build_vote_tally(
    domain: T::DomainId,
    item_id: T::WinningVoteItemId,
    votes: &ProposalVotes<T::AccountId, T::Epoch, T::MaxWinningVoteAccountsPerCall>,
    (current_epoch, primary_open_epoch, primary_close_epoch): (T::Epoch, T::Epoch, T::Epoch),
    (protection_current_epoch, protection_open_epoch, protection_close_epoch): (
      T::Epoch,
      T::Epoch,
      T::Epoch,
    ),
  ) -> Result<ProposalVoteTally, DispatchError> {
    let aye_weight = Self::proposal_vote_weight_sum(
      domain,
      item_id,
      current_epoch,
      primary_open_epoch,
      primary_close_epoch,
      &votes.ayes,
    )?;
    let nay_weight = Self::proposal_vote_weight_sum(
      domain,
      item_id,
      current_epoch,
      primary_open_epoch,
      primary_close_epoch,
      &votes.nays,
    )?;
    let amplify_weight = Self::proposal_vote_weight_sum(
      domain,
      item_id,
      current_epoch,
      primary_open_epoch,
      primary_close_epoch,
      &votes.amplifies,
    )?;
    let approve_weight = Self::proposal_vote_weight_sum(
      domain,
      item_id,
      current_epoch,
      primary_open_epoch,
      primary_close_epoch,
      &votes.approves,
    )?;
    let reduce_weight = Self::proposal_vote_weight_sum(
      domain,
      item_id,
      current_epoch,
      primary_open_epoch,
      primary_close_epoch,
      &votes.reduces,
    )?;
    let veto_weight = Self::proposal_veto_weight_sum(
      domain,
      item_id,
      protection_current_epoch,
      protection_open_epoch,
      protection_close_epoch,
      &votes.vetoes,
    )?;
    let pass_weight = Self::proposal_veto_weight_sum(
      domain,
      item_id,
      protection_current_epoch,
      protection_open_epoch,
      protection_close_epoch,
      &votes.passes,
    )?;
    let turnout_weight = aye_weight
      .checked_add(nay_weight)
      .and_then(|total| total.checked_add(amplify_weight))
      .and_then(|total| total.checked_add(approve_weight))
      .and_then(|total| total.checked_add(reduce_weight))
      .ok_or(Error::<T>::ProposalVoteTallyOverflow)?;
    let veto_turnout_weight = veto_weight
      .checked_add(pass_weight)
      .ok_or(Error::<T>::ProposalVoteTallyOverflow)?;
    Ok(ProposalVoteTally {
      aye_voters: votes.ayes.len() as u32,
      nay_voters: votes.nays.len() as u32,
      amplify_voters: votes.amplifies.len() as u32,
      approve_voters: votes.approves.len() as u32,
      reduce_voters: votes.reduces.len() as u32,
      veto_voters: votes.vetoes.len() as u32,
      pass_voters: votes.passes.len() as u32,
      aye_weight,
      nay_weight,
      amplify_weight,
      approve_weight,
      reduce_weight,
      veto_weight,
      pass_weight,
      turnout_weight,
      veto_turnout_weight,
    })
  }

  pub(crate) fn do_proposal_vote_tally(
    domain: T::DomainId,
    item_id: T::WinningVoteItemId,
  ) -> Option<ProposalVoteTally> {
    let primary_window = Self::proposal_ordinary_weighting_window(domain, item_id)?;
    let protection_window = Self::proposal_protection_weighting_window(domain, item_id)?;
    let votes =
      ProposalVotesByItem::<T>::get(domain, item_id).unwrap_or(Self::empty_proposal_votes());
    Self::build_vote_tally(domain, item_id, &votes, primary_window, protection_window).ok()
  }

  fn account_frozen_ballot(
    ballots: &BoundedVec<ProposalBallot<T::AccountId, T::Epoch>, T::MaxWinningVoteAccountsPerCall>,
    vote: ProposalVoteKind,
    account: &T::AccountId,
  ) -> Option<ProposalFrozenBallot<T::Epoch>> {
    for ballot in ballots {
      if ballot.account == *account {
        return Some(ProposalFrozenBallot {
          vote,
          vote_epoch: ballot.vote_epoch,
          weight: ballot.weight,
          raw_power: ballot.raw_power,
        });
      }
    }
    None
  }

  fn account_frozen_ordinary_ballot(
    votes: &ProposalVotes<T::AccountId, T::Epoch, T::MaxWinningVoteAccountsPerCall>,
    account: &T::AccountId,
  ) -> Option<ProposalFrozenBallot<T::Epoch>> {
    Self::account_frozen_ballot(&votes.ayes, ProposalVoteKind::Aye, account)
      .or_else(|| Self::account_frozen_ballot(&votes.nays, ProposalVoteKind::Nay, account))
      .or_else(|| Self::account_frozen_ballot(&votes.amplifies, ProposalVoteKind::Amplify, account))
      .or_else(|| Self::account_frozen_ballot(&votes.approves, ProposalVoteKind::Approve, account))
      .or_else(|| Self::account_frozen_ballot(&votes.reduces, ProposalVoteKind::Reduce, account))
  }

  fn account_frozen_protection_ballot(
    votes: &ProposalVotes<T::AccountId, T::Epoch, T::MaxWinningVoteAccountsPerCall>,
    account: &T::AccountId,
  ) -> Option<ProposalFrozenBallot<T::Epoch>> {
    for (ballots, vote) in [
      (&votes.vetoes, ProposalVoteKind::Veto),
      (&votes.passes, ProposalVoteKind::Pass),
    ] {
      let ballot = ballots
        .iter() // deos-bypass: bounded-iter — one capped protection vector per direction
        .find(|ballot| ballot.account == *account);
      if let Some(ballot) = ballot {
        return Some(ProposalFrozenBallot {
          vote,
          vote_epoch: ballot.vote_epoch,
          weight: U256::from(ballot.weight),
          raw_power: U256::from(ballot.raw_power),
        });
      }
    }
    None
  }

  pub(crate) fn do_account_governance_power_view(
    domain: T::DomainId,
    item_id: T::WinningVoteItemId,
    account: T::AccountId,
  ) -> Option<AccountGovernancePowerView<T::Epoch>> {
    let proposal = ActiveProposals::<T>::get(domain, item_id)?;
    let current_epoch = T::EpochProvider::current_epoch();
    let primary_open_epoch =
      Self::proposal_effective_primary_open_epoch(domain, item_id, proposal.submitted_epoch)
        .ok()?;
    let primary_close_epoch =
      Self::proposal_effective_primary_close_epoch(domain, item_id, proposal.submitted_epoch)
        .ok()?;
    let protection_close_epoch =
      Self::proposal_protection_close_epoch(proposal.submitted_epoch).ok()?;
    let ordinary_context = Self::proposal_vote_context(
      item_id,
      primary_open_epoch,
      current_epoch,
      primary_close_epoch,
      current_epoch,
    );
    let protection_context = Self::proposal_vote_context(
      item_id,
      proposal.submitted_epoch,
      current_epoch,
      protection_close_epoch,
      current_epoch,
    );
    let votes =
      ProposalVotesByItem::<T>::get(domain, item_id).unwrap_or(Self::empty_proposal_votes());
    Some(AccountGovernancePowerView {
      governance_lock_until: GovernanceLocks::<T>::get(&account).map(|lock| lock.lock_until),
      ordinary_power_profile: T::ProposalTrackPowerProfileProvider::power_profile(
        domain,
        item_id,
        crate::ProposalTrackFamily::Ordinary,
      ),
      protection_power_profile: T::ProposalTrackPowerProfileProvider::power_profile(
        domain,
        item_id,
        crate::ProposalTrackFamily::Veto,
      ),
      current_ordinary_weight: T::ProposalVoteWeightProvider::vote_weight(
        domain,
        &ordinary_context,
        &account,
      ),
      current_protection_weight: U256::from(T::VetoVotePowerProvider::vote_weight(
        domain,
        &protection_context,
        &account,
      )),
      current_protection_raw_power: U256::from(T::VetoVotePowerProvider::raw_vote_weight(
        domain, &account,
      )),
      frozen_ordinary_ballot: Self::account_frozen_ordinary_ballot(&votes, &account),
      frozen_protection_ballot: Self::account_frozen_protection_ballot(&votes, &account),
    })
  }

  pub fn proposal_resolution_state(
    domain: T::DomainId,
    item_id: T::WinningVoteItemId,
  ) -> Option<ProposalResolutionState<T::Epoch>> {
    let proposal = ActiveProposals::<T>::get(domain, item_id)?;
    let current_epoch = T::EpochProvider::current_epoch();
    let maturity_epoch =
      Self::proposal_effective_primary_close_epoch(domain, item_id, proposal.submitted_epoch)
        .ok()?;
    let votes =
      ProposalVotesByItem::<T>::get(domain, item_id).unwrap_or(Self::empty_proposal_votes());
    let primary_window = Self::proposal_ordinary_weighting_window(domain, item_id)?;
    let protection_window = Self::proposal_protection_weighting_window(domain, item_id)?;
    let tally =
      Self::build_vote_tally(domain, item_id, &votes, primary_window, protection_window).ok()?;
    if let Some(cancellation) =
      Self::current_veto_cancellation(domain, item_id, &votes, false).ok()?
    {
      return Some(ProposalResolutionState::VetoPassing {
        veto_weight: cancellation.veto_weight,
        pass_weight: cancellation.pass_weight,
        mode: cancellation.mode,
      });
    }
    if current_epoch < maturity_epoch {
      return Some(ProposalResolutionState::VotingWindowOpen {
        current_epoch,
        maturity_epoch,
      });
    }
    let urgent_authorized = Self::proposal_is_urgent_authorized(domain, item_id);
    if let Some(cancellation) =
      Self::current_veto_cancellation(domain, item_id, &votes, !urgent_authorized).ok()?
    {
      return Some(ProposalResolutionState::VetoPassing {
        veto_weight: cancellation.veto_weight,
        pass_weight: cancellation.pass_weight,
        mode: cancellation.mode,
      });
    }
    let family = Self::do_proposal_primary_track_family(domain, item_id)?;
    match Self::evaluate_core_resolution_policy(
      family,
      &tally,
      T::ProposalMinimumTurnout::get(),
      T::ProposalApprovalThreshold::get(),
    ) {
      CoreResolutionOutcome::Rejected(reason) => Some(ProposalResolutionState::Rejected { reason }),
      CoreResolutionOutcome::Passing(option) => {
        let passing_state = match option {
          ProposalPrimaryTrackOption::Aye => ProposalResolutionState::PassingAye,
          ProposalPrimaryTrackOption::Nay => ProposalResolutionState::PassingNay,
          ProposalPrimaryTrackOption::Amplify => ProposalResolutionState::PassingAmplify,
          ProposalPrimaryTrackOption::Approve => ProposalResolutionState::PassingApprove,
          ProposalPrimaryTrackOption::Reduce => ProposalResolutionState::PassingReduce,
        };
        if let Some(confirm_started) = ProposalConfirmStartedAt::<T>::get(domain, item_id) {
          let confirm_end_epoch =
            Self::add_epochs(confirm_started, T::ProposalConfirmPeriod::get()).ok()?;
          return Some(ProposalResolutionState::Confirming {
            confirm_started_epoch: confirm_started,
            confirm_end_epoch,
          });
        }
        Some(passing_state)
      }
    }
  }

  pub(crate) fn do_proposal_status(
    domain: T::DomainId,
    item_id: T::WinningVoteItemId,
  ) -> Option<ProposalStatus<T::Epoch>> {
    if let Some(resolution_state) = Self::proposal_resolution_state(domain, item_id) {
      return Some(ProposalStatus::Active(resolution_state));
    }
    let finalization = Self::finalized_proposal(domain, item_id)?;
    if let Some(enactment_epoch) = ProposalPendingEnactmentAt::<T>::get(domain, item_id) {
      let FinalizedProposalOutcome::Approved {
        approval,
        enactment: ProposalEnactmentOutcome::NotAttempted,
      } = &finalization.outcome
      else {
        return None;
      };
      return Some(ProposalStatus::PendingEnactment {
        approval: approval.clone(),
        enactment_epoch,
      });
    }
    Some(ProposalStatus::Finalized(finalization.outcome))
  }
}
