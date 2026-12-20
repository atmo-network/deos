//! Signed native availability fixture adapted from formation_checks.rs.
//! No pending-row injection, direct acknowledgment call or queue service.
use super::*;
use codec::DecodeAll;
use frame_support::{traits::QueueFootprintQuery, StorageHasher, Twox64Concat};
use polkadot_primitives::{
  AvailabilityBitfield, BackedCandidate, CandidateCommitments, CandidateDescriptorV2,
  CommittedCandidateReceiptV2, CompactStatement, CoreIndex, GroupIndex, InherentData,
  OccupiedCoreAssumption, PersistedValidationData, SigningContext,
  UncheckedSignedAvailabilityBitfield, ValidatorIndex, ValidatorPair, ValidityAttestation,
};
use polkadot_runtime_parachains::{
  inclusion::{self, AggregateMessageOrigin, UmpQueueId},
  paras, scheduler, shared,
};
use rococo_runtime::{Header, MessageQueue, ParaInherent, RuntimeEvent};
use sp_runtime::{app_crypto::Pair, traits::Header as _};
use xcm::{
  latest::prelude::{SetTopic, Xcm},
  VersionedXcm,
};

fn ordinary(topic: u8) -> Vec<u8> {
  VersionedXcm::from(Xcm::<()>(vec![SetTopic([topic; 32])])).encode()
}

// Rococo uses u32 sizes. Check the entire fresh page at index zero, including
// unprocessed item headers: the footprint alone cannot detect reordering.
fn check_queue(para: ParaId, expected: &[Vec<u8>]) {
  let origin = AggregateMessageOrigin::Ump(UmpQueueId::Para(para));
  let mut key = frame_support::storage::storage_prefix(b"MessageQueue", b"Pages").to_vec();
  key.extend(Twox64Concat::hash(&origin.encode()));
  key.extend(Twox64Concat::hash(&0u32.encode()));
  let fp = MessageQueue::footprint(origin);
  let page = sp_io::storage::get(&key);
  let remaining = wk::relay_dispatch_queue_remaining_capacity(para);
  if expected.is_empty() {
    assert_eq!(fp, Default::default());
    assert!(page.is_none());
    assert!(!sp_io::storage::exists(remaining.as_ref()));
    return;
  }
  let cfg = configuration::ActiveConfig::<Runtime>::get();
  let count = expected.len() as u32;
  let size = expected.iter().map(|m| m.len() as u32).sum::<u32>();
  assert_eq!((fp.pages, fp.ready_pages), (1, 1));
  assert_eq!(
    (fp.storage.count, fp.storage.size),
    (count.into(), size.into())
  );
  assert_eq!(
    remaining.get(),
    Some((
      cfg.max_upward_queue_count - count,
      cfg.max_upward_queue_size - size
    ))
  );
  let mut heap = Vec::new();
  let mut last = 0;
  for body in expected {
    last = heap.len() as u32;
    (body.len() as u32, false).encode_to(&mut heap);
    heap.extend_from_slice(body);
  }
  assert_eq!(
    &page.unwrap()[..],
    (count, size, 0u32, 0u32, last, heap).encode()
  );
}

#[derive(Clone, Copy, PartialEq)]
enum Case {
  Ack,
  Ordinary,
  Mixed,
  Replay,
  OtherOrigin,
  NearMiss,
}

fn exercise(case: Case) {
  build_ext().execute_with(|| {
    let ch = HrmpChannelId {
      sender: 2000.into(),
      recipient: 1000.into(),
    };
    let close = || {
      assert_ok!(Hrmp::hrmp_close_channel(
        polkadot_runtime_parachains::Origin::Parachain(ch.recipient).into(),
        ch.clone()
      ));
      read_dmq_head(ch.sender)
    };
    let first = close();
    let bound = if case == Case::Replay {
      assert_ok!(Hrmp::force_process_hrmp_close(RuntimeOrigin::root(), 1));
      assert_ok!(Hrmp::force_open_hrmp_channel(
        RuntimeOrigin::root(),
        ch.sender,
        ch.recipient,
        8,
        4096
      ));
      assert_ok!(Hrmp::force_process_hrmp_open(RuntimeOrigin::root(), 1));
      let next = close();
      assert_ne!(first, next);
      next
    } else {
      first
    };
    let ack = encode_ack(ch.recipient, first.into());
    assert_eq!(&ack[..8], b"DEOSHACK");
    assert_eq!(ack.len(), 44);
    let (sent, queued) = match case {
      Case::Ack => (vec![ack], vec![]),
      Case::Ordinary => (vec![ordinary(1)], vec![ordinary(1)]),
      Case::Mixed => (
        vec![ordinary(1), ack, ordinary(2)],
        vec![ordinary(1), ordinary(2)],
      ),
      Case::Replay => (
        vec![ack, ordinary(1), encode_ack(1001.into(), bound.into())],
        vec![ordinary(1)],
      ),
      Case::OtherOrigin => (vec![ack.clone()], vec![ack]),
      Case::NearMiss => {
        let mut wrong = ack.clone();
        wrong[0] ^= 1;
        let bodies = vec![wrong, ack[..43].to_vec()];
        (bodies.clone(), bodies)
      }
    };
    // Genesis assigns the two parachains in registration order.
    let (para, core) = if case == Case::OtherOrigin {
      (ch.recipient, CoreIndex(0))
    } else {
      (ch.sender, CoreIndex(1))
    };
    let cfg = configuration::ActiveConfig::<Runtime>::get();
    assert_eq!(cfg.scheduler_params.num_cores, 2);
    assert_eq!(cfg.max_head_data_size, 512);
    assert_eq!(cfg.max_upward_message_num_per_candidate, 5);
    assert_eq!(shared::CurrentSessionIndex::<Runtime>::get(), 0);
    let dmq = || Dmp::dmq_contents_do_not_call_in_consensus(para);
    let processed = dmq().len();
    assert!(processed > 0);
    // The bound notice can precede a later downward message. Do not equate
    // the authenticated close head with the latest queue head at inclusion.
    if case == Case::Mixed {
      assert_ok!(Dmp::queue_downward_message(&cfg, para, ordinary(3)));
      assert_ne!(bound, read_dmq_head(para));
    }
    let pages = dmq();
    let mqc = read_dmq_head(para);
    let matches = matches!(case, Case::Ack | Case::Mixed);
    let state = |included: bool| {
      let acked = included && matches;
      assert_eq!(
        hrmp::HrmpCloseDrainState::<Runtime>::get(&ch),
        Some((bound, acked))
      );
      assert_eq!(
        hrmp::HrmpChannels::<Runtime>::get(&ch)
          .unwrap()
          .pending_close_dmq_head,
        Some(bound)
      );
      assert!(hrmp::HrmpCloseChannelRequests::<Runtime>::contains_key(&ch));
      assert!(!hrmp::HrmpCloseDrainState::<Runtime>::contains_key(
        HrmpChannelId {
          sender: ch.sender,
          recipient: 1001.into()
        }
      ));
      assert_eq!(read_dmq_head(para), mqc);
      let removed = if included { processed } else { 0 };
      assert_eq!(dmq(), pages[removed..]);
      check_queue(para, if included { &queued } else { &[] });
      check_queue(
        if para == ch.sender {
          ch.recipient
        } else {
          ch.sender
        },
        &[],
      );
    };
    let new_head = HeadData(vec![9, 8, 7]);
    let outputs = CandidateCommitments {
      upward_messages: sent.try_into().unwrap(),
      processed_downward_messages: processed as u32,
      hrmp_watermark: 1,
      head_data: new_head.clone(),
      ..Default::default()
    };
    let eligible = |candidate: &CandidateCommitments| {
      let reply = rococo_runtime::api::dispatch(
        "ParachainHost_check_validation_outputs",
        &(para, candidate).encode(),
      )
      .unwrap();
      bool::decode_all(&mut &reply[..]).unwrap()
    };
    // Reserved envelopes count before interception, even though no page is needed for an ack.
    if case == Case::Ack {
      let mut limit = outputs.clone();
      for i in 1..=4 {
        limit.upward_messages.try_push(ordinary(i)).unwrap();
      }
      assert!(eligible(&limit));
      limit.upward_messages.try_push(ordinary(5)).unwrap();
      assert!(!eligible(&limit));
    }
    assert!(eligible(&outputs));
    state(false);
    include(para, core, outputs, queued.len() as u32, state);

    // Empty channel: only a matching included acknowledgment permits normal cleanup.
    assert!(hrmp::HrmpChannelContents::<Runtime>::get(&ch).is_empty());
    advance_session();
    assert_eq!(hrmp::HrmpChannels::<Runtime>::contains_key(&ch), !matches);
    assert_eq!(
      hrmp::HrmpCloseChannelRequests::<Runtime>::contains_key(&ch),
      !matches
    );
    assert_eq!(
      hrmp::HrmpCloseDrainState::<Runtime>::get(&ch),
      (!matches).then_some((bound, false))
    );
    check_queue(para, &queued);
  });
}

fn include(
  para: ParaId,
  core: CoreIndex,
  outputs: CandidateCommitments,
  enqueued: u32,
  state: impl Fn(bool),
) {
  let group_start = core.0 as usize * 2;
  let validators = [1u8, 2, 3, 4].map(|s| ValidatorPair::from_seed(&[s; 32]));
  shared::ActiveValidatorKeys::<Runtime>::put(validators.each_ref().map(|k| k.public()).to_vec());
  scheduler::ValidatorGroups::<Runtime>::put(vec![
    vec![ValidatorIndex(0), ValidatorIndex(1)],
    vec![ValidatorIndex(2), ValidatorIndex(3)],
  ]);
  let initial = paras::Heads::<Runtime>::get(para).unwrap();
  let new_head = outputs.head_data.clone();
  let data = rococo_runtime::api::dispatch(
    "ParachainHost_persisted_validation_data",
    &(para, OccupiedCoreAssumption::Free).encode(),
  )
  .unwrap();
  let pvd = Option::<PersistedValidationData<Hash, u32>>::decode_all(&mut &data[..])
    .unwrap()
    .expect("registered para on a free core");
  let parent = Header::new(
    pvd.relay_parent_number,
    Default::default(),
    pvd.relay_parent_storage_root,
    System::parent_hash(),
    Default::default(),
  );
  let context = SigningContext {
    parent_hash: parent.hash(),
    session_index: 0,
  };
  let receipt = CommittedCandidateReceiptV2 {
    descriptor: CandidateDescriptorV2::new(
      para,
      parent.hash(),
      core,
      0,
      pvd.hash(),
      Hash::default(),
      Hash::default(),
      new_head.hash(),
      paras::CurrentCodeHash::<Runtime>::get(para).unwrap(),
    ),
    commitments: outputs,
  };
  let pending = || {
    let bytes = rococo_runtime::api::dispatch(
      "ParachainHost_candidates_pending_availability",
      &para.encode(),
    )
    .unwrap();
    Vec::<CommittedCandidateReceiptV2<Hash>>::decode_all(&mut &bytes[..]).unwrap()
  };
  let submission = |second_key: &ValidatorPair| {
    let hash = receipt.hash();
    let votes = vec![
      ValidityAttestation::Implicit(
        validators[group_start].sign(&CompactStatement::Seconded(hash).signing_payload(&context)),
      ),
      ValidityAttestation::Explicit(
        second_key.sign(&CompactStatement::Valid(hash).signing_payload(&context)),
      ),
    ];
    InherentData {
      parent_header: parent.clone(),
      bitfields: vec![],
      disputes: vec![],
      backed_candidates: vec![BackedCandidate::new(
        receipt.clone(),
        votes,
        [true, true].into_iter().collect(),
        core,
      )],
    }
  };
  System::reset_events();
  System::initialize(&2, &parent.hash(), &Default::default());
  let events = || {
    System::events()
      .into_iter()
      .filter_map(|record| match record.event {
        RuntimeEvent::ParaInclusion(event) => Some(event),
        _ => None,
      })
      .collect::<Vec<_>>()
  };
  let group = GroupIndex(core.0);
  assert!(pending().is_empty());
  frame_support::assert_noop!(
    ParaInherent::enter(
      RuntimeOrigin::none(),
      submission(&validators[2 - group_start])
    ),
    inclusion::Error::<Runtime>::InvalidBacking
  );
  state(false);
  assert!(pending().is_empty());
  assert_ok!(ParaInherent::enter(
    RuntimeOrigin::none(),
    submission(&validators[group_start + 1])
  ));
  ParaInherent::on_finalize(2);
  assert_eq!(pending(), vec![receipt.clone()]);
  assert_eq!(
    events(),
    vec![inclusion::Event::CandidateBacked(
      receipt.to_plain(),
      new_head.clone(),
      core,
      group
    )]
  );
  state(false);
  let enter = |voters: &[u32]| {
    let at = System::block_number();
    let parent = Header::new(
      at,
      Default::default(),
      Default::default(),
      System::parent_hash(),
      Default::default(),
    );
    let context = SigningContext {
      parent_hash: parent.hash(),
      session_index: 0,
    };
    System::reset_events();
    System::initialize(&(at + 1), &context.parent_hash, &Default::default());
    let bitfields = voters
      .iter()
      .map(|&i| {
        let field = AvailabilityBitfield([core.0 == 0, core.0 == 1].into_iter().collect());
        let sig = validators[i as usize].sign(&(&field, &context).encode());
        UncheckedSignedAvailabilityBitfield::new(field, ValidatorIndex(i), sig)
      })
      .collect();
    assert_ok!(ParaInherent::enter(
      RuntimeOrigin::none(),
      InherentData {
        bitfields,
        backed_candidates: vec![],
        disputes: vec![],
        parent_header: parent,
      }
    ));
    ParaInherent::on_finalize(at + 1);
  };
  enter(&[0, 1]);
  assert!(events().is_empty());
  assert_eq!(pending(), vec![receipt.clone()]);
  assert_eq!(paras::Heads::<Runtime>::get(para), Some(initial));
  state(false);
  enter(&[2]);
  assert!(pending().is_empty());
  assert_eq!(paras::Heads::<Runtime>::get(para), Some(new_head.clone()));
  let mut enacted = vec![];
  if enqueued > 0 {
    enacted.push(inclusion::Event::UpwardMessagesReceived {
      from: para,
      count: enqueued,
    });
  }
  enacted.push(inclusion::Event::CandidateIncluded(
    receipt.to_plain(),
    new_head,
    core,
    group,
  ));
  assert_eq!(events(), enacted);
  state(true);
  enter(&[]);
  assert!(events().is_empty());
  assert!(pending().is_empty());
  state(true);
}

#[test]
fn matching_ack_is_consumed_only_at_inclusion() {
  exercise(Case::Ack);
}
#[test]
fn ordinary_ump_is_enqueued_without_acknowledging() {
  exercise(Case::Ordinary);
}
#[test]
fn mixed_ump_preserves_both_neighbors() {
  exercise(Case::Mixed);
}
#[test]
fn stale_and_wrong_recipient_envelopes_are_consumed_without_acknowledging() {
  exercise(Case::Replay);
}
#[test]
fn other_origin_cannot_acknowledge() {
  exercise(Case::OtherOrigin);
}
#[test]
fn wrong_prefix_and_length_are_not_reserved() {
  exercise(Case::NearMiss);
}
