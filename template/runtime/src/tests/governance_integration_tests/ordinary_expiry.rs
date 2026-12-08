//! Paid signed-origin dispatch and natural maturity; no reward-state seeding or Root resolution.
use super::*;
use crate::{
  AccountId, BlockNumber, EXISTENTIAL_DEPOSIT,
  configs::governance_config::governance_vote_power_custody_account,
};
use pallet_governance::{
  ExpiryArrivalReservations, LastProcessedEpoch, ProposalCadenceMode, ProposalEnactmentOutcome,
  ProposalPayloadKind, ProposalVoteKind,
};
use polkadot_sdk::sp_core::storage::StateVersion;

pub(in crate::tests) const DOMAIN: u32 = PROTOCOL_GOVERNANCE_DOMAIN;
pub(in crate::tests) const COHORT: usize = 256;
pub(in crate::tests) const FIRST: u32 = 0;
pub(in crate::tests) const SECOND: u32 = 1;
pub(in crate::tests) const REFRESH: u32 = 2;

pub(in crate::tests) fn advance(through: BlockNumber) {
  for block in System::block_number() + 1..=through {
    initialize(block);
  }
}

pub(in crate::tests) fn initialize(block: BlockNumber) {
  System::set_block_number(block);
  System::reset_events();
  Governance::on_initialize(block);
}

pub(in crate::tests) fn submit(author: &AccountId, item: u32) {
  let hash = note_advisory_preimage(author.clone(), &item.to_le_bytes());
  prepare_payload_witness(author.clone(), DOMAIN, ProposalPayloadKind::Intent, hash);
  assert_ok!(Governance::submit_signed_proposal(
    RuntimeOrigin::signed(author.clone()),
    DOMAIN,
    item,
    ProposalCadenceMode::Ordinary,
    ProposalPayloadKind::Intent,
    hash,
  ));
}

/// Same Intent payload as the direct dispatch fixture, without touching storage.
pub(in crate::tests) fn intent_calls(item: u32) -> (crate::Hash, [RuntimeCall; 3]) {
  use pallet_governance::Call;
  let bytes = advisory_preimage_bytes(&item.to_le_bytes());
  let hash = <Runtime as frame_system::Config>::Hashing::hash(&bytes);
  (
    hash,
    [
      RuntimeCall::Preimage(polkadot_sdk::pallet_preimage::Call::note_preimage {
        bytes: bytes.clone(),
      }),
      RuntimeCall::Governance(Call::prepare_payload_admission_witness {
        domain: DOMAIN,
        payload_kind: ProposalPayloadKind::Intent,
        payload_hash: hash,
        payload: bytes.try_into().unwrap(),
      }),
      RuntimeCall::Governance(Call::submit_signed_proposal {
        domain: DOMAIN,
        item_id: item,
        cadence_mode: ProposalCadenceMode::Ordinary,
        payload_kind: ProposalPayloadKind::Intent,
        payload_hash: hash,
      }),
    ],
  )
}

pub(in crate::tests) fn cast(item: u32, accounts: &[AccountId]) {
  let open = Governance::proposal_timing(DOMAIN, item)
    .unwrap()
    .effective_primary_open_epoch;
  advance(open);
  for voter in accounts {
    // At most one test vote per block. Calls use signed origins, not signed extrinsics.
    advance(System::block_number() + 1);
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(voter.clone()),
      DOMAIN,
      item,
      ProposalVoteKind::Aye,
    ));
  }
  assert_eq!(
    Governance::proposal_votes(DOMAIN, item).unwrap().ayes.len(),
    accounts.len()
  );
}

pub(in crate::tests) fn assert_approved(item: u32, epoch: BlockNumber) {
  assert_eq!(
    Governance::finalized_proposal_outcome(DOMAIN, item),
    Some(approved_outcome(
      epoch,
      COHORT as u32,
      ProposalEnactmentOutcome::NotAttempted
    )),
  );
  assert!(Governance::proposal_scheduled_maturity_epoch(DOMAIN, item).is_none());
}

pub(in crate::tests) fn expiry_accounts(at: BlockNumber) -> Vec<AccountId> {
  Governance::expiry_bucket(at)
    .into_iter()
    .map(|touch| {
      assert_eq!(touch.domain, DOMAIN);
      touch.account
    })
    .collect()
}

pub(in crate::tests) fn evictions(epoch: BlockNumber) -> Vec<AccountId> {
  System::events()
    .into_iter()
    .filter_map(|record| match record.event {
      RuntimeEvent::Governance(pallet_governance::Event::WinningVoteWindowEvicted {
        domain,
        account,
        epoch: observed,
      }) => {
        assert_eq!((domain, observed), (DOMAIN, epoch));
        Some(account)
      }
      _ => None,
    })
    .collect()
}

fn funded_voters(count: usize) -> Vec<AccountId> {
  assert_ok!(create_test_asset(DOMAIN, &ALICE));
  assert_ok!(Staking::register_staking_asset(
    RuntimeOrigin::root(),
    DOMAIN
  ));
  assert_ok!(mint_tokens(DOMAIN, &ALICE, &ALICE, 1100));
  assert_ok!(Staking::stake(RuntimeOrigin::signed(ALICE), DOMAIN, 1000));
  (0..count)
    .map(|index| {
      let mut bytes = [0x59; 32];
      bytes[..20].copy_from_slice(b"deos/expiry/voter///");
      bytes[28..].copy_from_slice(&(index as u32).to_le_bytes());
      let voter = AccountId::new(bytes);
      advance(System::block_number() + 1);
      assert_eq!(System::account(&voter), Default::default());
      assert_ok!(Balances::transfer_keep_alive(
        RuntimeOrigin::signed(ALICE),
        voter.clone().into(),
        2 * EXISTENTIAL_DEPOSIT,
      ));
      assert_ok!(mint_tokens(DOMAIN, &ALICE, &voter, 1100));
      assert_ok!(Staking::stake(
        RuntimeOrigin::signed(voter.clone()),
        DOMAIN,
        1000
      ));
      voter
    })
    .collect()
}

#[test]
fn signed_origin_maturity_creates_a_full_mixed_reward_expiry_bucket() {
  let mut ext = new_test_ext();
  ext.state_version = StateVersion::V1;
  ext.execute_with(|| {
    // The test genesis already sets System to block 1 but does not run its hooks.
    assert_eq!(System::block_number(), 1);
    initialize(1);
    assert_eq!(LastProcessedEpoch::<Runtime>::get(), 1);
    type R = Runtime;
    let lookback = <R as pallet_governance::Config>::WinningVoteLookbackEpochs::get();
    assert_eq!(lookback, 3);
    assert_eq!(<R as pallet_governance::Config>::MaxExpiringAccountsPerBlock::get() as usize, 2 * COHORT);

    // Asset registration is fixture setup. Every window and expiry touch must
    // then be formed by ordinary proposal resolution from paid vote custody.
    let voters = funded_voters(2 * COHORT);
    let (refreshed, expiring) = voters.split_at(COHORT);
    submit(&ALICE, FIRST);
    submit(&ALICE, SECOND);
    advance(System::block_number() + 1);
    submit(&ALICE, REFRESH);
    let source = Governance::proposal_scheduled_maturity_epoch(DOMAIN, FIRST).unwrap();
    let refresh_maturity = source + 1;
    // One productive phase per block: finishing the first maturity epoch before
    // visiting the next one shifts the refresh to its following physical block.
    let refresh = refresh_maturity + 1;
    let due = source + lookback;
    let refresh_due = refresh + lookback;
    let due_service = due + 2;
    let refresh_service = refresh_due + 2;
    assert_eq!(Governance::proposal_scheduled_maturity_epoch(DOMAIN, SECOND), Some(source));
    assert_eq!(Governance::proposal_scheduled_maturity_epoch(DOMAIN, REFRESH), Some(refresh_maturity));

    cast(FIRST, refreshed);
    cast(SECOND, expiring);
    cast(REFRESH, refreshed);
    let receipt = Staking::staked_asset_id(DOMAIN).unwrap();
    let custody = governance_vote_power_custody_account();
    let custody_before = Assets::balance(receipt, &custody);
    assert_eq!(custody_before, voters.len() as u128 * 1000);
    advance(source - 1);
    assert_eq!(LastProcessedEpoch::<Runtime>::get(), source - 1);
    assert!(expiry_accounts(due).is_empty());
    assert!(voters.iter().all(|who| Governance::winning_vote_window(DOMAIN, who).is_none()));

    advance(source);
    assert_approved(FIRST, source);
    assert_approved(SECOND, source);
    assert_eq!(ExpiryArrivalReservations::<Runtime>::get(), (source, 512));
    let due_fifo = expiry_accounts(due);
    let members = |accounts: &[AccountId]| accounts.iter().cloned().collect::<std::collections::BTreeSet<_>>();
    assert_eq!(due_fifo.len(), voters.len());
    assert_eq!(members(&due_fifo), members(&voters));

    advance(refresh_maturity);
    assert_eq!(LastProcessedEpoch::<Runtime>::get(), source);
    assert_eq!(Governance::proposal_scheduled_maturity_epoch(DOMAIN, REFRESH), Some(refresh_maturity));
    advance(refresh);
    assert_approved(REFRESH, refresh);
    assert_eq!(ExpiryArrivalReservations::<Runtime>::get(), (refresh, 256));
    let refresh_fifo = expiry_accounts(refresh_due);
    assert_eq!(refresh_fifo.len(), refreshed.len());
    assert_eq!(members(&refresh_fifo), members(refreshed));
    assert_eq!(expiry_accounts(due), due_fifo);

    advance(due_service - 1);
    assert_eq!(LastProcessedEpoch::<Runtime>::get(), due - 1);
    assert_eq!(expiry_accounts(due), due_fifo);
    for (accounts, wins, width) in [(refreshed, 2, 20), (expiring, 1, 16)] {
      for who in accounts {
        let original = Governance::winning_vote_window(DOMAIN, who).unwrap();
        assert_eq!(original.rolling_sum, wins);
        assert_eq!(original.encoded_size(), width);
      }
    }

    // The preceding maturities each took a separate block to finish the epoch.
    // With catch-up limited to one epoch per block, expiry runs two blocks late.
    advance(due_service);
    assert_eq!(LastProcessedEpoch::<Runtime>::get(), due);
    assert!(expiry_accounts(due).is_empty());
    assert_eq!(expiry_accounts(refresh_due), refresh_fifo);
    assert_eq!(
      evictions(due),
      due_fifo.iter().filter(|who| expiring.contains(who)).cloned().collect::<Vec<_>>(),
    );
    for who in expiring {
      assert!(Governance::winning_vote_window(DOMAIN, who).is_none());
      assert_eq!(Governance::participation_totals(DOMAIN, who).winning_participations, 1);
    }
    for who in refreshed {
      let live = Governance::winning_vote_window(DOMAIN, who).unwrap();
      assert_eq!((live.last_epoch, live.rolling_sum, live.encoded_size()), (due, 1, 16));
      assert_eq!(live.epochs.iter().flat_map(|slot| slot.item_ids.iter().copied()).collect::<Vec<_>>(), vec![REFRESH]);
      assert_eq!(Governance::participation_totals(DOMAIN, who).winning_participations, 2);
    }
    advance(refresh_service - 1);
    assert_eq!(LastProcessedEpoch::<Runtime>::get(), refresh_due - 1);
    assert_eq!(expiry_accounts(refresh_due), refresh_fifo);
    advance(refresh_service);
    assert_eq!(LastProcessedEpoch::<Runtime>::get(), refresh_due);
    assert_eq!(evictions(refresh_due), refresh_fifo);
    assert!(expiry_accounts(refresh_due).is_empty());
    assert!(voters.iter().all(|who| Governance::winning_vote_window(DOMAIN, who).is_none()));
    assert_eq!(Assets::balance(receipt, &custody), custody_before);
    #[cfg(feature = "try-runtime")]
    Governance::try_state(refresh_service).unwrap();
    println!(
      "ORDINARY_MIXED_EXPIRY source={source} refreshMaturity={refresh_maturity} refresh={refresh} due={due} serviced={due_service} finalDue={refresh_due} finalService={refresh_service} rotated=256 evicted=256 originals=20B/16B",
    );
  });
}

#[test]
fn automatic_ordinary_maturity_reaches_four_wins_but_not_six_in_three_blocks() {
  let mut ext = new_test_ext();
  ext.state_version = StateVersion::V1;
  ext.execute_with(|| {
    type R = Runtime;
    assert_eq!(<R as pallet_governance::Config>::WinningVoteLookbackEpochs::get(), 3);
    assert_eq!(<R as pallet_governance::Config>::MaxMaturingProposalsPerBlock::get(), 2);
    assert_eq!(<R as pallet_governance::Config>::MaxMaturingProposalsPerEpoch::get(), 4);
    assert_eq!(<R as pallet_governance::Config>::MaxEpochCatchUpPerBlock::get(), 1);
    initialize(1);
    let voters = funded_voters(COHORT);
    for id in 0..4 {
      submit(&ALICE, id);
    }
    let source = Governance::proposal_scheduled_maturity_epoch(DOMAIN, 0).unwrap();
    advance(System::block_number() + 1);
    for id in 4..6 {
      submit(&ALICE, id);
    }
    for id in 0..6 {
      assert_eq!(
        Governance::proposal_scheduled_maturity_epoch(DOMAIN, id),
        Some(source + u32::from(id >= 4)),
      );
      cast(id, &voters);
    }
    let receipt = Staking::staked_asset_id(DOMAIN).unwrap();
    let custody = governance_vote_power_custody_account();
    let custody_before = Assets::balance(receipt, &custody);
    assert_eq!(custody_before, COHORT as u128 * 1000);
    advance(source - 1);
    assert!(voters.iter().all(|who| Governance::winning_vote_window(DOMAIN, who).is_none()));

    let check_windows = |last_epoch, ids: &[u32], width| {
      let mut expected = ids.to_vec();
      expected.sort_unstable();
      for who in &voters {
        let original = Governance::winning_vote_window(DOMAIN, who).unwrap();
        let mut actual = original.epochs.iter().flat_map(|slot| slot.item_ids.iter().copied()).collect::<Vec<_>>();
        actual.sort_unstable();
        assert_eq!(actual, expected);
        assert_eq!((original.last_epoch, original.rolling_sum, original.encoded_size()), (last_epoch, ids.len() as u32, width));
      }
    };
    for (delta, approvals, ids, width, last_win) in [
      (0, &[0, 1][..], &[0, 1][..], 20, 0),
      (1, &[2, 3][..], &[0, 1, 2, 3][..], 28, 1),
      (2, &[][..], &[0, 1, 2, 3][..], 28, 1),
      (3, &[4, 5][..], &[2, 3, 4, 5][..], 28, 3),
    ] {
      advance(source + delta);
      let resolved = System::events().into_iter().filter_map(|record| match record.event {
        RuntimeEvent::Governance(pallet_governance::Event::ProposalResolved { domain, item_id, epoch, winner_count, .. }) => {
          assert_eq!((domain, epoch, winner_count), (DOMAIN, source + delta, COHORT as u32));
          Some(item_id)
        }
        _ => None,
      }).collect::<Vec<_>>();
      assert_eq!(resolved, approvals);
      for &id in approvals {
        assert_approved(id, source + delta);
      }
      check_windows(source + last_win, ids, width);
      let due = source + delta + 3;
      assert_eq!(expiry_accounts(due).len(), if approvals.is_empty() { 0 } else { COHORT });
      if delta == 2 {
        assert_eq!(LastProcessedEpoch::<Runtime>::get(), source);
        assert_eq!(Governance::proposal_scheduled_maturity_epoch(DOMAIN, 4), Some(source + 1));
      }
    }
    let final_due = source + 6;
    let first_fifo = expiry_accounts(source + 3);
    let second_fifo = expiry_accounts(source + 4);
    let final_fifo = expiry_accounts(final_due);
    assert_eq!(first_fifo, second_fifo);
    assert_eq!(second_fifo, final_fifo);
    advance(final_due);
    assert_eq!(LastProcessedEpoch::<Runtime>::get(), source + 3);
    assert!(expiry_accounts(source + 3).is_empty());
    assert!(evictions(source + 3).is_empty());
    check_windows(source + 3, &[2, 3, 4, 5], 28);

    advance(final_due + 1);
    assert_eq!(LastProcessedEpoch::<Runtime>::get(), source + 4);
    assert!(expiry_accounts(source + 4).is_empty());
    assert!(evictions(source + 4).is_empty());
    check_windows(source + 4, &[4, 5], 20);

    advance(final_due + 3);
    assert_eq!(LastProcessedEpoch::<Runtime>::get(), final_due);
    assert_eq!(evictions(final_due), final_fifo);
    assert!(expiry_accounts(final_due).is_empty());
    assert!(voters.iter().all(|who| Governance::winning_vote_window(DOMAIN, who).is_none()));
    assert_eq!(Assets::balance(receipt, &custody), custody_before);
    #[cfg(feature = "try-runtime")]
    Governance::try_state(final_due + 3).unwrap();
    println!(
      "ORDINARY_AUTOMATIC_WINDOW source={source} winnersPerProposal={COHORT} resolutions=[2,2,0,2] widest=28B retained=20B finalDue={final_due} finalService={}",
      final_due + 3,
    );
  });
}
