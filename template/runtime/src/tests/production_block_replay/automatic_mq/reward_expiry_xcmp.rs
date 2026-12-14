//! Diagnostic ingress allowance only; the Executive and old MQ service remain stock.
use super::*;
use crate::tests::production_block_replay::automatic_mq::channel_snapshot::{
  RelayQueues, context_with_sibling_packets,
};
use polkadot_sdk::{
  cumulus_pallet_xcmp_queue::{WeightInfo, WeightInfoExt},
  frame_support::traits::BatchFootprint,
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

#[ignore = "this witness encodes the stock 2611 stimulus-model allowance; with the vendored fallible settles the handler refuses where the model expects acceptance, so its ledger must be re-derived under the M3 inbound decision"]
#[test]
fn mixed_reward_expiry_with_cold_and_ready_tail_xcmp_in_one_context() {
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
  let publication = |body: &[u8], new_pages_count| {
    X::enqueue_xcmp_messages(
      0,
      &BatchFootprint {
        msgs_count: 1,
        size_in_bytes: body.len(),
        new_pages_count,
      },
      false,
    )
  };
  // Price both first-sender bootstraps and the ready tail access before reading its page.
  // Both packets are opaque, so their bodies aren't decoded here. This SDK allowance is not a physical tariff.
  let bootstrap = X::uncached_enqueue_xcmp_messages();
  let tail_access = X::take_first_concatenated_xcm(Page::get());
  let allowance =
    bootstrap * 2 + tail_access + publication(&cold_body, 1) + publication(&warm_body, 0);
  // 0.36 stores no inbound page, so this model's XCMP owners (decoder and batch
  // publication) are RefTime-only: there is no page-read proof to charge.
  assert_eq!(tail_access.proof_size(), 0);
  assert_eq!(publication(&cold_body, 1).proof_size(), 0);
  assert!(allowance.ref_time() > 0);
  assert_eq!(crate::configs::ReservedXcmpWeight::get().proof_size(), 0);
  let due = MIXED_EXPIRY_DUE;
  let (base, mut parent) = warm_mixed_calendar(&signer, &cohorts());
  let (pre, keys, before) = TestExternalities::new(base).execute_with(|| {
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
    (current_top_storage(), keys, Balances::free_balance(&bob))
  });
  let stock_pre = pre;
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
    let check_heads = |queues: &RelayQueues| {
      assert_eq!(
        parachain_system::LastDmqMqcHead::<Runtime>::get().head(),
        head.head()
      );
      let stored = parachain_system::LastHrmpMqcHeads::<Runtime>::get();
      for peer in peers {
        let para = para_id(*peer);
        assert_eq!(stored[&para].head(), queues.horizontal[&para].head());
      }
    };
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
      use polkadot_sdk::{
        cumulus_pallet_xcmp_queue::InboundXcmpSuspended,
        cumulus_primitives_core::InboundHrmpMessage,
      };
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
        parachain_system::ReservedXcmpWeightOverride::<Runtime>::put(
          X::resume_channel() + bootstrap + tail_access + publication(&warm_body, 1),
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
        inbound_messages_data: stock_inbound,
        ..
      }) = &stock.block.extrinsics[0].function
      else {
        panic!("expected stock context first");
      };
      assert_eq!(
        stock_inbound.horizontal_messages.encode(),
        inbound_messages_data.horizontal_messages.encode()
      );
      TestExternalities::new(stock.post_state.clone()).execute_with(|| {
        check_heads(&queues);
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
      let data = context_with_sibling_packets(
        &stock.block.header,
        due + 1,
        vec![],
        &[],
        &mut stock_queues,
        peers,
      );
      let next = author(stock.post_state, &stock.block.header, due + 1, data);
      TestExternalities::new(next.post_state.clone()).execute_with(|| {
        check_heads(&queues);
        assert_eq!(processed(sibling(WARM)), [old_tail]);
        assert!(processed(sibling(COLD)).is_empty());
        assert_custody(WARM, &[]);
        assert_custody(COLD, &[]);
      });
      assert_import_from_serialized_witness(&next, &stock.block.header, &[], "stock-xcmp-old-tail");
    }
    let mut last_balance = TestExternalities::new(authored.post_state.clone()).execute_with(|| {
      check_heads(&queues);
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
        check_heads(&queues);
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
    "REWARD_EXPIRY_XCMP_MIXED stockMq={stock_mq:?} diagnosticIngress={allowance:?} bootstrap={bootstrap:?} readyTailAccess={tail_access:?}"
  );
}
