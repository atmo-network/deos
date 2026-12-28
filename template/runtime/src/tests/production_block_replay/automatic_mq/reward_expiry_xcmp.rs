//! Diagnostic ingress allowance only; the Executive and old MQ service remain stock.
use super::*;
use crate::tests::production_block_replay::automatic_mq::channel_snapshot::{
  RelayQueues, context_with_sibling_packets,
};
use polkadot_sdk::{
  cumulus_pallet_parachain_system::parachain_inherent::InboundHrmpMessageId,
  cumulus_pallet_xcmp_queue::WeightInfoExt, cumulus_primitives_core::InboundHrmpMessage,
  frame_support::traits::QueueFootprintQuery,
};

use std::collections::VecDeque;

#[path = "reward_expiry_xcmp_phase.rs"]
mod phase;

const COLD: u32 = 1001;
const WARM: u32 = 1000;

fn sibling(peer: u32) -> AggregateMessageOrigin {
  AggregateMessageOrigin::Sibling(para_id(peer))
}

fn para_id(peer: u32) -> ParaId {
  peer.into()
}

fn paid_body(
  amount: crate::Balance,
  bob: &crate::AccountId,
  tag: u8,
  heavy: bool,
) -> ([u8; 32], Vec<u8>) {
  type Weigher = <Runtime as polkadot_sdk::pallet_xcm::Config>::Weigher;
  let (mut topic, mut program) = paid_transfer(amount, bob);
  topic[5] = tag;
  *program.0.last_mut().unwrap() = SetTopic(topic);
  if heavy {
    pad_paid_head(&mut program);
  }
  let required = Weigher::weight(&mut program, Weight::MAX).unwrap();
  let stock = crate::configs::MessageQueueServiceWeight::get();
  assert!((required + single_head_control()).all_lte(stock));
  if heavy {
    assert!(required.proof_size() * 2 > stock.proof_size());
  }
  (topic, VersionedXcm::from(program).encode())
}

fn assert_custody(peer: u32, bodies: &[&[u8]]) {
  let footprint = crate::MessageQueue::footprint(sibling(peer));
  assert_eq!(footprint.storage.count, bodies.len() as u64);
  assert_eq!(
    footprint.storage.size,
    bodies.iter().map(|body| body.len() as u64).sum::<u64>()
  );
  assert_eq!(footprint.ready_pages, u32::from(!bodies.is_empty()));
}

fn processed(origin_filter: AggregateMessageOrigin) -> Vec<[u8; 32]> {
  System::events()
    .into_iter()
    .filter_map(|record| match record.event {
      RuntimeEvent::MessageQueue(MqEvent::Processed {
        id,
        origin,
        success,
        ..
      }) => {
        assert!(success, "id={id:?} origin={origin:?}");
        (origin == origin_filter).then_some(id.0)
      }
      RuntimeEvent::MessageQueue(
        MqEvent::OverweightEnqueued { .. } | MqEvent::ProcessingFailed { .. },
      ) => {
        panic!("expected ordinary ready service")
      }
      _ => None,
    })
    .collect()
}

fn assert_parent_custody(pending: &VecDeque<([u8; 32], usize)>) {
  let footprint = crate::MessageQueue::footprint(AggregateMessageOrigin::Parent);
  assert_eq!(footprint.storage.count, pending.len() as u64);
  assert_eq!(
    footprint.storage.size,
    pending.iter().map(|(_, size)| *size as u64).sum::<u64>()
  );
  assert_eq!(footprint.ready_pages > 0, !pending.is_empty());
}

// The transport persists `LastHrmpMqcHeads` for the handler-processed prefix only:
// `set_validation_data` stores the map before suffix messages are hashed for the
// relay check, so a suffix-only sender keeps its prior entry, or none at all.
// DMP advances eagerly over every full message and has no page-count prefix.
fn assert_ingest_heads(dmp: &MessageQueueChain, expected: &[(ParaId, Option<MessageQueueChain>)]) {
  assert_eq!(
    parachain_system::LastDmqMqcHead::<Runtime>::get().head(),
    dmp.head()
  );
  let stored = parachain_system::LastHrmpMqcHeads::<Runtime>::get();
  let persisted = expected
    .iter()
    .filter_map(|(para, chain)| chain.is_some().then_some(*para))
    .collect::<BTreeSet<_>>();
  assert_eq!(
    stored.keys().copied().collect::<BTreeSet<_>>(),
    persisted,
    "persisted HRMP channels must equal the processed prefix"
  );
  for (para, chain) in expected {
    assert_eq!(
      stored.get(para).map(MessageQueueChain::head),
      chain.as_ref().map(MessageQueueChain::head),
      "HRMP prefix head mismatch for {para:?}"
    );
  }
}

/// Chain exactly the first `count` of one sender's submitted messages from an empty head.
fn prefix_chain(
  submitted: &[(ParaId, InboundHrmpMessage)],
  sender: ParaId,
  count: usize,
) -> MessageQueueChain {
  let mut chain = MessageQueueChain::default();
  let mut served = 0;
  for (peer, message) in submitted {
    if *peer == sender && served < count {
      chain.extend_hrmp(message);
      served += 1;
    }
  }
  assert_eq!(
    served, count,
    "fixture submits {count} processed messages from {sender:?}"
  );
  chain
}

fn mixed_reward_expiry_with_cold_and_ready_tail_xcmp(
  preset: &polkadot_sdk::sp_genesis_builder::PresetId,
) {
  type X = <Runtime as polkadot_sdk::cumulus_pallet_xcmp_queue::Config>::WeightInfo;
  type Page = <Runtime as polkadot_sdk::pallet_message_queue::Config>::HeapSize;
  let stock_mq = crate::configs::MessageQueueServiceWeight::get();
  assert_eq!(stock_mq, Weight::from_parts(350_000_000_000, 875_000));
  let signer = polkadot_sdk::sp_keyring::Sr25519Keyring::Alice.pair();
  let bob = polkadot_sdk::sp_keyring::Sr25519Keyring::Bob.to_account_id();
  let amount = 10_000 * crate::EXISTENTIAL_DEPOSIT;
  let (old_head, first) = paid_body(amount, &bob, 1, true);
  let (old_tail, second) = paid_body(amount, &bob, 2, true);
  let (cold_id, cold_body) = paid_body(amount, &bob, 3, false);
  let (warm_id, warm_body) = paid_body(amount, &bob, 4, false);
  // Each opaque sender page in the selected 0.36 handler pays only the cold singleton
  // bootstrap plus its first-sender batch quote: opaque splitting carries no decoder weight
  // and no inbound page is read. WARM appends at its existing MQ page heap end (processed
  // item headers stay in the heap); COLD opens the first page of an empty queue.
  let bootstrap = X::uncached_enqueue_xcmp_messages();
  let page_bytes: u32 = Page::get();
  let item_header = usize::try_from(
    page_bytes - polkadot_sdk::pallet_message_queue::MaxMessageLenOf::<Runtime>::get(),
  )
  .unwrap();
  assert_eq!(crate::configs::ReservedXcmpWeight::get().proof_size(), 0);
  let due = MIXED_EXPIRY_DUE;
  let (base, mut parent) = warm_mixed_calendar_for(preset, &signer, &cohorts());
  let (pre, keys, before, prior_watermark) = TestExternalities::new(base).execute_with(|| {
    for peer in [WARM, COLD] {
      let sovereign: crate::AccountId = Sibling::from(para_id(peer)).into_account_truncating();
      assert_ok!(Balances::transfer_keep_alive(
        RuntimeOrigin::signed(crate::AccountId::from(signer.public())),
        MultiAddress::Id(sovereign),
        amount * 4
      ));
    }
    for body in [&first, &second] {
      crate::MessageQueue::enqueue_message(body.as_slice().try_into().unwrap(), sibling(WARM));
    }
    assert_custody(WARM, &[&first, &second]);
    assert_custody(COLD, &[]);
    assert!(!parachain_system::ReservedXcmpWeightOverride::<Runtime>::exists());
    System::reset_events();
    let keys = Governance::expiry_bucket(due)
      .iter()
      .map(|touch| WinningVoteWindows::<Runtime>::hashed_key_for(touch.domain, &touch.account))
      .collect::<Vec<_>>();
    assert_eq!(keys.iter().collect::<BTreeSet<_>>().len(), 512);
    (
      current_top_storage(),
      keys,
      Balances::free_balance(&bob),
      parachain_system::HrmpWatermark::<Runtime>::get(),
    )
  });
  let stock_pre = pre;
  let (warm_limit, cold_limit) = TestExternalities::new(stock_pre.clone()).execute_with(|| {
    let warm_bounded: polkadot_sdk::frame_support::BoundedSlice<
      '_,
      u8,
      polkadot_sdk::pallet_message_queue::MaxMessageLenOf<Runtime>,
    > = warm_body.as_slice().try_into().unwrap();
    let warm_footprints = crate::MessageQueue::get_batches_footprints(
      sibling(WARM),
      core::iter::once(warm_bounded),
      u32::MAX,
    );
    let warm_heap_end = first.len() + second.len() + 2 * item_header;
    assert_eq!(warm_footprints.first_page_pos, warm_heap_end);
    assert_eq!(warm_footprints.footprints.len(), 1);
    assert_eq!(warm_footprints.footprints[0].msgs_count, 1);
    assert_eq!(warm_footprints.footprints[0].size_in_bytes, warm_body.len());
    assert_eq!(warm_footprints.footprints[0].new_pages_count, 0);
    let cold_bounded: polkadot_sdk::frame_support::BoundedSlice<
      '_,
      u8,
      polkadot_sdk::pallet_message_queue::MaxMessageLenOf<Runtime>,
    > = cold_body.as_slice().try_into().unwrap();
    let cold_footprints = crate::MessageQueue::get_batches_footprints(
      sibling(COLD),
      core::iter::once(cold_bounded),
      u32::MAX,
    );
    assert_eq!(cold_footprints.first_page_pos, 0);
    assert_eq!(cold_footprints.footprints.len(), 1);
    assert_eq!(cold_footprints.footprints[0].msgs_count, 1);
    assert_eq!(cold_footprints.footprints[0].size_in_bytes, cold_body.len());
    assert_eq!(cold_footprints.footprints[0].new_pages_count, 1);
    let warm_quote = X::enqueue_xcmp_messages(
      warm_footprints.first_page_pos.try_into().unwrap(),
      &warm_footprints.footprints[0],
      true,
    );
    let cold_quote = X::enqueue_xcmp_messages(
      cold_footprints.first_page_pos.try_into().unwrap(),
      &cold_footprints.footprints[0],
      true,
    );
    assert_eq!(warm_quote.proof_size(), warm_heap_end as u64);
    assert_eq!(cold_quote.proof_size(), 0);
    (bootstrap + warm_quote, bootstrap + cold_quote)
  });
  let allowance = warm_limit + cold_limit;
  assert!(warm_limit.ref_time() < cold_limit.ref_time());
  assert!(warm_limit.proof_size() > cold_limit.proof_size());
  let pre = TestExternalities::new(stock_pre.clone()).execute_with(|| {
    parachain_system::ReservedXcmpWeightOverride::<Runtime>::put(allowance);
    current_top_storage()
  });
  parent.set_state_root(*parent_header_for(pre.clone(), &[], due - 1).state_root());
  let author = |state, parent: &Header, number, data| {
    author_complete_block_after_with_context(
      state,
      &[],
      parent,
      number,
      UserDemand::ActorOnly,
      &signer,
      0,
      &BTreeMap::new(),
      &[],
      data,
    )
  };
  let peers = &[WARM, COLD];
  let max_body = polkadot_sdk::pallet_message_queue::MaxMessageLenOf::<Runtime>::get() as usize;
  assert_eq!(max_body, 105_467);
  let mut matched_prefix = None;
  for (label, with_parent) in [("xcmp-cold-tail", false), ("xcmp-dmp-mixed", true)] {
    let (arrivals, mut pending) = if with_parent {
      // One full page-sized body and 32 short bodies, at the same relay height.
      let mut wide = sized_message(99, max_body);
      wide.sent_at = due;
      let mut arrivals = vec![wide];
      let mut pending = VecDeque::from([([99; 32], max_body)]);
      for query in 100..132 {
        let msg = VersionedXcm::from(subscription(query)).encode();
        pending.push_back((blake2_256(&msg), msg.len()));
        arrivals.push(InboundDownwardMessage { sent_at: due, msg });
      }
      (arrivals, pending)
    } else {
      (Vec::new(), VecDeque::new())
    };
    let mut head = MessageQueueChain::default();
    for message in &arrivals {
      head.extend_downward(message);
    }
    let mut queues = RelayQueues::default();
    let data = context_with_sibling_packets(
      &parent,
      due,
      arrivals.clone(),
      &[(WARM, &warm_body), (COLD, &cold_body)],
      &mut queues,
      peers,
    );
    let authored = author(pre.clone(), &parent, due, data);
    // Only the ingress allowance is overridden. Check the actual FRAME remainder
    // against the configured economic split without inferring stock admission.
    let check_room = |candidate: &AuthoredBlock| {
      let m = &candidate.metrics;
      assert_eq!(m.user_dispatch, Weight::zero());
      assert_eq!(candidate.block.extrinsics.len(), 3);
      println!(
        "Joint idle case={label} block={}",
        candidate.block.header.number()
      );
      check_drain_headroom(m, m.pre_idle_remaining, Weight::zero());
    };
    check_room(&authored);
    let RuntimeCall::ParachainSystem(parachain_system::Call::set_validation_data {
      inbound_messages_data,
      ..
    }) = &authored.block.extrinsics[0].function
    else {
      panic!("expected relay context first");
    };
    let (down, down_hashes) = inbound_messages_data.downward_messages.messages();
    assert_eq!(down, arrivals.as_slice());
    assert!(down_hashes.is_empty());
    let (packets, hashes) = inbound_messages_data.horizontal_messages.messages();
    assert!(hashes.is_empty());
    assert_eq!(packets.len(), 2);
    for ((sender, actual), (peer, body)) in
      packets.iter().zip([(WARM, &warm_body), (COLD, &cold_body)])
    {
      let mut expected =
        polkadot_sdk::cumulus_primitives_core::XcmpMessageFormat::ConcatenatedOpaqueVersionedXcm
          .encode();
      body.encode_to(&mut expected);
      assert_eq!(
        (*sender, actual.sent_at, &actual.data),
        (para_id(peer), due, &expected)
      );
    }
    // Check the two branches on a separate prefix, before any packet can change the ready pages.
    TestExternalities::new(authored.pre_state.clone()).execute_with(|| {
      Executive::initialize_block(&authored.block.header);
      assert_eq!(processed(sibling(WARM)), [old_head]);
      assert_custody(WARM, &[&second]);
      assert_custody(COLD, &[]);
      assert_parent_custody(&VecDeque::new());
    });
    if !with_parent {
      // Seed two status entries through real signals, separately from the matched parents.
      use polkadot_sdk::{
        cumulus_pallet_xcmp_queue::{ChannelSignal, WeightInfo as XcmpWeights},
        cumulus_primitives_core::{XcmpMessageFormat, XcmpMessageHandler},
      };
      let populated = TestExternalities::new(pre.clone()).execute_with(|| {
        let wire = (XcmpMessageFormat::Signals, ChannelSignal::Suspend).encode();
        let limit = X::suspend_channel() * 2;
        assert_eq!(
          <crate::XcmpQueue as XcmpMessageHandler>::handle_xcmp_messages(
            peers
              .iter()
              .map(|&peer| (para_id(peer), due - 1, wire.as_slice())),
            limit,
          )
          .1,
          limit
        );
        current_top_storage()
      });
      let mut populated_parent = parent.clone();
      populated_parent
        .set_state_root(*parent_header_for(populated.clone(), &[], due - 1).state_root());
      let populated_data = context_with_sibling_packets(
        &populated_parent,
        due,
        vec![],
        &[(WARM, &warm_body), (COLD, &cold_body)],
        &mut RelayQueues::default(),
        peers,
      );
      let block = author(populated, &populated_parent, due, populated_data);
      check_room(&block);
      let case = "xcmp-populated-status";
      phase::capture(&block, &populated_parent, sibling(WARM), case, true);
      assert_import_from_serialized_witness(&block, &populated_parent, &keys, case);

      // Diagnostic thresholds: a nearly full warm page rolls into a second page.
      // Resume releases outbound traffic; the callback suspends the opposite direction.
      use crate::tests::production_block_replay::automatic_mq::channel_snapshot::{
        context_with_hrmp_packets, opaque_hrmp_packet,
      };
      use polkadot_sdk::cumulus_pallet_xcmp_queue::InboundXcmpSuspended;
      let filler = sized_message(77, max_body - first.len() - second.len() - 32).msg;
      // Stage ordinary traffic while suspended, without invoking signed XCM send.
      let outbound = VersionedXcm::from(Xcm::<()>(vec![SetTopic([78; 32])]));
      let expected_page = (XcmpMessageFormat::ConcatenatedVersionedXcm, &outbound).encode();
      let state = TestExternalities::new(block.pre_state.clone()).execute_with(|| {
        let snapshot = parachain_system::RelevantMessagingState::<Runtime>::get();
        crate::ParachainSystem::open_outbound_hrmp_channel_for_benchmarks_or_tests(para_id(WARM));
        assert_eq!(
          <crate::XcmpQueue as polkadot_sdk::staging_xcm::latest::SendXcm>::deliver((
            para_id(WARM),
            outbound.clone()
          ))
          .unwrap(),
          blake2_256(&outbound.encode())
        );
        parachain_system::RelevantMessagingState::<Runtime>::set(snapshot);
        System::reset_events();
        assert_ok!(crate::XcmpQueue::update_resume_threshold(
          RuntimeOrigin::root(),
          1
        ));
        assert_ok!(crate::XcmpQueue::update_suspend_threshold(
          RuntimeOrigin::root(),
          2
        ));
        crate::MessageQueue::enqueue_message(filler.as_slice().try_into().unwrap(), sibling(WARM));
        assert_custody(WARM, &[&first, &second, &filler]);
        assert!(InboundXcmpSuspended::<Runtime>::get().is_empty());
        // The callback's opaque page carries no decoder charge. Automatic service marks
        // the first item processed without shrinking the heap, so the warm page tail is
        // still the sum of all three item footprints. The new warm_body page is opened as
        // the first sender batch at that tail position; the early Resume signal pays its
        // own resume_channel charge.
        let warm_bounded: polkadot_sdk::frame_support::BoundedSlice<
          '_,
          u8,
          polkadot_sdk::pallet_message_queue::MaxMessageLenOf<Runtime>,
        > = warm_body.as_slice().try_into().unwrap();
        let callback_footprints = crate::MessageQueue::get_batches_footprints(
          sibling(WARM),
          core::iter::once(warm_bounded),
          u32::MAX,
        );
        let expected_tail = first.len() + second.len() + filler.len() + 3 * item_header;
        assert_eq!(callback_footprints.first_page_pos, expected_tail);
        assert_eq!(callback_footprints.footprints.len(), 1);
        assert_eq!(callback_footprints.footprints[0].msgs_count, 1);
        assert_eq!(
          callback_footprints.footprints[0].size_in_bytes,
          warm_body.len()
        );
        assert_eq!(callback_footprints.footprints[0].new_pages_count, 1);
        let callback_tail_pos = u32::try_from(callback_footprints.first_page_pos).unwrap();
        parachain_system::ReservedXcmpWeightOverride::<Runtime>::put(
          X::resume_channel()
            + bootstrap
            + X::enqueue_xcmp_messages(callback_tail_pos, &callback_footprints.footprints[0], true),
        );
        current_top_storage()
      });
      let mut callback_parent = parent.clone();
      callback_parent.set_state_root(*parent_header_for(state.clone(), &[], due - 1).state_root());
      let resume_packet = |sent_at| {
        (
          WARM,
          InboundHrmpMessage {
            sent_at,
            data: (XcmpMessageFormat::Signals, ChannelSignal::Resume).encode(),
          },
        )
      };
      let mut baseline = None;
      for early in [true, false] {
        let mut callback_queues = RelayQueues::default();
        let mut packets = vec![(WARM, opaque_hrmp_packet(due + 1, [warm_body.as_slice()]))];
        if early {
          packets.insert(0, resume_packet(due));
        }
        let data = context_with_hrmp_packets(
          &callback_parent,
          (due, due + 1),
          vec![],
          packets,
          &mut callback_queues,
          peers,
        );
        let callback = author(state.clone(), &callback_parent, due, data);
        check_room(&callback);
        TestExternalities::new(callback.post_state.clone()).execute_with(|| {
          assert_eq!(processed(sibling(WARM)), [old_head]);
          let fp = crate::MessageQueue::footprint(sibling(WARM));
          assert_eq!((fp.ready_pages, fp.storage.count), (2, 3));
          assert!(InboundXcmpSuspended::<Runtime>::get().contains(&para_id(WARM)));
          let outgoing = parachain_system::HrmpOutboundMessages::<Runtime>::get();
          assert_eq!(outgoing.len(), 1);
          assert_eq!(outgoing[0].recipient, para_id(WARM));
          assert_eq!(
            outgoing[0].data,
            (XcmpMessageFormat::Signals, ChannelSignal::Suspend).encode()
          );
        });
        let mut originals = keys.clone();
        originals.push(
          polkadot_sdk::frame_support::storage::storage_prefix(b"XcmpQueue", b"OutboundXcmpStatus")
            .to_vec(),
        );
        assert_import_from_serialized_witness(
          &callback,
          &callback_parent,
          &originals,
          if early {
            "xcmp-threshold"
          } else {
            "xcmp-threshold-held"
          },
        );

        // Four quiet successors. The first low-water transition must emit Resume;
        // only an ordinary page proves that the opposite direction was released.
        let mut recovery = Vec::new();
        let mut previous = callback;
        let mut suspended = true;
        let mut sent = 0;
        for number in due + 1..=due + 4 {
          let parent = &previous.block.header;
          let data = context_with_hrmp_packets(
            parent,
            (number, number + 1),
            vec![],
            vec![],
            &mut callback_queues,
            peers,
          );
          let next = author(previous.post_state, parent, number, data);
          check_room(&next);
          TestExternalities::new(next.post_state.clone()).execute_with(|| {
            let fp = crate::MessageQueue::footprint(sibling(WARM));
            let paused = InboundXcmpSuspended::<Runtime>::get().contains(&para_id(WARM));
            assert_eq!(paused, fp.ready_pages > 1);
            assert!(!paused || suspended);
            let outgoing = parachain_system::HrmpOutboundMessages::<Runtime>::get();
            assert!(outgoing.len() <= 1);
            let resumed = suspended && !paused;
            if resumed {
              assert_eq!(outgoing.len(), 1);
              assert_eq!(
                outgoing[0].data,
                (XcmpMessageFormat::Signals, ChannelSignal::Resume).encode()
              );
            } else if let Some(page) = outgoing.first() {
              assert_eq!(page.data, expected_page);
              sent += 1;
            }
            if let Some(page) = outgoing.first() {
              assert_eq!(page.recipient, para_id(WARM));
            }
            println!(
              "XCMP_RECOVERY early={early} block={number} ready={} resumed={resumed} sent={sent}",
              fp.ready_pages
            );
            recovery.push((fp.ready_pages, fp.storage.count, resumed));
            suspended = paused;
            if number == due + 4 {
              assert_custody(WARM, &[]);
              assert!(outgoing.is_empty());
            }
          });
          assert_import_from_serialized_witness(
            &next,
            parent,
            &[],
            if early { "xcmp-recovery" } else { "xcmp-held" },
          );
          previous = next;
        }
        assert!(!suspended);
        assert_eq!(sent, u32::from(early));
        assert_eq!(baseline.get_or_insert_with(|| recovery.clone()), &recovery);
        if !early {
          // Withholding Resume must retain the page, not silently discard it.
          for number in [due + 5, due + 6] {
            let parent = &previous.block.header;
            let release = number == due + 5;
            let packets = release
              .then(|| resume_packet(number + 1))
              .into_iter()
              .collect();
            let data = context_with_hrmp_packets(
              parent,
              (number, number + 1),
              vec![],
              packets,
              &mut callback_queues,
              peers,
            );
            let next = author(previous.post_state, parent, number, data);
            check_room(&next);
            TestExternalities::new(next.post_state.clone()).execute_with(|| {
              assert_custody(WARM, &[]);
              let outgoing = parachain_system::HrmpOutboundMessages::<Runtime>::get();
              assert_eq!(outgoing.len(), usize::from(release));
              if release {
                assert_eq!(outgoing[0].recipient, para_id(WARM));
                assert_eq!(outgoing[0].data, expected_page);
              }
            });
            assert_import_from_serialized_witness(&next, parent, &[], "xcmp-late-resume");
            previous = next;
          }
        }
      }

      // The same horizontal packets on the stock parent must not be mistaken for
      // delivery just because the transport heads and the block both advance.
      let stock_limit = crate::configs::ReservedXcmpWeight::get();
      assert!(bootstrap.ref_time() <= stock_limit.ref_time());
      assert!(bootstrap.proof_size() > stock_limit.proof_size());
      let mut stock_parent = parent.clone();
      stock_parent.set_state_root(*parent_header_for(stock_pre.clone(), &[], due - 1).state_root());
      let mut stock_queues = RelayQueues::default();
      let stock_data = context_with_sibling_packets(
        &stock_parent,
        due,
        vec![],
        &[(WARM, &warm_body), (COLD, &cold_body)],
        &mut stock_queues,
        peers,
      );
      let stock = author(stock_pre.clone(), &stock_parent, due, stock_data);
      let RuntimeCall::ParachainSystem(parachain_system::Call::set_validation_data {
        data: accepted_basic,
        ..
      }) = &authored.block.extrinsics[0].function
      else {
        panic!("expected accepted context first");
      };
      let RuntimeCall::ParachainSystem(parachain_system::Call::set_validation_data {
        data: stock_basic,
        inbound_messages_data: stock_inbound,
      }) = &stock.block.extrinsics[0].function
      else {
        panic!("expected stock context first");
      };
      assert_eq!(
        stock_inbound.encode(),
        inbound_messages_data.encode(),
        "accepted empty-DMP and stock due inbound messages data must encode identically"
      );
      let accepted_context = authored.block.extrinsics[0].encode();
      let stock_context = stock.block.extrinsics[0].encode();
      assert_eq!(
        stock_context.len(),
        accepted_context.len(),
        "matched context inputs must encode to equal extrinsic lengths"
      );
      // The two parents are authentically distinct: only the accepted prefix carries
      // the diagnostic `ReservedXcmpWeightOverride`. Keep both parent roots real and
      // verify that the context calls differ only in their parent-bound fields.
      assert_ne!(
        parent.encode(),
        stock_parent.encode(),
        "accepted and stock parents must remain authentically distinct"
      );
      assert_ne!(
        parent.state_root(),
        stock_parent.state_root(),
        "the accepted diagnostic override gives a different parent state root"
      );
      let accepted_validation = &accepted_basic.validation_data;
      let stock_validation = &stock_basic.validation_data;
      assert_eq!(
        accepted_validation.relay_parent_number, stock_validation.relay_parent_number,
        "both context extrinsics must carry the same relay parent height"
      );
      assert_eq!(accepted_validation.relay_parent_number, due);
      assert_eq!(
        accepted_validation.parent_head.0,
        parent.encode(),
        "accepted parent_head must equal its own encoded parent"
      );
      assert_eq!(
        stock_validation.parent_head.0,
        stock_parent.encode(),
        "stock parent_head must equal its own encoded parent"
      );
      // Every remaining basic field is equal except the relay root/proof, which are
      // bound to the included parent head: `RelayStateSproofBuilder` inserts
      // `included_para_head = parent_head` into the relay state it proves, so distinct
      // authenticated parents necessarily yield distinct roots and proofs.
      assert_eq!(
        accepted_validation.max_pov_size,
        stock_validation.max_pov_size
      );
      assert_eq!(
        accepted_basic.relay_parent_descendants,
        stock_basic.relay_parent_descendants
      );
      assert_eq!(
        accepted_basic.collator_peer_id,
        stock_basic.collator_peer_id
      );
      assert_ne!(
        accepted_validation.relay_parent_storage_root, stock_validation.relay_parent_storage_root,
        "relay parent storage root is bound to the included parent head"
      );
      assert_ne!(
        accepted_basic.relay_chain_state, stock_basic.relay_chain_state,
        "relay chain state proof is bound to the included parent head"
      );
      let accepted_increment =
        phase::context_weight_increment(&authored, &parent, "accepted-empty-dmp");
      let stock_increment = phase::context_weight_increment(&stock, &stock_parent, "stock-due");
      let delta_ref = accepted_increment
        .ref_time()
        .checked_sub(stock_increment.ref_time())
        .expect("accepted context must register at least the stock Mandatory RefTime");
      let delta_proof = accepted_increment
        .proof_size()
        .checked_sub(stock_increment.proof_size())
        .expect("accepted context must register at least the stock Mandatory ProofSize");
      // Matched-pair net registered difference only; not causal isolation or pricing.
      assert_eq!(delta_ref, allowance.ref_time());
      assert_eq!(delta_proof, allowance.proof_size());
      let (stock_packets, stock_hashes) = stock_inbound.horizontal_messages.messages();
      assert!(stock_hashes.is_empty());
      assert_eq!(stock_packets.len(), 2);
      // The stock allowance refuses the first page (WARM) before enqueueing it.
      // The transactional handler counts zero processed pages, so neither
      // channel advances a stored head or loses its submitted message.
      let stock_heads = [(para_id(WARM), None), (para_id(COLD), None)];
      let stock_identity = InboundHrmpMessageId::Specific {
        sent_at: 0,
        sender: 0.into(),
        reverse_idx: u32::MAX,
      };
      TestExternalities::new(stock.post_state.clone()).execute_with(|| {
        assert_ingest_heads(&head, &stock_heads);
        assert_eq!(
          parachain_system::LastProcessedHrmpMessage::<Runtime>::get(),
          Some(stock_identity.clone())
        );
        // Refusing the first page leaves the watermark at the identity before it.
        assert_eq!(
          parachain_system::HrmpWatermark::<Runtime>::get(),
          prior_watermark
        );
        assert_eq!(processed(sibling(WARM)), [old_head]);
        assert!(processed(sibling(COLD)).is_empty());
        assert_custody(WARM, &[&second]);
        assert_custody(COLD, &[]);
        assert!(Governance::expiry_bucket(due).is_empty());
      });
      check_drain_headroom(
        &stock.metrics,
        stock.metrics.pre_idle_remaining,
        Weight::zero(),
      );
      assert_import_from_serialized_witness(&stock, &stock_parent, &keys, "stock-xcmp-refusal");
      // The relay still advertises both messages after the refusal. No sender
      // has a processed prefix, so the author retains both channel contents at
      // their original `sent_at` and preserves the authenticated channel heads.
      // Rebuild both original relay chains for each offer. Extending the previous
      // heads again would duplicate the messages instead of reoffering them.
      let offer = |header: &Header, number| {
        let mut rebuilt = RelayQueues::default();
        let data = context_with_hrmp_packets(
          header,
          (number, number),
          vec![],
          stock_packets
            .iter()
            .map(|(peer, msg)| (u32::from(*peer), msg.clone()))
            .collect(),
          &mut rebuilt,
          peers,
        );
        for peer in peers.iter().copied().map(para_id) {
          assert_eq!(
            rebuilt.horizontal[&peer].head(),
            stock_queues.horizontal[&peer].head()
          );
        }
        data
      };
      let data = offer(&stock.block.header, due + 1);
      let next = author(stock.post_state, &stock.block.header, due + 1, data);
      let RuntimeCall::ParachainSystem(parachain_system::Call::set_validation_data {
        inbound_messages_data: next_inbound,
        ..
      }) = &next.block.extrinsics[0].function
      else {
        panic!("expected stock successor context first");
      };
      let (next_packets, next_hashes) = next_inbound.horizontal_messages.messages();
      assert!(next_hashes.is_empty());
      assert_eq!(next_packets.len(), 2);
      assert_eq!(next_packets[0].0, para_id(WARM));
      assert_eq!(next_packets[1].0, para_id(COLD));
      assert_eq!(next_packets[0].1.sent_at, due);
      assert_eq!(next_packets[1].1.sent_at, due);
      let warm_data = opaque_hrmp_packet(due, std::iter::once(warm_body.as_slice())).data;
      let cold_data = opaque_hrmp_packet(due, std::iter::once(cold_body.as_slice())).data;
      assert_eq!(next_packets[0].1.data, warm_data);
      assert_eq!(next_packets[1].1.data, cold_data);
      let stock_successor_heads = [(para_id(WARM), None), (para_id(COLD), None)];
      let stock_successor_identity = stock_identity.clone();
      TestExternalities::new(next.post_state.clone()).execute_with(|| {
        assert_ingest_heads(&head, &stock_successor_heads);
        assert_eq!(
          parachain_system::LastProcessedHrmpMessage::<Runtime>::get(),
          Some(stock_successor_identity)
        );
        // Refusing the reoffered first page again preserves both unaccepted
        // messages and does not advance the transport watermark.
        assert_eq!(
          parachain_system::HrmpWatermark::<Runtime>::get(),
          prior_watermark
        );
        assert_eq!(processed(sibling(WARM)), [old_tail]);
        assert!(processed(sibling(COLD)).is_empty());
        assert_custody(WARM, &[]);
        assert_custody(COLD, &[]);
      });
      assert_import_from_serialized_witness(&next, &stock.block.header, &[], "stock-xcmp-old-tail");

      // Same offer and service, but a fixed per-block meter for one page at a time.
      // WARM needs more proof for the old heap; COLD needs more time to open a page.
      let serial = warm_limit.max(cold_limit);
      let ps = Weight::from_parts(1, 0);
      let byte = Weight::from_parts(0, 1);
      let warm_head = (para_id(WARM), Some(prefix_chain(packets, para_id(WARM), 1)));
      let cold_head = (para_id(COLD), Some(prefix_chain(packets, para_id(COLD), 1)));
      let cursor = |peer| {
        Some(InboundHrmpMessageId::Specific {
          sent_at: due,
          sender: para_id(peer),
          reverse_idx: 0,
        })
      };
      for (case, limit, accepts_warm, accepts_cold) in [
        ("warm-short-time", warm_limit - ps, false, false),
        ("warm-short-proof", serial - byte, false, false),
        ("warm-exact", warm_limit, true, false),
        ("cold-short-time", serial - ps, true, false),
        ("serial-exact", serial, true, true),
      ] {
        let state = TestExternalities::new(stock_pre.clone()).execute_with(|| {
          parachain_system::ReservedXcmpWeightOverride::<Runtime>::put(limit);
          current_top_storage()
        });
        let mut start = stock_parent.clone();
        start.set_state_root(*parent_header_for(state.clone(), &[], due - 1).state_root());
        let first = author(state, &start, due, offer(&start, due));
        check_room(&first);
        assert_import_from_serialized_witness(&first, &start, &keys, case);
        let RuntimeCall::ParachainSystem(parachain_system::Call::set_validation_data {
          inbound_messages_data: offered,
          ..
        }) = &first.block.extrinsics[0].function
        else {
          panic!("expected relay context")
        };
        assert_eq!(offered.encode(), stock_inbound.encode());
        TestExternalities::new(first.post_state.clone()).execute_with(|| {
          assert_eq!(processed(sibling(WARM)), [old_head]);
          assert!(processed(sibling(COLD)).is_empty());
          assert!(Governance::expiry_bucket(due).is_empty());
          assert_eq!(
            parachain_system::HrmpWatermark::<Runtime>::get(),
            prior_watermark
          );
          assert_custody(COLD, &[]);
          if accepts_warm {
            assert_ingest_heads(&head, &[warm_head.clone(), (para_id(COLD), None)]);
            assert_eq!(
              parachain_system::LastProcessedHrmpMessage::<Runtime>::get(),
              cursor(WARM)
            );
            assert_custody(WARM, &[&second, &warm_body]);
          } else {
            assert_ingest_heads(&head, &stock_heads);
            assert_eq!(
              parachain_system::LastProcessedHrmpMessage::<Runtime>::get(),
              Some(stock_identity.clone())
            );
            assert_custody(WARM, &[&second]);
          }
        });
        if !accepts_warm {
          continue;
        }
        let header = &first.block.header;
        let retry = author(first.post_state, header, due + 1, offer(header, due + 1));
        check_room(&retry);
        assert_import_from_serialized_witness(&retry, header, &[], case);
        let RuntimeCall::ParachainSystem(parachain_system::Call::set_validation_data {
          inbound_messages_data: reoffered,
          ..
        }) = &retry.block.extrinsics[0].function
        else {
          panic!("expected retry context")
        };
        let (remaining, suffix) = reoffered.horizontal_messages.messages();
        assert!(suffix.is_empty());
        assert_eq!(remaining, &packets[1..]);
        TestExternalities::new(retry.post_state.clone()).execute_with(|| {
          assert_eq!(
            parachain_system::ReservedXcmpWeightOverride::<Runtime>::get(),
            Some(limit)
          );
          assert_eq!(processed(sibling(WARM)), [old_tail, warm_id]);
          assert!(processed(sibling(COLD)).is_empty());
          assert_custody(WARM, &[]);
          if accepts_cold {
            assert_ingest_heads(&head, &[warm_head.clone(), cold_head.clone()]);
            assert_eq!(
              parachain_system::LastProcessedHrmpMessage::<Runtime>::get(),
              cursor(COLD)
            );
            assert_eq!(parachain_system::HrmpWatermark::<Runtime>::get(), due);
            assert_custody(COLD, &[&cold_body]);
          } else {
            assert_ingest_heads(&head, &[warm_head.clone(), (para_id(COLD), None)]);
            assert_eq!(
              parachain_system::LastProcessedHrmpMessage::<Runtime>::get(),
              cursor(WARM)
            );
            assert_eq!(
              parachain_system::HrmpWatermark::<Runtime>::get(),
              prior_watermark
            );
            assert_custody(COLD, &[]);
          }
        });
        if accepts_cold {
          let header = &retry.block.header;
          let data = context_with_sibling_packets(header, due + 2, vec![], &[], &mut queues, peers);
          let drain = author(retry.post_state, header, due + 2, data);
          check_room(&drain);
          assert_import_from_serialized_witness(&drain, header, &[], case);
          TestExternalities::new(drain.post_state).execute_with(|| {
            assert_ingest_heads(&head, &[warm_head.clone(), cold_head.clone()]);
            assert_eq!(processed(sibling(COLD)), [cold_id]);
            assert!(processed(sibling(WARM)).is_empty());
            assert_custody(WARM, &[]);
            assert_custody(COLD, &[]);
          });
        }
      }
      println!("XCMP_SERIAL warm={warm_limit:?} cold={cold_limit:?} serial={serial:?}");
    }
    // Full acceptance serves every submitted page, so both channels persist the
    // complete chain the relay submitted.
    let accepted_heads = [WARM, COLD].map(|peer| {
      let sender = para_id(peer);
      let count = packets
        .iter()
        .filter(|(actual, _)| *actual == sender)
        .count();
      (sender, Some(prefix_chain(&packets, sender, count)))
    });
    let mut last_balance = TestExternalities::new(authored.post_state.clone()).execute_with(|| {
      assert_ingest_heads(&head, &accepted_heads);
      assert_eq!(processed(sibling(WARM)), [old_head]);
      assert!(processed(sibling(COLD)).is_empty());
      assert!(processed(AggregateMessageOrigin::Parent).is_empty());
      assert_parent_custody(&pending);
      assert_eq!(
        parachain_system::ProcessedDownwardMessages::<Runtime>::get(),
        arrivals.len() as u32
      );
      assert_custody(WARM, &[&second, &warm_body]);
      assert_custody(COLD, &[&cold_body]);
      assert_eq!(Governance::last_processed_epoch(), due);
      assert!(Governance::expiry_bucket(due).is_empty());
      assert_eq!(
        [due + 1, due + 2].map(|epoch| Governance::expiry_bucket(epoch).len()),
        [384, 256]
      );
      for key in &keys {
        let width = match authored.pre_state.top[key].len() {
          60 => Some(44),
          44 => Some(28),
          28 => None,
          unexpected => panic!("unexpected window width {unexpected}"),
        };
        assert_eq!(storage::get(key).map(|value| value.len()), width);
      }
      let balance = Balances::free_balance(&bob);
      assert!(balance > before && balance - before <= amount);
      balance
    });
    let prefix = phase::capture(&authored, &parent, sibling(WARM), label, false);
    assert_eq!(
      matched_prefix.get_or_insert_with(|| prefix.clone()),
      &prefix
    );
    assert_import_from_serialized_witness(&authored, &parent, &keys, label);
    // This fixture starts both sibling books at page zero. The warm page is
    // rewritten and the cold page created; both are originals for later service.
    let page = |peer| {
      polkadot_sdk::pallet_message_queue::Pages::<Runtime>::hashed_key_for(sibling(peer), 0u32)
    };
    assert!(!authored.pre_state.top.contains_key(&page(COLD)));
    assert!(authored.post_state.top.contains_key(&page(COLD)));
    assert_ne!(
      authored.pre_state.top[&page(WARM)],
      authored.post_state.top[&page(WARM)]
    );
    let mut drain_parent = authored.block.header;
    let mut state = authored.post_state;
    let mut warm_pending = VecDeque::from([
      (old_tail, second.as_slice()),
      (warm_id, warm_body.as_slice()),
    ]);
    let mut cold_pending = VecDeque::from([(cold_id, cold_body.as_slice())]);
    let mut finish = None;
    // Keep an extra empty successor to check that no previously delivered ID recurs.
    for number in due + 1..=due + 4 {
      let data =
        context_with_sibling_packets(&drain_parent, number, vec![], &[], &mut queues, peers);
      let next = author(state, &drain_parent, number, data);
      check_room(&next);
      let mut serviced_pages = Vec::new();
      let previous = pending.len() + warm_pending.len() + cold_pending.len();
      last_balance = TestExternalities::new(next.post_state.clone()).execute_with(|| {
        assert_ingest_heads(&head, &accepted_heads);
        assert_eq!(
          parachain_system::ProcessedDownwardMessages::<Runtime>::get(),
          0
        );
        for id in processed(AggregateMessageOrigin::Parent) {
          assert_eq!(id, pending.pop_front().expect("unexpected Parent ID").0);
        }
        let mut paid = 0u128;
        for (peer, queue) in [(WARM, &mut warm_pending), (COLD, &mut cold_pending)] {
          let completed = processed(sibling(peer));
          if !completed.is_empty() {
            serviced_pages.push(page(peer));
          }
          for id in completed {
            assert_eq!(id, queue.pop_front().expect("unexpected sibling ID").0);
            paid += 1;
          }
          assert_custody(
            peer,
            &queue.iter().map(|(_, body)| *body).collect::<Vec<_>>(),
          );
        }
        assert_parent_custody(&pending);
        let balance = Balances::free_balance(&bob);
        if paid > 0 {
          assert!(balance > last_balance && balance - last_balance <= amount * paid);
        } else {
          assert_eq!(balance, last_balance);
        }
        balance
      });
      let remaining = pending.len() + warm_pending.len() + cold_pending.len();
      let serviced = previous - remaining;
      if !with_parent && number == due + 1 {
        assert_eq!(
          remaining, 0,
          "XCMP-only control drains on the first successor"
        );
      }
      if previous > 0 {
        assert!(serviced > 0, "custody made no progress");
      }
      for (peer, empty) in [
        (WARM, warm_pending.is_empty()),
        (COLD, cold_pending.is_empty()),
      ] {
        assert_eq!(next.post_state.top.contains_key(&page(peer)), !empty);
      }
      assert_import_from_serialized_witness(&next, &drain_parent, &serviced_pages, label);
      println!(
        "REWARD_EXPIRY_JOINT_DRAIN case={label} block={number} completed={serviced} pending={remaining}"
      );
      if let Some(drained_at) = finish {
        assert_eq!(serviced, 0);
        assert_eq!(number, drained_at + 1);
        break;
      }
      if remaining == 0 {
        assert!(number <= due + 3);
        finish = Some(number);
      }
      drain_parent = next.block.header;
      state = next.post_state;
    }
    assert!(finish.is_some());
  }
  println!(
    "REWARD_EXPIRY_XCMP_MIXED stockMq={stock_mq:?} diagnosticIngress={allowance:?} bootstrap={bootstrap:?}"
  );
}

#[test]
fn mixed_reward_expiry_with_cold_and_ready_tail_xcmp_in_one_context() {
  for preset in crate::genesis_config_presets::preset_names() {
    mixed_reward_expiry_with_cold_and_ready_tail_xcmp(&preset);
  }
}
