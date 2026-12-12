use crate::*;

use frame::prelude::*;
use polkadot_sdk::frame_support::transactional;
use polkadot_sdk::sp_runtime::traits::SaturatedConversion;

pub(crate) struct ProposalAdmission<Epoch, Balance> {
  pub active_count_after: u32,
  pub maturity_epoch: Epoch,
  pub opening_fee: Option<Balance>,
}

impl<T: Config> Pallet<T> {
  pub(crate) fn proposal_preimage_admission_error(
    error: ProposalPreimageAdmissionError,
  ) -> Error<T> {
    match error {
      ProposalPreimageAdmissionError::Missing => Error::<T>::ProposalPreimageMissing,
      ProposalPreimageAdmissionError::Oversized => Error::<T>::ProposalPreimageOversized,
      ProposalPreimageAdmissionError::Invalid => Error::<T>::ProposalPreimageInvalid,
      ProposalPreimageAdmissionError::Incompatible => Error::<T>::ProposalPreimageIncompatible,
    }
  }

  pub(crate) fn proposal_admission_policy(
    domain: T::DomainId,
    payload_kind: ProposalPayloadKind,
  ) -> ProposalAdmissionPolicyView<BalanceOf<T>> {
    let authority = T::ProposalSubmissionAuthorityProvider::authority(domain, payload_kind);
    let capacity_lane = if payload_kind == ProposalPayloadKind::L1RootAction
      && authority == ProposalSubmissionAuthority::PrimaryEligibleSigned
    {
      ProposalCapacityLane::Strategic
    } else {
      ProposalCapacityLane::General
    };
    let maximum = T::MaxActiveProposalsPerDomain::get();
    ProposalAdmissionPolicyView {
      authority,
      capacity_lane,
      capacity_limit: match capacity_lane {
        ProposalCapacityLane::Strategic => maximum,
        ProposalCapacityLane::General => maximum
          .checked_sub(T::StrategicProposalReserve::get())
          .unwrap_or(0),
      },
      author_limit: T::MaxActiveProposalsPerAuthor::get(),
      signed_preimage_required: authority != ProposalSubmissionAuthority::AdminOnly,
      opening_fee: (authority != ProposalSubmissionAuthority::AdminOnly)
        .then(T::ProposalOpeningFee::get),
    }
  }

  fn active_proposal_count_for_author(
    domain: T::DomainId,
    proposer: &T::AccountId,
  ) -> Result<u32, DispatchError> {
    ActiveProposalIdsByDomain::<T>::get(domain)
      .iter() // deos-bypass: bounded-iter — MaxActiveProposalsPerDomain ids
      .try_fold(0u32, |count, item_id| {
        let author = ProposalAuthorsByItem::<T>::get(domain, item_id)
          .ok_or(Error::<T>::ActiveProposalAuthorMissing)?;
        count
          .checked_add(u32::from(author == *proposer))
          .ok_or(Error::<T>::ActiveProposalCapReached.into())
      })
  }

  pub(crate) fn classify_proposal_admission(
    domain: T::DomainId,
    item_id: T::WinningVoteItemId,
    proposer: &T::AccountId,
    payload_kind: ProposalPayloadKind,
    payload_hash: &T::Hash,
    signed: bool,
  ) -> Result<ProposalAdmission<T::Epoch, BalanceOf<T>>, DispatchError> {
    let policy = Self::proposal_admission_policy(domain, payload_kind);
    if signed {
      ensure!(
        policy.authority != ProposalSubmissionAuthority::AdminOnly,
        Error::<T>::ProposalSubmissionNotAllowedForSignedOrigin
      );
      if policy.authority == ProposalSubmissionAuthority::PrimaryEligibleSigned {
        ensure!(
          T::ProposalSubmissionEligibilityProvider::has_primary_governance_power(domain, proposer,),
          Error::<T>::ProposalSubmitterNotPrimaryEligible
        );
      }
      Self::ensure_payload_admission_witness(domain, payload_kind, payload_hash)?;
    }
    ensure!(
      !ActiveProposals::<T>::contains_key(domain, item_id),
      Error::<T>::ProposalAlreadyActive
    );
    ensure!(
      !FinalizedProposals::<T>::contains_key(domain, item_id),
      Error::<T>::ProposalAlreadyFinalized
    );
    let active_count =
      u32::try_from(ActiveProposalIdsByDomain::<T>::decode_len(domain).unwrap_or(0))
        .map_err(|_| Error::<T>::ActiveProposalCapReached)?;
    ensure!(
      active_count < policy.capacity_limit,
      Error::<T>::ActiveProposalCapReached
    );
    ensure!(
      Self::active_proposal_count_for_author(domain, proposer)?
        < T::MaxActiveProposalsPerAuthor::get(),
      Error::<T>::ActiveProposalAuthorCapReached
    );
    let maturity_epoch = Self::proposal_maturity_epoch(T::EpochProvider::current_epoch())?;
    Self::ensure_proposal_maturity_capacity(maturity_epoch, domain, item_id)?;
    Ok(ProposalAdmission {
      active_count_after: active_count
        .checked_add(1)
        .ok_or(Error::<T>::ActiveProposalCapReached)?,
      maturity_epoch,
      opening_fee: signed.then_some(policy.opening_fee).flatten(),
    })
  }

  fn ensure_payload_admission_witness(
    domain: T::DomainId,
    payload_kind: ProposalPayloadKind,
    payload_hash: &T::Hash,
  ) -> DispatchResult {
    ensure!(
      T::ProposalPayloadPreimageProvider::have_preimage(payload_hash),
      Error::<T>::ProposalPreimageMissing
    );
    let payload_len = T::ProposalPayloadPreimageProvider::preimage_len(payload_hash)
      .ok_or(Error::<T>::ProposalPreimageInvalid)?;
    let payload_length_ceiling =
      T::ProposalPayloadPreimageProvider::payload_length_ceiling(domain, payload_kind)
        .map_err(Self::proposal_preimage_admission_error)?;
    ensure!(
      payload_len <= payload_length_ceiling,
      Error::<T>::ProposalPreimageOversized
    );
    let witness = PayloadAdmissionWitnesses::<T>::get(payload_hash, (domain, payload_kind))
      .ok_or(Error::<T>::ProposalPreimageWitnessMissing)?;
    let (execution_authority, compatibility) =
      T::ProposalPayloadPreimageProvider::current_compatibility(domain, payload_kind)
        .map_err(Self::proposal_preimage_admission_error)?;
    ensure!(
      witness.domain == domain
        && witness.payload_kind == payload_kind
        && witness.payload_len == payload_len
        && witness.execution_authority == execution_authority
        && witness.compatibility == compatibility,
      Error::<T>::ProposalPreimageWitnessStale
    );
    Ok(())
  }

  #[transactional]
  pub fn submit_active_proposal(
    domain: T::DomainId,
    item_id: T::WinningVoteItemId,
    proposer: T::AccountId,
    metadata: ProposalMetadata<T::Hash>,
    admission: ProposalAdmission<T::Epoch, BalanceOf<T>>,
  ) -> DispatchResult {
    let current_epoch = T::EpochProvider::current_epoch();
    let maturity_epoch = admission.maturity_epoch;
    let active_count = admission.active_count_after;
    ActiveProposals::<T>::insert(
      domain,
      item_id,
      ActiveProposal {
        submitted_epoch: current_epoch,
      },
    );
    ProposalAuthorsByItem::<T>::insert(domain, item_id, proposer.clone());
    ProposalMetadataByItem::<T>::insert(domain, item_id, metadata.clone());
    Self::note_authored_proposal(domain, &proposer)?;
    Self::insert_active_proposal_id(domain, item_id)?;
    Self::schedule_proposal_maturity_at(maturity_epoch, domain, item_id)?;
    Self::deposit_event(Event::ProposalSubmitted {
      domain,
      item_id,
      proposer,
      cadence_mode: metadata.cadence_mode,
      payload_kind: metadata.payload_kind,
      payload_hash: metadata.payload_hash,
      epoch: current_epoch,
      active_count,
    });
    Ok(())
  }

  pub(crate) fn epoch_to_u32(epoch: T::Epoch) -> Result<u32, DispatchError> {
    let narrowed = epoch.saturated_into::<u32>();
    let roundtrip: T::Epoch = narrowed.saturated_into();
    ensure!(roundtrip == epoch, Error::<T>::EpochArithmeticOverflow);
    Ok(narrowed)
  }

  pub(crate) fn epoch_from_u32(epoch: u32) -> Result<T::Epoch, DispatchError> {
    let widened: T::Epoch = epoch.saturated_into();
    ensure!(
      widened.saturated_into::<u32>() == epoch,
      Error::<T>::EpochArithmeticOverflow
    );
    Ok(widened)
  }

  pub(crate) fn add_epochs(
    base_epoch: T::Epoch,
    delta: T::Epoch,
  ) -> Result<T::Epoch, DispatchError> {
    let result_epoch_u32 = Self::epoch_to_u32(base_epoch)?
      .checked_add(Self::epoch_to_u32(delta)?)
      .ok_or(Error::<T>::EpochArithmeticOverflow)?;
    Self::epoch_from_u32(result_epoch_u32)
  }

  pub(crate) fn proposal_maturity_epoch(
    submitted_epoch: T::Epoch,
  ) -> Result<T::Epoch, DispatchError> {
    let voting_period = Self::epoch_to_u32(T::ProposalVotingPeriod::get())?;
    ensure!(voting_period > 0, Error::<T>::ZeroProposalVotingPeriod);
    Self::proposal_ordinary_primary_close_epoch(submitted_epoch)
  }

  pub(crate) fn proposal_ordinary_primary_open_epoch(
    submitted_epoch: T::Epoch,
  ) -> Result<T::Epoch, DispatchError> {
    Self::add_epochs(submitted_epoch, T::ProposalLeadInPeriod::get())
  }

  pub(crate) fn proposal_ordinary_primary_close_epoch(
    submitted_epoch: T::Epoch,
  ) -> Result<T::Epoch, DispatchError> {
    let primary_open_epoch = Self::proposal_ordinary_primary_open_epoch(submitted_epoch)?;
    Self::add_epochs(primary_open_epoch, T::ProposalVotingPeriod::get())
  }

  pub(crate) fn proposal_effective_primary_open_epoch(
    domain: T::DomainId,
    item_id: T::WinningVoteItemId,
    submitted_epoch: T::Epoch,
  ) -> Result<T::Epoch, DispatchError> {
    Ok(
      ProposalUrgentAuthorizedAt::<T>::get(domain, item_id)
        .unwrap_or(Self::proposal_ordinary_primary_open_epoch(submitted_epoch)?),
    )
  }

  pub(crate) fn proposal_effective_primary_close_epoch(
    domain: T::DomainId,
    item_id: T::WinningVoteItemId,
    submitted_epoch: T::Epoch,
  ) -> Result<T::Epoch, DispatchError> {
    if let Some(urgent_primary_open_epoch) = ProposalUrgentAuthorizedAt::<T>::get(domain, item_id) {
      return Self::proposal_urgent_primary_close_epoch(urgent_primary_open_epoch);
    }
    Self::proposal_ordinary_primary_close_epoch(submitted_epoch)
  }

  pub(crate) fn proposal_protection_close_epoch(
    submitted_epoch: T::Epoch,
  ) -> Result<T::Epoch, DispatchError> {
    Self::add_epochs(submitted_epoch, T::ProposalProtectionPeriod::get())
  }

  pub(crate) fn proposal_urgent_primary_close_epoch(
    urgent_primary_open_epoch: T::Epoch,
  ) -> Result<T::Epoch, DispatchError> {
    Self::add_epochs(
      urgent_primary_open_epoch,
      T::ProposalUrgentVotingPeriod::get(),
    )
  }

  pub(crate) fn do_proposal_timing(
    domain: T::DomainId,
    item_id: T::WinningVoteItemId,
  ) -> Option<ProposalTiming<T::Epoch>> {
    let proposal = ActiveProposals::<T>::get(domain, item_id)?;
    let submitted_epoch = proposal.submitted_epoch;
    let protection_open_epoch = submitted_epoch;
    let protection_close_epoch = Self::proposal_protection_close_epoch(submitted_epoch).ok()?;
    let ordinary_primary_open_epoch =
      Self::proposal_ordinary_primary_open_epoch(submitted_epoch).ok()?;
    let ordinary_primary_close_epoch =
      Self::proposal_ordinary_primary_close_epoch(submitted_epoch).ok()?;
    let urgent_primary_open_epoch = ProposalUrgentAuthorizedAt::<T>::get(domain, item_id);
    let urgent_primary_close_epoch = urgent_primary_open_epoch.and_then(|urgent_open_epoch| {
      Self::proposal_urgent_primary_close_epoch(urgent_open_epoch).ok()
    });
    let effective_primary_open_epoch =
      urgent_primary_open_epoch.unwrap_or(ordinary_primary_open_epoch);
    let effective_primary_close_epoch =
      urgent_primary_close_epoch.unwrap_or(ordinary_primary_close_epoch);
    let pending_enactment_epoch = ProposalPendingEnactmentAt::<T>::get(domain, item_id);
    Some(ProposalTiming {
      submitted_epoch,
      protection_open_epoch,
      protection_close_epoch,
      ordinary_primary_open_epoch,
      ordinary_primary_close_epoch,
      urgent_primary_open_epoch,
      urgent_primary_close_epoch,
      effective_primary_open_epoch,
      effective_primary_close_epoch,
      pending_enactment_epoch,
    })
  }

  fn ensure_proposal_maturity_capacity(
    maturity_epoch: T::Epoch,
    domain: T::DomainId,
    item_id: T::WinningVoteItemId,
  ) -> DispatchResult {
    let bucket = ProposalMaturityBuckets::<T>::get(maturity_epoch);
    let exists = bucket
      .iter() // deos-bypass: bounded-iter — MaxMaturitiesPerEpoch bucket
      .any(|entry| entry.domain == domain && entry.item_id == item_id);
    ensure!(
      exists || (bucket.len() as u32) < T::MaxMaturingProposalsPerEpoch::get(),
      Error::<T>::ProposalMaturityBucketFull
    );
    Ok(())
  }

  pub(crate) fn schedule_proposal_maturity_at(
    maturity_epoch: T::Epoch,
    domain: T::DomainId,
    item_id: T::WinningVoteItemId,
  ) -> DispatchResult {
    ProposalMaturityBuckets::<T>::try_mutate(maturity_epoch, |bucket| -> DispatchResult {
      let exists = bucket
        .iter() // deos-bypass: bounded-iter — MaxMaturitiesPerEpoch bucket
        .any(|entry| entry.domain == domain && entry.item_id == item_id);
      if !exists {
        bucket
          .try_push(MaturingProposalTouch { domain, item_id })
          .map_err(|_| Error::<T>::ProposalMaturityBucketFull)?;
      }
      Ok(())
    })?;
    ProposalMaturityReservedAt::<T>::insert(domain, item_id, maturity_epoch);
    Ok(())
  }

  /// Release the reservation index when the touch it points at has been consumed and no
  /// continuation was reserved for that proposal.
  pub(crate) fn release_reservation_if_at(
    epoch: T::Epoch,
    domain: T::DomainId,
    item_id: T::WinningVoteItemId,
  ) {
    if ProposalMaturityReservedAt::<T>::get(domain, item_id) == Some(epoch) {
      ProposalMaturityReservedAt::<T>::remove(domain, item_id);
    }
  }

  /// Move a live maturity reservation to a new epoch, or leave it exactly where it is.
  ///
  /// The target is reserved first, so a full bucket can never cost a live proposal its
  /// current deadline, and the previous touch is removed only after that reserve succeeds.
  /// One proposal therefore owns at most one live reservation, which is what makes the
  /// per-epoch bound on charged maturity visits enforceable.
  pub(crate) fn move_proposal_maturity(
    from_epoch: T::Epoch,
    to_epoch: T::Epoch,
    domain: T::DomainId,
    item_id: T::WinningVoteItemId,
  ) -> DispatchResult {
    if from_epoch == to_epoch {
      return Self::schedule_proposal_maturity_at(to_epoch, domain, item_id);
    }
    Self::schedule_proposal_maturity_at(to_epoch, domain, item_id)?;
    ProposalMaturityBuckets::<T>::mutate(from_epoch, |bucket| {
      if let Some(index) = bucket
        .iter() // deos-bypass: bounded-iter — MaxMaturitiesPerEpoch bucket
        .position(|entry| entry.domain == domain && entry.item_id == item_id)
      {
        bucket.remove(index);
      }
    });
    Ok(())
  }

  /// Reserve the first epoch from `natural` onwards that still has room for this touch,
  /// inside a bounded window, and drop the previous reservation. Returns the epoch reserved.
  ///
  /// The window is the same bounded catch-up window that limits epoch traversal, so a live
  /// proposal never searches without bound and never silently loses its pending deadline
  /// while any neighbouring epoch can still hold it.
  pub(crate) fn reserve_forward(
    from_epoch: T::Epoch,
    natural: T::Epoch,
    domain: T::DomainId,
    item_id: T::WinningVoteItemId,
  ) -> Option<T::Epoch> {
    let mut candidate_u32 = Self::epoch_to_u32(natural).ok()?;
    for _ in 0..T::MaxMaturityReservationWindow::get() {
      let Ok(candidate) = Self::epoch_from_u32(candidate_u32) else {
        return None;
      };
      if Self::move_proposal_maturity(from_epoch, candidate, domain, item_id).is_ok() {
        return Some(candidate);
      }
      candidate_u32 = candidate_u32.checked_add(1)?;
    }
    None
  }

  pub(crate) fn insert_active_proposal_id(
    domain: T::DomainId,
    item_id: T::WinningVoteItemId,
  ) -> DispatchResult {
    ActiveProposalIdsByDomain::<T>::try_mutate(domain, |item_ids| -> DispatchResult {
      if item_ids
        .iter() // deos-bypass: bounded-iter — MaxActiveProposalsPerDomain ids
        .all(|existing| *existing != item_id)
      {
        item_ids
          .try_push(item_id)
          .map_err(|_| Error::<T>::ActiveProposalCapReached)?;
      }
      Ok(())
    })
  }

  pub(crate) fn remove_active_proposal_id(
    domain: T::DomainId,
    item_id: T::WinningVoteItemId,
  ) -> Result<u32, DispatchError> {
    ActiveProposalIdsByDomain::<T>::try_mutate(domain, |item_ids| {
      let position = item_ids
        .iter() // deos-bypass: bounded-iter — MaxActiveProposalsPerDomain ids
        .position(|existing| *existing == item_id)
        .ok_or(Error::<T>::ActiveProposalCountUnderflow)?;
      item_ids.remove(position);
      u32::try_from(item_ids.len()).map_err(|_| Error::<T>::ActiveProposalCountUnderflow.into())
    })
  }

  pub fn requeue_active_proposal_for_auto_finalization(
    domain: T::DomainId,
    item_id: T::WinningVoteItemId,
  ) -> DispatchResult {
    let proposal =
      ActiveProposals::<T>::get(domain, item_id).ok_or(Error::<T>::ProposalNotActive)?;
    let current_epoch = T::EpochProvider::current_epoch();
    let natural_maturity_epoch = Self::proposal_maturity_epoch(proposal.submitted_epoch)?;
    let target_epoch_u32 = Self::epoch_to_u32(current_epoch)?
      .checked_add(1)
      .ok_or(Error::<T>::EpochArithmeticOverflow)?
      .max(Self::epoch_to_u32(natural_maturity_epoch)?);
    let target_epoch = Self::epoch_from_u32(target_epoch_u32)?;
    // The administrative recovery takes the same bounded forward window as an automatic
    // continuation, so a full natural epoch does not make the proposal unrecoverable.
    // Acceleration or deferral may have moved the original touch. Without an
    // indexed reservation retain the ordinary recovery path for unscheduled items.
    let source =
      ProposalMaturityReservedAt::<T>::get(domain, item_id).unwrap_or(natural_maturity_epoch);
    let maturity_epoch = Self::reserve_forward(source, target_epoch, domain, item_id)
      .ok_or(Error::<T>::ProposalMaturityBucketFull)?;
    Self::deposit_event(Event::ProposalAutoFinalizationRequeued {
      domain,
      item_id,
      epoch: current_epoch,
      maturity_epoch,
    });
    Ok(())
  }

  #[transactional]
  pub(crate) fn schedule_expiry(
    domain: T::DomainId,
    account: &T::AccountId,
    current_epoch: T::Epoch,
  ) -> DispatchResult {
    let lookback = T::WinningVoteLookbackEpochs::get();
    ensure!(lookback > 0, Error::<T>::ZeroLookbackWindow);
    let expiry_epoch_u32 = Self::epoch_to_u32(current_epoch)?
      .checked_add(lookback)
      .ok_or(Error::<T>::EpochArithmeticOverflow)?;
    let expiry_epoch = Self::epoch_from_u32(expiry_epoch_u32)?;
    ExpiryBuckets::<T>::try_mutate(expiry_epoch, |bucket| -> DispatchResult {
      let exists = bucket
        .iter() // deos-bypass: bounded-iter — MaxExpiriesPerEpoch bucket
        .any(|entry| entry.domain == domain && entry.account == *account);
      if !exists {
        // Reserve the arrival against the shared per-epoch budget before the
        // touch is written, so no path — including an administrative forced
        // resolution — can schedule more work than one epoch can serve.
        crate::ExpiryArrivalReservations::<T>::try_mutate(|(epoch, used)| -> DispatchResult {
          let preferred = Self::epoch_to_u32(*epoch).map_err(|_| Error::<T>::EpochArithmeticOverflow)?;
          let requested = Self::epoch_to_u32(current_epoch)
            .map_err(|_| Error::<T>::EpochArithmeticOverflow)?;
          // The pair carries one epoch and one counter. A caller that named an
          // epoch older than the recorded one would otherwise reset the counter
          // and reopen a bucket that is already partly reserved, so it is
          // refused instead. Epochs only move forward in every admissible
          // order, so this condition is an invariant violation, not a policy.
          ensure!(
            requested >= preferred,
            Error::<T>::ExpiryArrivalBudgetOutOfOrder
          );
          if *epoch != current_epoch {
            *epoch = current_epoch;
            *used = 0;
          }
          ensure!(
            *used < T::MaxExpiringAccountsPerBlock::get(),
            Error::<T>::ExpiryArrivalBudgetExhausted
          );
          *used = used.saturating_add(1);
          Ok(())
        })?;
        bucket
          .try_push(ExpiringAccountTouch {
            domain,
            account: account.clone(),
          })
          .map_err(|_| Error::<T>::ExpiryBucketFull)?;
      }
      Ok(())
    })
  }

  pub(crate) fn service_current_epoch(current_epoch: T::Epoch) -> Weight {
    let Ok(last_processed_epoch) = Self::epoch_to_u32(LastProcessedEpoch::<T>::get()) else {
      return Weight::zero();
    };
    let Ok(current_epoch_u32) = Self::epoch_to_u32(current_epoch) else {
      return Weight::zero();
    };
    if current_epoch_u32 <= last_processed_epoch {
      return Weight::zero();
    }
    let scan_limit = T::MaxEpochCatchUpPerBlock::get();
    let scan_through_u32 = last_processed_epoch
      .checked_add(scan_limit)
      .unwrap_or(u32::MAX)
      .min(current_epoch_u32);
    let Some(first_unprocessed_epoch) = last_processed_epoch.checked_add(1) else {
      return Weight::zero();
    };
    let initial_phase = CurrentEpochServicePhase::<T>::get();
    let mut service_epoch_u32 =
      (initial_phase != EpochServicePhase::Maturing).then_some(first_unprocessed_epoch);
    if service_epoch_u32.is_none() {
      for candidate_u32 in first_unprocessed_epoch..=scan_through_u32 {
        let Ok(candidate) = Self::epoch_from_u32(candidate_u32) else {
          return Weight::zero();
        };
        if !ProposalMaturityBuckets::<T>::get(candidate).is_empty()
          || !FinalizedProposalOutcomeExpiryBuckets::<T>::get(candidate).is_empty()
          || !ExpiryBuckets::<T>::get(candidate).is_empty()
        {
          service_epoch_u32 = Some(candidate_u32);
          break;
        }
      }
    }
    let base_weight = T::WeightInfo::service_epoch_catch_up();
    let Some(service_epoch_u32) = service_epoch_u32 else {
      let Ok(scan_through) = Self::epoch_from_u32(scan_through_u32) else {
        return Weight::zero();
      };
      LastProcessedEpoch::<T>::put(scan_through);
      return base_weight;
    };
    let service_base_epoch = service_epoch_u32.saturating_sub(1);
    if service_base_epoch > last_processed_epoch {
      let Ok(service_base) = Self::epoch_from_u32(service_base_epoch) else {
        return Weight::zero();
      };
      LastProcessedEpoch::<T>::put(service_base);
    }
    let Ok(service_epoch) = Self::epoch_from_u32(service_epoch_u32) else {
      return Weight::zero();
    };
    let mut phase = initial_phase;
    for _ in 0..3 {
      let phase_had_work = match phase {
        EpochServicePhase::Maturing => !ProposalMaturityBuckets::<T>::get(service_epoch).is_empty(),
        EpochServicePhase::FinalizedOutcome => {
          !FinalizedProposalOutcomeExpiryBuckets::<T>::get(service_epoch).is_empty()
        }
        EpochServicePhase::RewardExpiry => !ExpiryBuckets::<T>::get(service_epoch).is_empty(),
      };
      if phase_had_work {
        let phase_weight = match phase {
          EpochServicePhase::Maturing => {
            Self::service_maturing_proposals(service_base_epoch, service_epoch)
          }
          EpochServicePhase::FinalizedOutcome => {
            Self::service_finalized_proposal_outcomes(service_base_epoch, service_epoch)
          }
          EpochServicePhase::RewardExpiry => {
            Self::service_expiring_accounts(service_base_epoch, service_epoch)
          }
        };
        let phase_drained = match phase {
          EpochServicePhase::Maturing => {
            ProposalMaturityBuckets::<T>::get(service_epoch).is_empty()
          }
          EpochServicePhase::FinalizedOutcome => {
            FinalizedProposalOutcomeExpiryBuckets::<T>::get(service_epoch).is_empty()
          }
          EpochServicePhase::RewardExpiry => ExpiryBuckets::<T>::get(service_epoch).is_empty(),
        };
        if phase_drained {
          let next_phase = match phase {
            EpochServicePhase::Maturing => EpochServicePhase::FinalizedOutcome,
            EpochServicePhase::FinalizedOutcome => EpochServicePhase::RewardExpiry,
            EpochServicePhase::RewardExpiry => EpochServicePhase::Maturing,
          };
          CurrentEpochServicePhase::<T>::put(next_phase);
          if phase == EpochServicePhase::RewardExpiry {
            LastProcessedEpoch::<T>::put(service_epoch);
          }
        }
        return base_weight.saturating_add(phase_weight);
      }
      phase = match phase {
        EpochServicePhase::Maturing => EpochServicePhase::FinalizedOutcome,
        EpochServicePhase::FinalizedOutcome => EpochServicePhase::RewardExpiry,
        EpochServicePhase::RewardExpiry => {
          LastProcessedEpoch::<T>::put(service_epoch);
          EpochServicePhase::Maturing
        }
      };
      CurrentEpochServicePhase::<T>::put(phase);
      if phase == EpochServicePhase::Maturing {
        return base_weight;
      }
    }
    base_weight
  }

  pub(crate) fn service_maturing_proposals(
    last_processed_epoch: u32,
    current_epoch: T::Epoch,
  ) -> Weight {
    let Ok(current_epoch_u32) = Self::epoch_to_u32(current_epoch) else {
      return Weight::zero();
    };
    let Ok(confirm_period) = Self::epoch_to_u32(T::ProposalConfirmPeriod::get()) else {
      return Weight::zero();
    };
    let Some(first_epoch_u32) = last_processed_epoch.checked_add(1) else {
      return Weight::zero();
    };
    let mut processed_entries = 0u32;
    // The traversal of empty epochs is bounded independently of the productive visits, so a
    // deep cursor cannot turn one service call into an unbounded scan.
    let scan_epochs = T::MaxEpochCatchUpPerBlock::get();
    let scan_through_u32 = first_epoch_u32
      .saturating_add(scan_epochs)
      .saturating_sub(1)
      .min(current_epoch_u32);
    for epoch_u32 in first_epoch_u32..=scan_through_u32 {
      let Ok(epoch) = Self::epoch_from_u32(epoch_u32) else {
        return Weight::zero();
      };
      let stored_bucket = ProposalMaturityBuckets::<T>::take(epoch);
      let service_limit = T::MaxMaturingProposalsPerBlock::get() as usize;
      let mut entries = stored_bucket.into_inner();
      let remainder = (entries.len() > service_limit).then(|| entries.split_off(service_limit));
      let bucket: BoundedVec<_, T::MaxMaturingProposalsPerEpoch> =
        BoundedVec::truncate_from(entries);
      if let Some(remainder) = remainder {
        ProposalMaturityBuckets::<T>::insert(epoch, BoundedVec::truncate_from(remainder));
      }
      let Some(next_processed_entries) = processed_entries.checked_add(bucket.len() as u32) else {
        return Weight::MAX;
      };
      processed_entries = next_processed_entries;
      for touch in bucket {
        if !ActiveProposals::<T>::contains_key(touch.domain, touch.item_id) {
          ProposalConfirmStartedAt::<T>::remove(touch.domain, touch.item_id);
          Self::release_reservation_if_at(epoch, touch.domain, touch.item_id);
          continue;
        }
        if confirm_period == 0 {
          if Self::resolve_active_proposal_from_votes(touch.domain, touch.item_id).is_ok() {
            Self::release_reservation_if_at(epoch, touch.domain, touch.item_id);
            continue;
          }
        } else if ProposalConfirmStartedAt::<T>::contains_key(touch.domain, touch.item_id) {
          // Confirm-end: proposal sustained approval for the full confirm period
          ProposalConfirmStartedAt::<T>::remove(touch.domain, touch.item_id);
          if Self::resolve_active_proposal_from_votes(touch.domain, touch.item_id).is_ok() {
            Self::release_reservation_if_at(epoch, touch.domain, touch.item_id);
            continue;
          }
        } else {
          // First maturity: check if currently passing → enter confirm
          match Self::proposal_resolution_state(touch.domain, touch.item_id) {
            Some(ProposalResolutionState::PassingAye)
            | Some(ProposalResolutionState::PassingAmplify)
            | Some(ProposalResolutionState::PassingApprove)
            | Some(ProposalResolutionState::PassingReduce)
            | Some(ProposalResolutionState::PassingNay) => {
              let confirm_end_epoch = epoch_u32
                .checked_add(confirm_period)
                .and_then(|confirm_end| Self::epoch_from_u32(confirm_end).ok());
              let reserved = confirm_end_epoch.and_then(|confirm_end_epoch| {
                Self::reserve_forward(epoch, confirm_end_epoch, touch.domain, touch.item_id)
              });
              if let Some(confirm_end_epoch) = reserved {
                ProposalConfirmStartedAt::<T>::insert(touch.domain, touch.item_id, epoch);
                Self::release_reservation_if_at(epoch, touch.domain, touch.item_id);
                Self::deposit_event(Event::ProposalConfirmStarted {
                  domain: touch.domain,
                  item_id: touch.item_id,
                  confirm_started_epoch: epoch,
                  confirm_end_epoch,
                });
                continue;
              }
            }
            Some(ProposalResolutionState::VetoPassing { .. }) => {
              if Self::resolve_active_proposal_from_votes(touch.domain, touch.item_id).is_ok() {
                Self::release_reservation_if_at(epoch, touch.domain, touch.item_id);
                continue;
              }
            }
            _ => {
              if Self::resolve_active_proposal_from_votes(touch.domain, touch.item_id).is_ok() {
                Self::release_reservation_if_at(epoch, touch.domain, touch.item_id);
                continue;
              }
            }
          }
        }
        // A live proposal must not silently lose its pending deadline. Reserve the natural
        // continuation, or the first later epoch inside a bounded window that still has room.
        // The touch itself always leaves the bucket so the epoch cursor can advance; when no
        // epoch in the window can be reserved the deferral is reported and the proposal stays
        // active for the administrative requeue recovery path.
        let natural_next_epoch = epoch_u32
          .checked_add(1)
          .and_then(|next_epoch| Self::epoch_from_u32(next_epoch).ok());
        let rescheduled = natural_next_epoch
          .and_then(|natural| {
            Self::reserve_forward(epoch, natural, touch.domain, touch.item_id)
          })
          .is_some();
        Self::release_reservation_if_at(epoch, touch.domain, touch.item_id);
        Self::deposit_event(Event::ProposalAutoFinalizationDeferred {
          domain: touch.domain,
          item_id: touch.item_id,
          epoch: current_epoch,
          rescheduled,
        });
      }
    }
    T::WeightInfo::service_maturing_proposals(processed_entries)
      .saturating_add(T::DbWeight::get().reads(scan_epochs.into()))
  }

  pub(crate) fn service_pending_enactments(current_epoch: T::Epoch) -> Weight {
    if Self::epoch_to_u32(current_epoch).is_err() {
      return Weight::zero();
    }
    let visits = (PendingEnactments::<T>::decode_len().unwrap_or(0) as u32)
      .min(T::MaxPendingEnactmentsPerBlock::get());
    for _ in 0..visits {
      let members = PendingEnactments::<T>::get();
      if members.is_empty() {
        break;
      }
      let index = PendingEnactmentCursor::<T>::get() as usize % members.len();
      let touch = &members[index];
      if ProposalPendingEnactmentAt::<T>::get(touch.domain, touch.item_id)
        .is_some_and(|due| due <= current_epoch)
      {
        if let Some(FinalizedProposalRecord {
          outcome:
            FinalizedProposalOutcome::Approved {
              approval,
              enactment: ProposalEnactmentOutcome::NotAttempted,
            },
          ..
        }) = FinalizedProposals::<T>::get(touch.domain, touch.item_id)
        {
          let _ = Self::maybe_execute_proposal_payload(
            touch.domain,
            touch.item_id,
            approval.approved_epoch,
            approval.winner_count,
            current_epoch,
          );
        }
      }
      if ProposalPendingEnactmentAt::<T>::contains_key(touch.domain, touch.item_id) {
        PendingEnactmentCursor::<T>::put(((index + 1) % members.len()) as u32);
      }
    }
    T::WeightInfo::service_pending_enactments(visits)
  }

  pub(crate) fn service_finalized_proposal_outcomes(
    last_processed_epoch: u32,
    current_epoch: T::Epoch,
  ) -> Weight {
    let Ok(current_epoch_u32) = Self::epoch_to_u32(current_epoch) else {
      return Weight::zero();
    };
    let Some(first_epoch_u32) = last_processed_epoch.checked_add(1) else {
      return Weight::zero();
    };
    let mut processed_entries = 0u32;
    for epoch_u32 in first_epoch_u32..=current_epoch_u32 {
      let Ok(epoch) = Self::epoch_from_u32(epoch_u32) else {
        return Weight::zero();
      };
      let stored_bucket = FinalizedProposalOutcomeExpiryBuckets::<T>::take(epoch);
      let service_limit = T::MaxFinalizedProposalOutcomesPerBlock::get() as usize;
      let mut entries = stored_bucket.into_inner();
      let remainder = (entries.len() > service_limit).then(|| entries.split_off(service_limit));
      let bucket: BoundedVec<_, T::MaxFinalizedProposalOutcomesPerEpoch> =
        BoundedVec::truncate_from(entries);
      if let Some(remainder) = remainder {
        FinalizedProposalOutcomeExpiryBuckets::<T>::insert(
          epoch,
          BoundedVec::truncate_from(remainder),
        );
      }
      let Some(next_processed_entries) = processed_entries.checked_add(bucket.len() as u32) else {
        return Weight::MAX;
      };
      processed_entries = next_processed_entries;
      for touch in bucket {
        // Pending authority is released with terminal publication, not history expiry.
        FinalizedProposals::<T>::remove(touch.domain, touch.item_id);
        FinalizedProposalIdsByDomain::<T>::mutate_exists(touch.domain, |maybe_ids| {
          if let Some(ids) = maybe_ids {
            ids.retain(|item_id| *item_id != touch.item_id);
            if ids.is_empty() {
              *maybe_ids = None;
            }
          }
        });
        ProposalMetadataByItem::<T>::remove(touch.domain, touch.item_id);
        ProposalWinningPrimaryOptionByItem::<T>::remove(touch.domain, touch.item_id);
        ProposalUrgentAuthorizedAt::<T>::remove(touch.domain, touch.item_id);
      }
    }
    T::WeightInfo::service_finalized_proposal_outcomes(processed_entries)
  }

  pub(crate) fn service_expiring_accounts(
    last_processed_epoch: u32,
    current_epoch: T::Epoch,
  ) -> Weight {
    let Ok(current_epoch_u32) = Self::epoch_to_u32(current_epoch) else {
      return Weight::zero();
    };
    let Some(first_epoch_u32) = last_processed_epoch.checked_add(1) else {
      return Weight::zero();
    };
    let mut processed_entries = 0u32;
    for epoch_u32 in first_epoch_u32..=current_epoch_u32 {
      let Ok(epoch) = Self::epoch_from_u32(epoch_u32) else {
        return Weight::zero();
      };
      let stored_bucket = ExpiryBuckets::<T>::take(epoch);
      let service_limit = T::MaxExpiringAccountsPerBlock::get() as usize;
      let mut entries = stored_bucket.into_inner();
      let remainder = (entries.len() > service_limit).then(|| entries.split_off(service_limit));
      let bucket: BoundedVec<_, T::MaxExpiringAccountsPerEpoch> =
        BoundedVec::truncate_from(entries);
      if let Some(remainder) = remainder {
        ExpiryBuckets::<T>::insert(epoch, BoundedVec::truncate_from(remainder));
      }
      let Some(next_processed_entries) = processed_entries.checked_add(bucket.len() as u32) else {
        return Weight::MAX;
      };
      processed_entries = next_processed_entries;
      for touch in bucket {
        let evicted =
          WinningVoteWindows::<T>::mutate_exists(touch.domain, &touch.account, |maybe_window| {
            let Some(window) = maybe_window.as_mut() else {
              return false;
            };
            if Self::rotate_window_to(window, current_epoch).is_err() {
              return false;
            }
            if window.rolling_sum == 0 {
              *maybe_window = None;
              return true;
            }
            false
          });
        if evicted {
          Self::deposit_event(Event::WinningVoteWindowEvicted {
            domain: touch.domain,
            account: touch.account,
            epoch: current_epoch,
          });
        }
      }
    }
    T::WeightInfo::service_expiring_accounts(processed_entries)
  }
}
