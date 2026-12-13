//! Signed proposal admission, ballots and expiry in native block fragments.
use super::*;
use crate::{
  AccountId, Assets, EXISTENTIAL_DEPOSIT, Governance, Staking,
  configs::governance_config::governance_vote_power_custody_account,
  tests::governance_integration_tests::ordinary_expiry::{
    COHORT, DOMAIN, FIRST, REFRESH, SECOND, advance, assert_approved, cast, evictions,
    expiry_accounts, initialize, intent_calls, submit,
  },
};
use pallet_governance::{
  ExpiryArrivalReservations, LastProcessedEpoch, ProposalCadenceMode, ProposalPayloadKind,
  ProposalVoteKind,
};
use polkadot_sdk::sp_keyring::Sr25519Keyring;

#[path = "ordinary_reward_funding.rs"]
mod funding;
#[path = "ordinary_reward_gap.rs"]
mod gap;

#[test]
fn signed_closing_ballots_and_mixed_expiry_share_a_contiguous_aura_suffix() {
  replay_ballots(COHORT - 1, 1, None);
}

#[test]
#[ignore = "384 ballot blocks plus independent Aura imports; run the exact qualification test"]
fn all_ordinary_ballots_and_mixed_expiry_share_a_contiguous_aura_suffix() {
  replay_ballots(0, 2, None);
}

#[test]
#[ignore = "requires the verified native ballot-parent checkpoint and independent Aura imports"]
fn all_ordinary_ballots_and_mixed_expiry_extend_the_verified_checkpoint() {
  replay_ballots(0, 2, Some(gap::verified_checkpoint_input()));
}

fn signed_admission_prefix(
  mut storage: Storage,
  mut parent: Header,
  signer: &sr25519::Pair,
) -> (Storage, Header) {
  let author = AccountId::from(signer.public());
  let number = *parent.number();
  let initial_nonce =
    TestExternalities::new(storage.clone()).execute_with(|| System::account_nonce(&author));
  let mut nonce = initial_nonce;
  let mut admitted = Vec::new();
  for items in [&[FIRST, SECOND][..], &[REFRESH][..]] {
    let cutoff = *parent.number() + 1;
    let mut calls = Vec::new();
    for &item in items {
      let (hash, packet) = intent_calls(item);
      admitted.push((item, hash, cutoff));
      calls.extend(packet);
    }
    let script = calls
      .iter()
      .enumerate()
      .map(|(index, call)| (signer, nonce + index as u32, call))
      .collect::<Vec<_>>();
    let fee_before = TestExternalities::new(storage.clone()).execute_with(|| {
      assert_eq!(
        Governance::active_proposal_ids(DOMAIN).len(),
        admitted.len() - items.len()
      );
      assert_eq!(System::account_nonce(&author), nonce);
      Balances::free_balance(&author)
    });
    let authored = author_complete_block_after_with_context(
      storage,
      &[],
      &parent,
      cutoff,
      UserDemand::ActorOnly,
      signer,
      nonce,
      &BTreeMap::new(),
      &script,
      inherent_data_for(&parent, cutoff),
    );
    assert_eq!(authored.metrics.user_calls, script.len() as u32);
    let sealed = assert_complete_block_replays_with_aura(&authored);
    assert_eq!(*sealed.parent_hash(), parent.hash());
    parent = sealed;
    storage = authored.post_state;
    nonce += script.len() as u32;
    TestExternalities::new(storage.clone()).execute_with(|| {
      assert_eq!(System::account_nonce(&author), nonce);
      assert!(Balances::free_balance(&author) < fee_before);
      assert_eq!(
        Governance::active_proposal_ids(DOMAIN).len(),
        admitted.len()
      );
      for &(item, hash, submitted) in &admitted {
        let metadata = Governance::proposal_metadata(DOMAIN, item).unwrap();
        assert_eq!(metadata.payload_hash, hash);
        assert_eq!(metadata.payload_kind, ProposalPayloadKind::Intent);
        assert_eq!(metadata.cadence_mode, ProposalCadenceMode::Ordinary);
        assert_eq!(
          Governance::proposal_author(DOMAIN, item),
          Some(author.clone())
        );
        let due = Governance::proposal_scheduled_maturity_epoch(DOMAIN, item).unwrap();
        let timing = Governance::proposal_timing(DOMAIN, item).unwrap();
        assert_eq!(timing.ordinary_primary_close_epoch, due);
        assert_eq!(
          timing.ordinary_primary_open_epoch,
          submitted + crate::configs::governance_config::ProposalLeadInPeriod::get(),
        );
        assert!(
          Governance::payload_admission_witness(hash, (DOMAIN, ProposalPayloadKind::Intent))
            .is_none()
        );
        assert!(Governance::proposal_votes(DOMAIN, item).is_none());
      }
    });
  }
  assert_eq!(nonce - initial_nonce, 9);
  println!(
    "ORDINARY_SIGNED_ADMISSION start={} end={} proposals=3 calls=9 head={:?} root={:?}",
    number + 1,
    parent.number(),
    parent.hash(),
    parent.state_root(),
  );
  (storage, parent)
}

fn project_pre_vote_gap(target: u32) {
  use polkadot_sdk::frame_support::storage::storage_prefix;
  let from = System::block_number();
  assert!(from < target);
  let allowed = [
    ("System", "Number"),
    ("System", "Events"),
    ("System", "EventCount"),
    ("System", "EventTopics"),
    ("Governance", "LastProcessedEpoch"),
  ]
  .map(|(pallet, item)| storage_prefix(pallet.as_bytes(), item.as_bytes()));
  let immutable = || {
    let mut state = current_top_storage();
    state
      .top
      .retain(|key, _| !allowed.iter().any(|prefix| key.starts_with(prefix)));
    state.top
  };
  let before = immutable();
  // Only Governance's empty calendar advances here. Do not treat the projection
  // as execution of full blocks or a literal continuation from the signed prefix.
  advance(target);
  assert_eq!(
    immutable(),
    before,
    "the gap must preserve all non-clock state"
  );
  // The skipped interval supplies opaque hash values, not historical headers.
  prepare_canonical_system_hash_window(target);
  println!(
    "ORDINARY_PRE_VOTE_GAP from={from} to={target} governance_hook_only=true hash_history_opaque=true literal_history=false"
  );
}

fn vote_signers(pending: usize) -> [Vec<sr25519::Pair>; 2] {
  [0, 1].map(|group| {
    // Match indices in the electorate. Keys are local development fixtures.
    let closing = [Sr25519Keyring::Bob, Sr25519Keyring::Charlie][group];
    (0..pending - 1)
      .map(|index| Sr25519Keyring::numeric(group * COHORT + index))
      .chain([closing.pair()])
      .collect::<Vec<_>>()
  })
}

fn replay_ballots(
  prepared: usize,
  calls_per_block: usize,
  checkpoint: Option<(TestExternalities, Header)>,
) {
  let signer = Sr25519Keyring::Alice.pair();
  let author = AccountId::from(signer.public());
  let pending = COHORT - prepared;
  assert!(pending > 0 && calls_per_block > 0);
  let blocks_per_item = pending.div_ceil(calls_per_block);
  let ballot_blocks = (3 * blocks_per_item) as u32;
  let pairs = vote_signers(pending);
  let literal = checkpoint.is_some();
  assert!(!literal || prepared == 0);
  let mut ext;
  let mut checkpoint_head = None;
  let (voters, receipt) = if prepared == 0 {
    let seal;
    (ext, seal) = checkpoint.unwrap_or_else(|| {
      let (funded, head) = funding::signed_prefix(&signer, pairs.iter().flatten());
      let (storage, seal) = signed_admission_prefix(funded, head, &signer);
      (TestExternalities::new(storage), seal)
    });
    assert_construction_parent_matches_state(&mut ext, &seal);
    let receipt = ext.execute_with(|| {
      assert_eq!(System::account_nonce(&author), 1 + (4 * COHORT) as u32 + 9);
      Staking::staked_asset_id(DOMAIN).unwrap()
    });
    if literal {
      checkpoint_head = Some(seal);
    }
    (
      pairs.each_ref().map(|group| {
        group
          .iter()
          .map(|pair| AccountId::from(pair.public()))
          .collect()
      }),
      receipt,
    )
  } else {
    ext = TestExternalities::new(reference_genesis_storage(&[]));
    ext.execute_with(|| {
      initialize(1);
      // The reference preset already registers this asset for staking and endows Alice.
      assert!(Assets::balance(DOMAIN, &author) > 2 * COHORT as u128 * 1100 + 1000);
      assert!(Staking::staked_asset_id(DOMAIN).is_some());
      assert_ok!(Staking::stake(
        RuntimeOrigin::signed(author.clone()),
        DOMAIN,
        1000
      ));
      let voters = [0u32, 1].map(|group| {
        (0..COHORT)
          .map(|index| {
            let mut bytes = [0x59; 32];
            bytes[..16].copy_from_slice(b"deos/signed/vote");
            bytes[24..28].copy_from_slice(&group.to_le_bytes());
            bytes[28..].copy_from_slice(&(index as u32).to_le_bytes());
            let account = if index >= prepared {
              AccountId::from(pairs[group as usize][index - prepared].public())
            } else {
              AccountId::new(bytes)
            };
            advance(System::block_number() + 1);
            assert_ok!(Balances::transfer_keep_alive(
              RuntimeOrigin::signed(author.clone()),
              account.clone().into(),
              5 * EXISTENTIAL_DEPOSIT,
            ));
            assert_ok!(Assets::transfer(
              RuntimeOrigin::signed(author.clone()),
              DOMAIN,
              account.clone().into(),
              1100,
            ));
            assert_ok!(Staking::stake(
              RuntimeOrigin::signed(account.clone()),
              DOMAIN,
              1000
            ));
            account
          })
          .collect::<Vec<_>>()
      });
      submit(&author, FIRST);
      submit(&author, SECOND);
      advance(System::block_number() + 1);
      submit(&author, REFRESH);
      (voters, Staking::staked_asset_id(DOMAIN).unwrap())
    })
  };
  let source = ext.execute_with(|| {
    let source = Governance::proposal_scheduled_maturity_epoch(DOMAIN, FIRST).unwrap();
    assert_eq!(
      Governance::proposal_scheduled_maturity_epoch(DOMAIN, SECOND),
      Some(source)
    );
    assert_eq!(
      Governance::proposal_scheduled_maturity_epoch(DOMAIN, REFRESH),
      Some(source + 1)
    );
    let parent_number = source - ballot_blocks - 1;
    for (item, group) in [(FIRST, 0), (SECOND, 1), (REFRESH, 0)] {
      if prepared != 0 {
        cast(item, &voters[group][..prepared]);
      } else {
        assert!(Governance::proposal_votes(DOMAIN, item).is_none());
        assert!(
          Governance::proposal_timing(DOMAIN, item)
            .unwrap()
            .effective_primary_open_epoch
            <= parent_number
        );
      }
    }
    if let Some(head) = &checkpoint_head {
      assert_eq!(System::block_number(), parent_number);
      assert_eq!(*head.number(), parent_number);
    } else {
      assert!(System::block_number() < parent_number);
      if prepared == 0 {
        project_pre_vote_gap(parent_number);
      } else {
        advance(parent_number);
      }
    }
    assert_eq!(LastProcessedEpoch::<Runtime>::get(), parent_number);
    assert!(
      voters
        .iter()
        .flatten()
        .all(|who| Governance::winning_vote_window(DOMAIN, who).is_none())
    );
    source
  });
  let start = source - ballot_blocks;
  let mut storage = ext.execute_with(current_top_storage);
  let mut parent =
    checkpoint_head.unwrap_or_else(|| parent_header_for(storage.clone(), &[], start - 1));
  if prepared == 0 && !literal {
    assert_construction_parent_matches_state(&mut ext, &parent);
  }
  let custody = governance_vote_power_custody_account();
  let refresh = source + 2;
  let due = source + 3;
  let refresh_due = refresh + 3;
  let service = due + 2;
  let refresh_service = refresh_due + 2;
  let mut first_fifo = Vec::new();
  let mut second_fifo = Vec::new();
  let mut total_signed = 0;
  // Fully signed electors have already submitted their stake at nonce zero.
  let initial_nonce = u32::from(prepared == 0);
  let stages = [
    (FIRST, 0, initial_nonce),
    (SECOND, 1, initial_nonce),
    (REFRESH, 0, initial_nonce + 1),
  ];
  for number in start..=refresh_service {
    let offset = (number - start) as usize;
    let batch = stages
      .get(offset / blocks_per_item)
      .map(|&(item, group, nonce)| {
        let begin = offset % blocks_per_item * calls_per_block;
        let end = (begin + calls_per_block).min(pending);
        (item, group, nonce, begin..end)
      });
    let vote = batch.as_ref().map(|(item_id, _, _, _)| {
      RuntimeCall::Governance(pallet_governance::Call::cast_vote {
        domain: DOMAIN,
        item_id: *item_id,
        vote: ProposalVoteKind::Aye,
      })
    });
    let script = batch
      .as_ref()
      .zip(vote.as_ref())
      .map(|((_, group, nonce, range), call)| {
        pairs[*group][range.clone()]
          .iter()
          .map(|pair| (pair, *nonce, call))
          .collect::<Vec<_>>()
      })
      .unwrap_or_default();
    let fee_before = batch.as_ref().map(|(_, group, _, range)| {
      TestExternalities::new(storage.clone()).execute_with(|| {
        voters[*group][prepared + range.start..prepared + range.end]
          .iter()
          .map(Balances::free_balance)
          .collect::<Vec<_>>()
      })
    });
    let authored = author_complete_block_after_with_context(
      storage,
      &[],
      &parent,
      number,
      UserDemand::ActorOnly,
      &signer,
      0,
      &BTreeMap::new(),
      &script,
      inherent_data_for(&parent, number),
    );
    assert_eq!(authored.metrics.user_calls, script.len() as u32);
    total_signed += script.len();
    let sealed = assert_complete_block_replays_with_aura(&authored);
    assert_eq!(*sealed.parent_hash(), parent.hash());
    if literal && number == start {
      assert_eq!(script.len(), calls_per_block);
      println!(
        "ORDINARY_BALLOT_CHECKPOINT_JOIN block={number} parent={:?} signedVotes={} stateRoot={:?}",
        sealed.parent_hash(),
        script.len(),
        sealed.state_root(),
      );
    }
    parent = sealed;
    storage = authored.post_state;

    TestExternalities::new(storage.clone()).execute_with(|| {
      if let Some((item, group, nonce, range)) = batch {
        let votes = Governance::proposal_votes(DOMAIN, item).unwrap();
        assert_eq!(votes.ayes.len(), prepared + range.end);
        for (index, before) in range.zip(fee_before.unwrap()) {
          let who = &voters[group][prepared + index];
          assert_eq!(
            votes
              .ayes
              .iter()
              .filter(|ballot| &ballot.account == who)
              .count(),
            1
          );
          assert_eq!(System::account_nonce(who), nonce + 1);
          assert!(Balances::free_balance(who) < before);
          assert_eq!(
            Governance::vote_power_custody(who, receipt).unwrap().amount,
            1000
          );
        }
      }
      match number {
        n if n == source => {
          assert_approved(FIRST, source);
          assert_approved(SECOND, source);
          assert_eq!(ExpiryArrivalReservations::<Runtime>::get(), (source, 512));
          first_fifo = expiry_accounts(due);
          assert_eq!(first_fifo.len(), 512);
          assert_eq!(
            first_fifo.iter().collect::<BTreeSet<_>>(),
            voters.iter().flatten().collect::<BTreeSet<_>>()
          );
        }
        n if n == refresh => {
          assert_approved(REFRESH, refresh);
          assert_eq!(ExpiryArrivalReservations::<Runtime>::get(), (refresh, 256));
          second_fifo = expiry_accounts(refresh_due);
          assert_eq!(second_fifo.len(), 256);
          assert_eq!(
            second_fifo.iter().collect::<BTreeSet<_>>(),
            voters[0].iter().collect::<BTreeSet<_>>()
          );
        }
        n if n == service - 1 => {
          assert_eq!(LastProcessedEpoch::<Runtime>::get(), due - 1);
          assert_eq!(expiry_accounts(due), first_fifo);
          for (group, width) in [20, 16].into_iter().enumerate() {
            for who in &voters[group] {
              assert_eq!(
                Governance::winning_vote_window(DOMAIN, who)
                  .unwrap()
                  .encoded_size(),
                width
              );
            }
          }
        }
        n if n == service => {
          assert_eq!(LastProcessedEpoch::<Runtime>::get(), due);
          assert!(expiry_accounts(due).is_empty());
          assert_eq!(expiry_accounts(refresh_due), second_fifo);
          assert_eq!(
            evictions(due),
            first_fifo
              .iter()
              .filter(|who| voters[1].contains(who))
              .cloned()
              .collect::<Vec<_>>()
          );
          for who in &voters[0] {
            let live = Governance::winning_vote_window(DOMAIN, who).unwrap();
            assert_eq!(
              (live.last_epoch, live.rolling_sum, live.encoded_size()),
              (due, 1, 16)
            );
          }
        }
        n if n == refresh_service => {
          assert_eq!(LastProcessedEpoch::<Runtime>::get(), refresh_due);
          assert!(expiry_accounts(refresh_due).is_empty());
          assert_eq!(evictions(refresh_due), second_fifo);
          assert!(
            voters
              .iter()
              .flatten()
              .all(|who| Governance::winning_vote_window(DOMAIN, who).is_none())
          );
          assert_eq!(
            Assets::balance(receipt, &custody),
            (2 * COHORT) as u128 * 1000
          );
        }
        _ => {}
      }
    });
  }
  assert_eq!(total_signed, 3 * pending);
  println!(
    "ORDINARY_REWARD_AURA_SUFFIX start={start} end={refresh_service} signedVotes={total_signed} preparedVotes={} service={service} fromVerifiedCheckpoint={literal} head={:?} root={:?}",
    3 * prepared,
    parent.hash(),
    parent.state_root(),
  );
}
