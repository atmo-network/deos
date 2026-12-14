//! Mixed Governance and queue service on a contiguous native suffix of a prepared parent.
use super::*;
use crate::{
  Governance, Staking,
  configs::{
    DmpFixedWeight, MessageQueueServiceWeight, XcmpRegisteredFixedWeight,
    governance_config::{
      GovernanceFixedWeight, ProposalEnactmentDelay, ProposalLeadInPeriod, ProposalVotingPeriod,
    },
  },
  tests::governance_integration_tests::ordinary_expiry::{DOMAIN, submit},
};
use pallet_governance::{
  CurrentEpochServicePhase, EpochServicePhase, ExpiryBuckets,
  FinalizedProposalOutcomeExpiryBuckets, LastProcessedEpoch, PendingEnactments,
  ProposalMaturityBuckets,
};
use polkadot_sdk::{
  cumulus_pallet_aura_ext::BlockExecutor,
  cumulus_pallet_parachain_system::{LastDmqMqcHead, ProcessedDownwardMessages},
  frame_support::{
    dispatch::DispatchClass,
    traits::{ExecuteBlock, Hooks},
  },
  pallet_message_queue::Event as MqEvent,
  sp_keyring::Sr25519Keyring,
};

type W = crate::weights::pallet_governance::SubstrateWeight<Runtime>;
const FIRST: u32 = 200_001;
const END: u32 = FIRST + 16;
const OLD_PENDING: u32 = 1;
const OLD_TERMINAL: u32 = 2;
const OLD_REWARD: u32 = 3;

fn prepare(
  parent: Storage,
  author: &crate::AccountId,
  extra_head_maturities: u32,
) -> (Storage, Vec<(u32, u32)>) {
  TestExternalities::new(parent).execute_with(|| {
    let delay = ProposalEnactmentDelay::get();
    let lead = ProposalLeadInPeriod::get();
    let voting = ProposalVotingPeriod::get();
    let retention =
      <Runtime as pallet_governance::Config>::FinalizedProposalOutcomeRetentionEpochs::get();
    let lookback = <Runtime as pallet_governance::Config>::WinningVoteLookbackEpochs::get();
    let old = [
      (OLD_PENDING, FIRST - delay, true),
      (OLD_TERMINAL, FIRST - 2 - retention, false),
      (OLD_REWARD, FIRST - 2 - lookback, true),
    ];
    let maturities: Vec<_> = [FIRST - 2, FIRST - 1]
      .into_iter()
      .chain((FIRST..=END).step_by(4))
      .enumerate()
      .map(|(i, due)| (10 + i as u32, due))
      .chain((0..extra_head_maturities).map(|i| (100 + i, FIRST - 2)))
      .collect();

    assert_ok!(Staking::stake(
      RuntimeOrigin::signed(author.clone()),
      DOMAIN,
      1000
    ));
    // These are actual submissions and ballot cutoffs, but the quiet clock intervals in
    // this parent are projected. There are no writes to the due schedule during replay.
    let early = old.map(|(item, due, _)| (item, due));
    for (item, due) in early.into_iter().chain(maturities.iter().copied()) {
      System::set_block_number(due - lead - voting);
      submit(author, item);
      assert_eq!(
        Governance::proposal_scheduled_maturity_epoch(DOMAIN, item),
        Some(due)
      );
    }
    for (item, due) in [
      (OLD_PENDING, FIRST - delay),
      (OLD_REWARD, FIRST - 2 - lookback),
    ]
    .into_iter()
    .chain(maturities.iter().copied())
    {
      System::set_block_number(due - voting + 1);
      assert_ok!(Governance::cast_vote(
        RuntimeOrigin::signed(author.clone()),
        DOMAIN,
        item,
        pallet_governance::ProposalVoteKind::Aye,
      ));
    }
    for (item, due, expected_approval) in old {
      System::set_block_number(due);
      LastProcessedEpoch::<Runtime>::put(due - 1);
      CurrentEpochServicePhase::<Runtime>::put(EpochServicePhase::Maturing);
      Governance::on_initialize(due);
      use pallet_governance::FinalizedProposalOutcome::Approved;
      let outcome = Governance::finalized_proposal_outcome(DOMAIN, item).unwrap();
      assert_eq!(matches!(outcome, Approved { .. }), expected_approval);
      if item == OLD_PENDING {
        // Clear its earlier reward ticket; the newer reward stays owned by the first
        // incomplete epoch, alongside the terminal record from the rejected proposal.
        let early_expiry = due + lookback;
        System::set_block_number(early_expiry);
        LastProcessedEpoch::<Runtime>::put(early_expiry - 1);
        CurrentEpochServicePhase::<Runtime>::put(EpochServicePhase::Maturing);
        Governance::on_initialize(early_expiry);
      }
    }
    let para = ParaId::from(1000u32);
    let sovereign: crate::AccountId = Sibling::from(para).into_account_truncating();
    let amount = 10_000 * crate::EXISTENTIAL_DEPOSIT;
    assert_ok!(Balances::transfer_keep_alive(
      RuntimeOrigin::signed(author.clone()),
      MultiAddress::Id(sovereign),
      2 * amount,
    ));
    let bob = Sr25519Keyring::Bob.to_account_id();
    let paid = VersionedXcm::from(paid_transfer(amount, &bob).1).encode();
    crate::MessageQueue::enqueue_message(
      paid.as_slice().try_into().unwrap(),
      AggregateMessageOrigin::Sibling(para),
    );
    System::set_block_number(FIRST - 1);
    prepare_canonical_system_hash_window(FIRST - 1);
    LastProcessedEpoch::<Runtime>::put(FIRST - 3);
    CurrentEpochServicePhase::<Runtime>::put(EpochServicePhase::Maturing);
    System::reset_events();
    assert_eq!(
      Governance::proposal_pending_enactment_at(DOMAIN, OLD_PENDING),
      Some(FIRST)
    );
    assert_eq!(
      FinalizedProposalOutcomeExpiryBuckets::<Runtime>::get(FIRST - 2).len(),
      1
    );
    assert_eq!(ExpiryBuckets::<Runtime>::get(FIRST - 2).len(), 1);
    (current_top_storage(), maturities)
  })
}

fn debt(through: u32) -> [usize; 4] {
  let length = |n: u32, epoch| if epoch <= through { n as usize } else { 0 };
  [
    ProposalMaturityBuckets::<Runtime>::iter()
      .map(|(epoch, b)| length(b.len() as u32, epoch))
      .sum(),
    FinalizedProposalOutcomeExpiryBuckets::<Runtime>::iter()
      .map(|(epoch, b)| length(b.len() as u32, epoch))
      .sum(),
    ExpiryBuckets::<Runtime>::iter()
      .map(|(epoch, b)| length(b.len() as u32, epoch))
      .sum(),
    PendingEnactments::<Runtime>::get()
      .iter()
      .filter(|touch| {
        Governance::proposal_pending_enactment_at(touch.domain, touch.item_id)
          .is_some_and(|due| due <= through)
      })
      .count(),
  ]
}

fn import_sample(authored: &AuthoredBlock, parent: &Header) -> (Header, Weight, u128, usize) {
  let mut ext = TestExternalities::new(authored.pre_state.clone());
  let sealed = ext.execute_with(|| seal_complete_native_block(&authored.block));
  assert_eq!(sealed.header.parent_hash(), &parent.hash());
  let recorder = Recorder::<polkadot_sdk::sp_core::Blake2Hasher>::default();
  ext.register_extension(ProofSizeExt::new(RecordingProofSizeProvider::new(
    recorder.clone(),
  )));
  // Prechecks decide before recording starts; the recorder sees block execution only.
  ext.execute_with(|| {
    crate::apis::validate_context_inherent_geometry(&authored.inherent_data).unwrap();
    assert!(
      authored
        .inherent_data
        .check_extrinsics(&sealed.clone().into())
        .ok()
    );
  });
  let elapsed = ext.execute_with_recorder(recorder.clone(), || {
    let start = std::time::Instant::now();
    <BlockExecutor<Runtime, Executive> as ExecuteBlock<Block>>::execute_block(
      sealed.clone().into(),
    );
    start.elapsed().as_nanos()
  });
  let compact = recorder
    .to_storage_proof()
    .to_compact_proof::<polkadot_sdk::sp_core::Blake2Hasher>(*parent.state_root())
    .unwrap()
    .encoded_size();
  assert_no_auxiliary_block_overlay(&ext);
  ext.commit_all().unwrap();
  assert_eq!(ext.backend.root(), sealed.header.state_root());
  let mandatory = ext.execute_with(|| {
    assert_eq!(current_top_storage().top, authored.post_state.top);
    *System::block_weight().get(DispatchClass::Mandatory)
  });
  (sealed.header, mandatory, elapsed, compact)
}

fn excess(weight: Weight, quarter: Weight) -> [u64; 2] {
  [
    weight.ref_time().saturating_sub(quarter.ref_time()),
    weight.proof_size().saturating_sub(quarter.proof_size()),
  ]
}

#[path = "governance_calendar_prework.rs"]
mod prework;

type MaturitySchedule = Vec<(u32, u32)>;

fn first_parent(signer: &sr25519::Pair) -> (Storage, Header, MessageQueueChain, MaturitySchedule) {
  first_parent_with_extra_head_maturities(signer, 0)
}

fn first_parent_with_extra_head_maturities(
  signer: &sr25519::Pair,
  extra_head_maturities: u32,
) -> (Storage, Header, MessageQueueChain, MaturitySchedule) {
  let author = crate::AccountId::from(signer.public());
  let genesis = reference_genesis_storage(&[]);
  let genesis_header = parent_header_for(genesis.clone(), &[], 0);
  let mut mq = MessageQueueChain::default();
  let warm_message = InboundDownwardMessage {
    sent_at: 1,
    msg: VersionedXcm::from(subscription(1)).encode(),
  };
  mq.extend_downward(&warm_message);
  let warm = author_complete_block_after_with_context(
    genesis,
    &[],
    &genesis_header,
    1,
    UserDemand::ActorOnly,
    signer,
    0,
    &BTreeMap::new(),
    &[],
    reward_expiry::parent_context(&genesis_header, 1, &[warm_message], &mq),
  );
  let (storage, maturities) = prepare(warm.post_state, &author, extra_head_maturities);
  let parent = parent_header_for(storage.clone(), &[], FIRST - 1);
  (storage, parent, mq, maturities)
}

fn first_fixed_screen() -> (Weight, Weight, Weight) {
  let budget = BlockResourceBudgetValue::get();
  let fixed = budget.fixed_envelope();
  let quarter = budget.maximum_block() / 4;
  assert_eq!(quarter, Weight::from_parts(500_000_000_000, 2_621_440));
  assert_eq!(
    MessageQueueServiceWeight::get(),
    Weight::from_parts(350_000_000_000, 875_000)
  );
  let zero_ingress = fixed - DmpFixedWeight::get() - XcmpRegisteredFixedWeight::get();
  let retained = zero_ingress - GovernanceFixedWeight::get();
  (quarter, fixed, retained)
}

#[test]
fn mixed_calendar_with_sparse_maturities_and_live_ingress_preserves_custody() {
  use pallet_governance::{Event, WeightInfo as _};
  let signer = Sr25519Keyring::Alice.pair();
  let bob = Sr25519Keyring::Bob.to_account_id();
  let (mut storage, mut parent, mut mq, maturities) = first_parent(&signer);
  let (quarter, fixed, retained) = first_fixed_screen();
  let common = W::service_pending_enactments(4) + W::service_epoch_catch_up();
  let mut previous_lag = 2;
  let mut previous_id =
    polkadot_sdk::sp_io::hashing::blake2_256(&VersionedXcm::from(subscription(1)).encode());
  let mut totals = [0; 4];
  for number in FIRST..=END {
    let (due_before, phase, head, head_due, bob_before) = TestExternalities::new(storage.clone())
      .execute_with(|| {
        let head = LastProcessedEpoch::<Runtime>::get() + 1;
        (
          debt(number),
          CurrentEpochServicePhase::<Runtime>::get(),
          head,
          [
            ProposalMaturityBuckets::<Runtime>::get(head).len(),
            FinalizedProposalOutcomeExpiryBuckets::<Runtime>::get(head).len(),
            ExpiryBuckets::<Runtime>::get(head).len(),
          ],
          Balances::free_balance(&bob),
        )
      });
    let (arm, bound) = match (phase, head_due) {
      (EpochServicePhase::Maturing, [n, _, _]) if n > 0 => {
        ("maturity", W::service_maturing_proposals(2))
      }
      (EpochServicePhase::Maturing | EpochServicePhase::FinalizedOutcome, [_, n, _]) if n > 0 => {
        ("terminal", W::service_finalized_proposal_outcomes(1024))
      }
      (_, [_, _, n]) if n > 0 => ("reward", W::service_expiring_accounts(512)),
      _ => ("empty", Weight::zero()),
    };
    let optimistic_arm = retained + common + bound;
    if number == FIRST {
      assert_eq!((arm, due_before), ("maturity", [3, 1, 1, 1]));
      assert!(optimistic_arm.ref_time() > quarter.ref_time());
      assert!(optimistic_arm.proof_size() > quarter.proof_size());
    }
    let arrivals = maturities.iter().filter(|(_, due)| *due == number).count();
    println!(
      "CALENDAR_RESERVE block={number} head={head} phase={arm} fixed={fixed:?} fixedExcess={:?} optimisticArm={optimistic_arm:?} optimisticArmExcess={:?}",
      excess(fixed, quarter),
      excess(optimistic_arm, quarter)
    );
    let message = InboundDownwardMessage {
      sent_at: number,
      msg: VersionedXcm::from(subscription(u64::from(number))).encode(),
    };
    let next_id = polkadot_sdk::sp_io::hashing::blake2_256(&message.msg);
    mq.extend_downward(&message);
    let data = reward_expiry::parent_context(&parent, number, &[message], &mq);
    let authored = author_complete_block_after_with_context(
      storage,
      &[],
      &parent,
      number,
      UserDemand::ActorOnly,
      &signer,
      0,
      &BTreeMap::new(),
      &[],
      data,
    );
    let (sealed, mandatory, ns, compact) = import_sample(&authored, &parent);
    let (due_after, resolved, moved, lag) = TestExternalities::new(authored.post_state.clone())
      .execute_with(|| {
        #[cfg(feature = "try-runtime")]
        assert_ok!(Governance::try_state(number));
        let mut resolved = 0;
        let mut moved = 0;
        let mut old_parent = false;
        let mut old_sibling = false;
        let mut pending = 0;
        for record in System::events() {
          match record.event {
            RuntimeEvent::Governance(Event::ProposalResolved { .. }) => resolved += 1,
            RuntimeEvent::Governance(Event::ProposalAutoFinalizationDeferred { .. }) => moved += 1,
            RuntimeEvent::Governance(Event::ProposalAdvisoryFinalized {
              item_id: OLD_PENDING,
              ..
            }) => pending += 1,
            RuntimeEvent::MessageQueue(MqEvent::Processed {
              id,
              origin,
              success,
              ..
            }) => {
              assert!(success);
              match origin {
                AggregateMessageOrigin::Parent => {
                  assert_eq!(id.0, previous_id);
                  assert!(!old_parent);
                  old_parent = true;
                }
                AggregateMessageOrigin::Sibling(para) => {
                  assert_eq!(para, ParaId::from(1000u32));
                  assert!(!old_sibling);
                  old_sibling = true;
                }
                _ => panic!("unexpected MQ origin"),
              }
            }
            RuntimeEvent::MessageQueue(
              MqEvent::ProcessingFailed { .. } | MqEvent::OverweightEnqueued { .. },
            ) => panic!("lost automatic service"),
            _ => (),
          }
        }
        assert!(old_parent);
        assert_eq!(old_sibling, number == FIRST);
        assert_eq!(Balances::free_balance(&bob) > bob_before, old_sibling);
        assert_eq!(pending, usize::from(number == FIRST));
        assert_eq!(ProcessedDownwardMessages::<Runtime>::get(), 1);
        assert_eq!(LastDmqMqcHead::<Runtime>::get().head(), mq.head());
        assert_eq!(
          crate::MessageQueue::footprint(AggregateMessageOrigin::Parent)
            .storage
            .count,
          1
        );
        (
          debt(number),
          resolved,
          moved,
          number - LastProcessedEpoch::<Runtime>::get(),
        )
      });
    assert_eq!(moved, 0, "this sparse fixture does not exercise deferral");
    assert_eq!(due_before[0], due_after[0] + resolved);
    for index in 0..4 {
      totals[index] += due_before[index].saturating_sub(due_after[index]);
    }
    assert!(
      lag >= previous_lag,
      "the installed cursor has no calendar recovery margin"
    );
    println!(
      "CALENDAR_IMPORT block={number} hash={:?} root={:?} arrivedMaturities={arrivals} resolved={resolved} moved={moved} dueBefore={due_before:?} dueAfter={due_after:?} lag={lag} mandatory={mandatory:?} nativeImportNs={ns} compactOriginalB={compact}",
      sealed.hash(),
      sealed.state_root()
    );
    previous_lag = lag;
    previous_id = next_id;
    parent = sealed;
    storage = authored.post_state;
  }
  assert!(
    totals.into_iter().all(|count| count > 0),
    "all four Governance owners must run"
  );
  assert!(previous_lag > 0);
}
