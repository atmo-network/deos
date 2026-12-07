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
    assert_ok!(create_test_asset(DOMAIN, &ALICE));
    assert_ok!(Staking::register_staking_asset(RuntimeOrigin::root(), DOMAIN));
    assert_ok!(mint_tokens(DOMAIN, &ALICE, &ALICE, 1100));
    assert_ok!(Staking::stake(RuntimeOrigin::signed(ALICE), DOMAIN, 1000));
    let voters: Vec<_> = (0..2 * COHORT)
      .map(|index| {
        let mut bytes = [0x59; 32];
        bytes[..20].copy_from_slice(b"deos/expiry/voter///");
        bytes[28..].copy_from_slice(&(index as u32).to_le_bytes());
        let voter = AccountId::new(bytes);
        advance(System::block_number() + 1);
        assert_eq!(System::account(&voter), Default::default());
        assert_ok!(Balances::transfer_keep_alive(
          RuntimeOrigin::signed(ALICE), voter.clone().into(), 2 * EXISTENTIAL_DEPOSIT,
        ));
        assert_ok!(mint_tokens(DOMAIN, &ALICE, &voter, 1100));
        assert_ok!(Staking::stake(RuntimeOrigin::signed(voter.clone()), DOMAIN, 1000));
        voter
      })
      .collect();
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
