//! The relay packet count is not the number of programs handed to MQ.
use super::*;
use polkadot_sdk::{cumulus_primitives_core::XcmpMessageHandler, pallet_message_queue::Event};

#[test]
fn one_or_eight_hrmp_packets_admit_the_same_ordered_paid_programs() {
  type Xcmp = <Runtime as polkadot_sdk::cumulus_pallet_xcmp_queue::Config>::WeightInfo;
  const PEER: u32 = 1000;
  const COUNT: usize = 8;
  // The split arm represents distinct relay heights from successive sender candidates,
  // before the receiving para authors its first block. The relay state is a prepared proof.
  const RELAY_PARENT: u32 = 9;
  let signer = polkadot_sdk::sp_keyring::Sr25519Keyring::Alice.pair();
  let bob = polkadot_sdk::sp_keyring::Sr25519Keyring::Bob.to_account_id();
  let para = ParaId::from(PEER);
  let origin = AggregateMessageOrigin::Sibling(para);
  let amount = 10_000 * crate::EXISTENTIAL_DEPOSIT;
  let payloads: Vec<_> = (0..COUNT)
    .map(|index| {
      let (mut topic, mut program) = paid_transfer(amount, &bob);
      topic[4] = index.try_into().unwrap();
      *program.0.last_mut().unwrap() = SetTopic(topic);
      (topic, VersionedXcm::from(program).encode())
    })
    .collect();
  let total_bytes = payloads.iter().map(|(_, body)| body.len()).sum::<usize>();
  let (genesis, _) = funded_genesis(&signer, para, amount * COUNT as u128, &payloads[0].1);
  // Both arms send `ConcatenatedOpaqueVersionedXcm` (`Double`) pages. The selected 0.36
  // handler splits those pages with `take_first_concatenated_opaque_xcm`, which carries no
  // decoder weight, then prices each decoded batch through `enqueue_xcmp_messages`. The
  // cold `uncached_enqueue_xcmp_messages` charge is paid once for the first page of the
  // sender in the context, not once per page. In the packed arm all eight bodies decode
  // into one batch that opens a new page at position zero as the first-sender batch. In the
  // split arm each single-message page is one batch: the first opens that page as the
  // first-sender batch, and the other seven append to it at their current heap positions,
  // with `new_pages_count: 0` and `is_first_sender_batch: false`.
  use polkadot_sdk::frame_support::traits::Get;
  type HeapSize = <Runtime as polkadot_sdk::pallet_message_queue::Config>::HeapSize;
  let heap_bytes = HeapSize::get();
  let item_header =
    heap_bytes - polkadot_sdk::pallet_message_queue::MaxMessageLenOf::<Runtime>::get();
  assert!((total_bytes + COUNT * usize::try_from(item_header).unwrap()) as u32 <= heap_bytes);
  let bootstrap = Xcmp::uncached_enqueue_xcmp_messages();
  let packed_ledger = bootstrap
    + Xcmp::enqueue_xcmp_messages(
      0,
      &BatchFootprint {
        msgs_count: COUNT,
        size_in_bytes: total_bytes,
        new_pages_count: 1,
      },
      true,
    );
  let mut split_ledger = bootstrap;
  let mut page_pos = 0u32;
  for (index, (_, body)) in payloads.iter().enumerate() {
    let first = index == 0;
    split_ledger += Xcmp::enqueue_xcmp_messages(
      if first { 0 } else { page_pos },
      &BatchFootprint {
        msgs_count: 1,
        size_in_bytes: body.len(),
        new_pages_count: u32::from(first),
      },
      first,
    );
    page_pos += item_header + u32::try_from(body.len()).unwrap();
  }
  // One shared diagnostic allowance covers cold bootstrap and both exercised batch shapes;
  // each arm uses only its own exact ledger. No change to the stock service budget.
  let ingress = packed_ledger.max(split_ledger);
  let (genesis, balance) = TestExternalities::new(genesis).execute_with(|| {
    parachain_system::ReservedXcmpWeightOverride::<Runtime>::put(ingress);
    (current_top_storage(), Balances::free_balance(&bob))
  });
  let parent = parent_header_for(genesis.clone(), &[], 0);
  let author = |state, header: &Header, number, data| {
    author_complete_block_after_with_context(
      state,
      &[],
      header,
      number,
      UserDemand::ActorOnly,
      &signer,
      0,
      &BTreeMap::new(),
      &[],
      data,
    )
  };
  let mut packet_results = Vec::new();
  for split in [false, true] {
    let packets: Vec<_> = if split {
      payloads
        .iter()
        .enumerate()
        .map(|(index, (_, body))| {
          (
            PEER,
            opaque_hrmp_packet(u32::try_from(index + 1).unwrap(), [body.as_slice()]),
          )
        })
        .collect()
    } else {
      vec![(
        PEER,
        opaque_hrmp_packet(8, payloads.iter().map(|(_, body)| body.as_slice())),
      )]
    };
    let packet_bytes = packets
      .iter()
      .map(|(_, packet)| packet.data.len())
      .sum::<usize>();
    // The actual handler independently reports the processed page count and the exact
    // ledger consumed by this arm under the same shared allowance.
    let (expected_pages, expected_weight) = if split {
      (COUNT, split_ledger)
    } else {
      (1, packed_ledger)
    };
    TestExternalities::new(genesis.clone()).execute_with(|| {
      let (processed_pages, consumed) =
        <crate::XcmpQueue as XcmpMessageHandler>::handle_xcmp_messages(
          packets.iter().map(|(sender, packet)| {
            (
              ParaId::from(*sender),
              packet.sent_at,
              packet.data.as_slice(),
            )
          }),
          ingress,
        );
      assert_eq!(processed_pages, expected_pages);
      assert_eq!(consumed, expected_weight);
    });
    let mut relay = RelayQueues::default();
    let context = context_with_hrmp_packets(
      &parent,
      (1, RELAY_PARENT),
      vec![],
      packets.clone(),
      &mut relay,
      &[PEER],
    );
    let admitted = author(genesis.clone(), &parent, 1, context);
    assert_complete_block_replays_with_aura(&admitted);
    let RuntimeCall::ParachainSystem(parachain_system::Call::set_validation_data {
      inbound_messages_data,
      ..
    }) = &admitted.block.extrinsics[0].function
    else {
      panic!("expected the relay context as first inherent");
    };
    let (bodies, hashes) = inbound_messages_data.horizontal_messages.messages();
    assert!(hashes.is_empty());
    assert_eq!(bodies.len(), packets.len());
    for ((sender, actual), (_, expected)) in bodies.iter().zip(&packets) {
      assert_eq!(
        (*sender, actual.sent_at, &actual.data),
        (para, expected.sent_at, &expected.data)
      );
    }
    let head = relay.horizontal[&para].head();
    TestExternalities::new(admitted.post_state.clone()).execute_with(|| {
      let snapshot = parachain_system::RelevantMessagingState::<Runtime>::get().unwrap();
      let [(sender, channel)] = snapshot.ingress_channels.as_slice() else {
        panic!("expected exactly one open incoming channel");
      };
      assert_eq!(*sender, para);
      assert_eq!(channel.msg_count as usize, packets.len());
      assert_eq!(channel.total_size as usize, packet_bytes);
      assert_eq!(channel.mqc_head, Some(head));
      let ready = crate::MessageQueue::footprint(origin.clone());
      assert_eq!(ready.ready_pages, 1);
      assert_eq!(ready.storage.count, COUNT as u64);
      assert_eq!(ready.storage.size, total_bytes as u64);
      assert_eq!(
        parachain_system::LastHrmpMqcHeads::<Runtime>::get()[&para].head(),
        head
      );
      assert!(!System::events().iter().any(|record| matches!(
        record.event,
        RuntimeEvent::MessageQueue(Event::Processed { .. })
      )));
      assert_eq!(Balances::free_balance(&bob), balance);
    });
    let context = context_with_hrmp_packets(
      &admitted.block.header,
      (2, RELAY_PARENT + 1),
      vec![],
      vec![],
      &mut relay,
      &[PEER],
    );
    let drained = author(admitted.post_state, &admitted.block.header, 2, context);
    assert_complete_block_replays_with_aura(&drained);
    let payout = TestExternalities::new(drained.post_state).execute_with(|| {
      let mut processed = Vec::new();
      for record in System::events() {
        match record.event {
          RuntimeEvent::MessageQueue(Event::Processed {
            id,
            origin: actual,
            success,
            ..
          }) => {
            assert!(success);
            assert_eq!(actual, origin);
            processed.push(id.0);
          }
          RuntimeEvent::MessageQueue(
            Event::OverweightEnqueued { .. } | Event::ProcessingFailed { .. },
          ) => {
            panic!("a supported program did not execute automatically");
          }
          _ => (),
        }
      }
      assert!(
        processed
          .into_iter()
          .eq(payloads.iter().map(|(topic, _)| *topic))
      );
      let ready = crate::MessageQueue::footprint(origin.clone());
      assert_eq!(ready.ready_pages, 0);
      assert_eq!(ready.storage.count, 0);
      assert_eq!(ready.storage.size, 0);
      assert_eq!(
        parachain_system::LastHrmpMqcHeads::<Runtime>::get()[&para].head(),
        head
      );
      let payout = Balances::free_balance(&bob) - balance;
      assert!(payout > 0);
      payout
    });
    packet_results.push((packets.len(), packet_bytes, head, payout));
  }
  let [
    (packed_count, packed_bytes, packed_head, packed_payout),
    (split_count, split_bytes, split_head, split_payout),
  ] = packet_results[..]
  else {
    unreachable!("both packet encodings must be replayed");
  };
  assert_eq!((packed_count, split_count), (1, COUNT));
  assert_eq!(split_bytes - packed_bytes, COUNT - 1);
  assert_ne!(packed_head, split_head);
  assert_eq!(packed_payout, split_payout);
}
