//! Matched context admission control, not a reference-host tariff.
use super::*;
use polkadot_sdk::{
  cumulus_pallet_parachain_system as parachain_system,
  cumulus_pallet_xcmp_queue::WeightInfoExt,
  cumulus_primitives_core::{InboundHrmpMessage, XcmpMessageFormat},
  frame_support::traits::BatchFootprint,
  sp_block_builder::runtime_decl_for_block_builder::BlockBuilder,
  sp_runtime::StateVersion,
};

#[path = "hashed_tail.rs"]
mod hashed_tail;
#[cfg(not(feature = "benchmark-authority-scaffolding"))]
#[path = "joint_ingress.rs"]
mod joint_ingress;
#[path = "packet_occupancy.rs"]
mod packet_occupancy;

#[derive(Clone, Default)]
pub(super) struct RelayQueues {
  downward: MessageQueueChain,
  pub(super) horizontal: BTreeMap<ParaId, MessageQueueChain>,
}

fn dmp(number: u32) -> InboundDownwardMessage {
  let program = subscription(number.into());
  InboundDownwardMessage {
    sent_at: number,
    msg: VersionedXcm::from(program).encode(),
  }
}

fn id(message: &InboundDownwardMessage) -> [u8; 32] {
  polkadot_sdk::sp_io::hashing::blake2_256(&message.msg)
}

fn context_with_messages(
  parent: &Header,
  number: u32,
  downward: Vec<InboundDownwardMessage>,
  sibling_body: Option<&[u8]>,
  queues: &mut RelayQueues,
  idle_peers: &[u32],
) -> InherentData {
  let peers: Vec<_> = std::iter::once(1000)
    .chain(idle_peers.iter().copied())
    .collect();
  let packets: Vec<_> = sibling_body.into_iter().map(|body| (1000, body)).collect();
  queues.horizontal.entry(1000u32.into()).or_default();
  context_with_sibling_packets(parent, number, downward, &packets, queues, &peers)
}

pub(super) fn context_with_sibling_packets(
  parent: &Header,
  number: u32,
  downward: Vec<InboundDownwardMessage>,
  packets: &[(u32, &[u8])],
  queues: &mut RelayQueues,
  peers: &[u32],
) -> InherentData {
  let packets = packets
    .iter()
    .map(|&(sender, body)| (sender, opaque_hrmp_packet(number, std::iter::once(body))))
    .collect();
  context_with_hrmp_packets(parent, (number, number), downward, packets, queues, peers)
}

pub(super) fn opaque_hrmp_packet<'a>(
  sent_at: u32,
  bodies: impl IntoIterator<Item = &'a [u8]>,
) -> InboundHrmpMessage {
  let mut data = XcmpMessageFormat::ConcatenatedOpaqueVersionedXcm.encode();
  for body in bodies {
    body.encode_to(&mut data);
  }
  InboundHrmpMessage { sent_at, data }
}

pub(super) fn context_with_hrmp_packets(
  parent: &Header,
  (number, relay_number): (u32, u32),
  downward: Vec<InboundDownwardMessage>,
  packets: Vec<(u32, InboundHrmpMessage)>,
  queues: &mut RelayQueues,
  peers: &[u32],
) -> InherentData {
  let mut data = inherent_data_for(parent, number);
  let mut context = data
    .get_data::<ParachainInherentData>(&INHERENT_IDENTIFIER)
    .unwrap()
    .unwrap();
  context.validation_data.relay_parent_number = relay_number;
  for message in &downward {
    queues.downward.extend_downward(message);
  }
  context.downward_messages = downward;
  for (sender, message) in packets {
    assert!(peers.contains(&sender) && message.sent_at <= relay_number);
    let sender = ParaId::from(sender);
    let messages = context.horizontal_messages.entry(sender).or_default();
    assert!(
      messages
        .last()
        .is_none_or(|last| last.sent_at < message.sent_at)
    );
    queues
      .horizontal
      .entry(sender)
      .or_default()
      .extend_hrmp(&message);
    messages.push(message);
  }
  let mut builder = RelayStateSproofBuilder {
    para_id: crate::PARACHAIN_ID.into(),
    current_slot: u64::from(number).into(),
    included_para_head: Some(context.validation_data.parent_head.clone()),
    dmq_mqc_head: Some(queues.downward.head()),
    ..Default::default()
  };
  for peer in peers.iter().copied().map(ParaId::from) {
    // Same ordinary channel capacity for the sender and idle peers, in both directions.
    for inbound in [true, false] {
      let channel = if inbound {
        builder.upsert_inbound_channel(peer)
      } else {
        builder.upsert_outbound_channel(peer)
      };
      channel.max_capacity = 8;
      channel.max_total_size = 8192;
      channel.max_message_size = 65_536;
    }
    let channel = builder.upsert_inbound_channel(peer);
    channel.mqc_head = queues.horizontal.get(&peer).map(MessageQueueChain::head);
    if let Some(packets) = context.horizontal_messages.get(&peer) {
      channel.msg_count = packets.len().try_into().unwrap();
      channel.total_size = packets
        .iter()
        .map(|packet| u32::try_from(packet.data.len()).unwrap())
        .sum();
      assert!(
        channel.msg_count <= channel.max_capacity && channel.total_size <= channel.max_total_size
      );
    }
  }
  let (root, proof) = builder.into_state_root_and_proof();
  context.validation_data.relay_parent_storage_root = root;
  context.relay_chain_state = proof;
  data.replace_data(INHERENT_IDENTIFIER, &context);
  data
}

fn funded_genesis(
  signer: &sr25519::Pair,
  para: ParaId,
  amount: crate::Balance,
  body: &[u8],
) -> (Storage, Weight) {
  funded_genesis_for_peers(signer, &[para], amount, body)
}

fn funded_genesis_for_peers(
  signer: &sr25519::Pair,
  peers: &[ParaId],
  amount: crate::Balance,
  body: &[u8],
) -> (Storage, Weight) {
  type X = <Runtime as polkadot_sdk::cumulus_pallet_xcmp_queue::Config>::WeightInfo;
  let alice = crate::AccountId::from(signer.public());
  // Only ingress gets the cold singleton quote. Stock zero ProofSize leaves the
  // page pending, so use the override to exercise handoff to ordinary MQ service.
  let ingress = X::uncached_enqueue_xcmp_messages()
    + X::enqueue_xcmp_messages(
      0,
      &BatchFootprint {
        msgs_count: 1,
        size_in_bytes: body.len().try_into().unwrap(),
        new_pages_count: 1,
      },
      true,
    );
  let ingress = ingress * u64::try_from(peers.len()).unwrap();
  TestExternalities::new(reference_genesis_storage(&[])).execute_with(|| {
    for &para in peers {
      let sovereign: crate::AccountId = Sibling::from(para).into_account_truncating();
      assert_ok!(Balances::transfer_keep_alive(
        RuntimeOrigin::signed(alice.clone()),
        MultiAddress::Id(sovereign),
        2 * amount
      ));
    }
    parachain_system::ReservedXcmpWeightOverride::<Runtime>::put(ingress);
    (current_top_storage(), ingress)
  })
}

#[test]
fn rolling_context_handoff_services_previous_parent_and_sibling_once() {
  const CHANNELS: &[u32] = &[1000, 1001, 1002, 1003];
  for senders in [&CHANNELS[..1], CHANNELS] {
    assert_rolling_context_handoff(CHANNELS, senders);
  }
}

fn assert_rolling_context_handoff(channels: &[u32], peers: &[u32]) {
  use polkadot_sdk::pallet_message_queue::Event;

  let signer = polkadot_sdk::sp_keyring::Sr25519Keyring::Alice.pair();
  let bob = polkadot_sdk::sp_keyring::Sr25519Keyring::Bob.to_account_id();
  let paras: Vec<_> = peers.iter().copied().map(ParaId::from).collect();
  let amount = 10_000 * crate::EXISTENTIAL_DEPOSIT;
  let outbound = |peer: u32, number: u8| {
    let (mut topic, mut program) = paid_transfer(amount, &bob);
    topic[..4].copy_from_slice(&peer.to_le_bytes());
    topic[4] = number;
    let Some(SetTopic(tag)) = program.0.last_mut() else {
      panic!("expected a sibling message topic");
    };
    *tag = topic;
    (topic, VersionedXcm::from(program).encode())
  };
  let (_, sample) = outbound(peers[0], 1);
  // Test real context custody for one or four cold senders; MQ service stays stock.
  let (mut state, _) = funded_genesis_for_peers(&signer, &paras, 2 * amount, &sample);
  let mut header = parent_header_for(state.clone(), &[], 0);
  let mut queues = RelayQueues::default();
  let mut previous = Vec::new();
  let mut balance =
    TestExternalities::new(state.clone()).execute_with(|| Balances::free_balance(&bob));

  for number in 1..=3u32 {
    let down = (number < 3).then(|| dmp(number));
    let new: Vec<_> = down
      .iter()
      .flat_map(|_| peers)
      .map(|&peer| (peer, outbound(peer, number.try_into().unwrap())))
      .collect();
    let packets: Vec<_> = new
      .iter()
      .map(|(peer, (_, body))| (*peer, body.as_slice()))
      .collect();
    let data = context_with_sibling_packets(
      &header,
      number,
      down.iter().cloned().collect(),
      &packets,
      &mut queues,
      channels,
    );
    let authored = author_complete_block_after_with_context(
      state,
      &[],
      &header,
      number,
      UserDemand::ActorOnly,
      &signer,
      0,
      &BTreeMap::new(),
      &[],
      data,
    );
    assert_complete_block_replays_with_aura(&authored);
    balance = TestExternalities::new(authored.post_state.clone()).execute_with(|| {
      let mut processed = Vec::new();
      for record in System::events() {
        match record.event {
          RuntimeEvent::MessageQueue(Event::Processed {
            id,
            origin,
            success,
            ..
          }) => {
            assert!(success);
            processed.push((origin, id.0));
          }
          RuntimeEvent::MessageQueue(
            Event::OverweightEnqueued { .. } | Event::ProcessingFailed { .. },
          ) => {
            panic!("authenticated small message failed automatic service");
          }
          _ => (),
        }
      }
      let after = Balances::free_balance(&bob);
      assert_eq!(processed.len(), previous.len());
      assert!(previous.iter().all(|item| processed.contains(item)));
      if previous.is_empty() {
        assert_eq!(after, balance);
      } else {
        assert!(after > balance && after - balance <= amount * peers.len() as u128);
      }
      let assert_custody = |origin, bytes: Option<usize>| {
        let pending = crate::MessageQueue::footprint(origin);
        assert_eq!(pending.ready_pages, u32::from(bytes.is_some()));
        assert_eq!(pending.storage.count, u64::from(bytes.is_some()));
        assert_eq!(pending.storage.size, bytes.unwrap_or_default() as u64);
      };
      assert_custody(
        AggregateMessageOrigin::Parent,
        down.as_ref().map(|msg| msg.msg.len()),
      );
      let snapshot = parachain_system::RelevantMessagingState::<Runtime>::get().unwrap();
      for direction in [&snapshot.ingress_channels, &snapshot.egress_channels] {
        assert_eq!(
          direction
            .iter()
            .map(|(peer, _)| u32::from(*peer))
            .collect::<Vec<_>>(),
          channels
        );
      }
      let heads = parachain_system::LastHrmpMqcHeads::<Runtime>::get();
      // Cumulus persists default heads for idle channels on the empty-context branch.
      assert_eq!(
        heads.len(),
        if down.is_none() {
          channels.len()
        } else {
          paras.len()
        }
      );
      for (index, &para) in paras.iter().enumerate() {
        assert_custody(
          AggregateMessageOrigin::Sibling(para),
          new.get(index).map(|(_, (_, body))| body.len()),
        );
        assert_eq!(heads[&para].head(), queues.horizontal[&para].head());
      }
      for &idle in &channels[peers.len()..] {
        let idle = ParaId::from(idle);
        assert_custody(AggregateMessageOrigin::Sibling(idle), None);
        assert_eq!(
          heads.get(&idle).map(MessageQueueChain::head),
          down.is_none().then(|| MessageQueueChain::default().head())
        );
      }
      assert_eq!(
        parachain_system::LastDmqMqcHead::<Runtime>::get().head(),
        queues.downward.head()
      );
      after
    });
    previous = down
      .iter()
      .map(|parent| (AggregateMessageOrigin::Parent, id(parent)))
      .chain(
        new
          .into_iter()
          .map(|(peer, (topic, _))| (AggregateMessageOrigin::Sibling(peer.into()), topic)),
      )
      .collect();
    header = authored.block.header;
    state = authored.post_state;
  }
}

#[test]
fn parent_burst_clears_with_paid_sibling_while_parent_ingress_continues() {
  use polkadot_sdk::pallet_message_queue::Event;
  use std::collections::VecDeque;
  type Weigher = <Runtime as polkadot_sdk::pallet_xcm::Config>::Weigher;

  let signer = polkadot_sdk::sp_keyring::Sr25519Keyring::Alice.pair();
  let bob = polkadot_sdk::sp_keyring::Sr25519Keyring::Bob.to_account_id();
  let para = ParaId::from(1000u32);
  let sibling_origin = AggregateMessageOrigin::Sibling(para);
  let amount = 10_000 * crate::EXISTENTIAL_DEPOSIT;
  let (topic, mut paid) = paid_transfer(amount, &bob);
  pad_paid_head(&mut paid);
  let paid_required = Weigher::weight(&mut paid, Weight::MAX).unwrap();
  let parent_required = Weigher::weight(&mut subscription(0), Weight::MAX).unwrap();
  let service = crate::configs::MessageQueueServiceWeight::get();
  let control = single_head_control();
  assert!((paid_required + control).all_lte(service));
  let paid = VersionedXcm::from(paid).encode();
  let (genesis, _) = funded_genesis(&signer, para, amount, &paid);
  let ancestor = parent_header_for(genesis.clone(), &[], 0);

  for burst in [1u32, 16] {
    let declaration = paid_required + parent_required * u64::from(burst);
    assert!((declaration + control * u64::from(burst + 1)).ref_time() < service.ref_time());
    assert_eq!(declaration.proof_size() > service.proof_size(), burst > 1);

    let mut state = genesis.clone();
    let mut header = ancestor.clone();
    let mut queues = RelayQueues::default();
    let mut pending = VecDeque::new();
    let mut paid_pending = false;
    let mut balance =
      TestExternalities::new(state.clone()).execute_with(|| Balances::free_balance(&bob));
    for number in 1..=4u32 {
      let count = if number == 1 { burst } else { 1 };
      let down: Vec<_> = (0..count)
        .map(|offset| InboundDownwardMessage {
          sent_at: number,
          msg: VersionedXcm::from(subscription(u64::from(16 * number + offset))).encode(),
        })
        .collect();
      let paid_body = (number == 1).then_some(paid.as_slice());
      let data = context_with_messages(&header, number, down.clone(), paid_body, &mut queues, &[]);
      let authored = author_complete_block_after_with_context(
        state,
        &[],
        &header,
        number,
        UserDemand::ActorOnly,
        &signer,
        0,
        &BTreeMap::new(),
        &[],
        data,
      );
      assert_complete_block_replays_with_aura(&authored);
      balance = TestExternalities::new(authored.post_state.clone()).execute_with(|| {
        let mut sibling_processed = false;
        for record in System::events() {
          match record.event {
            RuntimeEvent::MessageQueue(Event::Processed {
              id,
              origin: AggregateMessageOrigin::Parent,
              success,
              ..
            }) => {
              assert!(success);
              let (head, _) = pending.pop_front().expect("unexpected Parent message");
              assert_eq!(id.0, head, "Parent FIFO order changed");
            }
            RuntimeEvent::MessageQueue(Event::Processed {
              id,
              origin,
              success,
              ..
            }) => {
              assert_eq!(origin, sibling_origin);
              assert!(success && paid_pending);
              assert_eq!(id.0, topic);
              paid_pending = false;
              sibling_processed = true;
            }
            RuntimeEvent::MessageQueue(
              Event::OverweightEnqueued { .. } | Event::ProcessingFailed { .. },
            ) => {
              panic!("supported ingress did not remain automatically serviceable");
            }
            _ => (),
          }
        }
        let after = Balances::free_balance(&bob);
        if sibling_processed {
          assert!(after > balance && after - balance <= amount);
        } else {
          assert_eq!(after, balance);
        }

        // The current arrivals enter the ledger below, so they cannot mask lost or repeated work.
        if burst > 1 && number == 2 {
          assert!(!pending.is_empty() || paid_pending);
          assert!(pending.len() + usize::from(paid_pending) < burst as usize + 1);
        } else {
          assert!(pending.is_empty() && !paid_pending);
        }
        pending.extend(
          down
            .iter()
            .map(|message| (id(message), message.msg.len() as u64)),
        );
        paid_pending |= paid_body.is_some();
        let parent_footprint = crate::MessageQueue::footprint(AggregateMessageOrigin::Parent);
        assert!(parent_footprint.ready_pages > 0);
        assert_eq!(parent_footprint.storage.count, pending.len() as u64);
        assert_eq!(
          parent_footprint.storage.size,
          pending.iter().map(|(_, size)| *size).sum::<u64>()
        );
        let sibling_footprint = crate::MessageQueue::footprint(sibling_origin.clone());
        assert_eq!(sibling_footprint.ready_pages, u32::from(paid_pending));
        assert_eq!(sibling_footprint.storage.count, u64::from(paid_pending));
        assert_eq!(
          sibling_footprint.storage.size,
          if paid_pending { paid.len() as u64 } else { 0 }
        );
        assert_eq!(
          parachain_system::LastDmqMqcHead::<Runtime>::get().head(),
          queues.downward.head()
        );
        assert_eq!(
          parachain_system::LastHrmpMqcHeads::<Runtime>::get()[&para].head(),
          queues.horizontal[&para].head()
        );
        after
      });
      header = authored.block.header;
      state = authored.post_state;
    }
  }
}

#[test]
fn relay_channel_snapshot_varies_independently_of_inbound_messages() {
  let signer = polkadot_sdk::sp_keyring::Sr25519Keyring::Alice.pair();
  let bob = polkadot_sdk::sp_keyring::Sr25519Keyring::Bob.to_account_id();
  let para = ParaId::from(1000u32);
  let amount = 10_000 * crate::EXISTENTIAL_DEPOSIT;
  let (topic, program) = paid_transfer(amount, &bob);
  let body = VersionedXcm::from(program).encode();
  let (genesis, ingress) = funded_genesis(&signer, para, amount, &body);
  let author = |state, parent: &Header, n, data| {
    author_complete_block_after_with_context(
      state,
      &[],
      parent,
      n,
      UserDemand::ActorOnly,
      &signer,
      0,
      &BTreeMap::new(),
      &[],
      data,
    )
  };
  let ancestor = parent_header_for(genesis.clone(), &[], 0);
  const WIDE: &[u32] = &[1001, 1002, 1003];
  let mut all_messages = None;
  for previous_idle in [&[][..], WIDE] {
    let previous = 1 + previous_idle.len();
    let mut queues = RelayQueues::default();
    let old = author(
      genesis.clone(),
      &ancestor,
      1,
      context_with_messages(&ancestor, 1, vec![dmp(1)], None, &mut queues, previous_idle),
    );
    TestExternalities::new(old.post_state.clone()).execute_with(|| {
      let stored = parachain_system::RelevantMessagingState::<Runtime>::get().unwrap();
      assert_eq!(
        (stored.ingress_channels.len(), stored.egress_channels.len()),
        (previous, previous)
      );
    });
    let baseline_queues = queues;
    let mut shared_root = None;
    let mut sizes = Vec::new();
    let mut cells = Vec::new();
    let run = |call| {
      Executive::apply_extrinsic(call)
        .expect("valid context extrinsic")
        .expect("successful context dispatch");
      polkadot_sdk::sp_io::storage::root(StateVersion::V1)
    };

    // rococo-local genesis permits four inbound and four outbound channels. Only 1000 sends.
    for idle in [&[][..], WIDE] {
      let open = 1 + idle.len();
      let mut queues = baseline_queues.clone();
      let data = context_with_messages(
        &old.block.header,
        2,
        vec![dmp(2)],
        Some(&body),
        &mut queues,
        idle,
      );
      let authored = author(old.post_state.clone(), &old.block.header, 2, data);
      assert_complete_block_replays_with_aura(&authored);
      TestExternalities::new(authored.pre_state.clone()).execute_with(|| {
        assert!(
          <Runtime as BlockBuilder<Block>>::check_inherents(
            authored.block.clone().into(),
            authored.inherent_data.clone()
          )
          .ok()
        );
      });
      let xt = &authored.block.extrinsics[0];
      let RuntimeCall::ParachainSystem(parachain_system::Call::set_validation_data {
        data,
        inbound_messages_data,
      }) = &xt.function
      else {
        panic!("context must be first")
      };
      let (down, down_hash) = inbound_messages_data.downward_messages.messages();
      let (side, side_hash) = inbound_messages_data.horizontal_messages.messages();
      assert_eq!(
        (down.len(), down_hash.len(), side.len(), side_hash.len()),
        (1, 0, 1, 0)
      );
      let mut prefix = TestExternalities::new(authored.pre_state.clone());
      prefix.execute_with(|| {
        Executive::initialize_block(&authored.block.header);
        let processed: Vec<_> = System::events()
          .into_iter()
          .filter_map(|r| match r.event {
            RuntimeEvent::MessageQueue(polkadot_sdk::pallet_message_queue::Event::Processed {
              id,
              origin,
              success,
              ..
            }) => Some((id.0, origin, success)),
            _ => None,
          })
          .collect();
        assert_eq!(
          processed,
          vec![(id(&dmp(1)), AggregateMessageOrigin::Parent, true)]
        );
        assert!(parachain_system::ValidationData::<Runtime>::get().is_none());
        for origin in [
          AggregateMessageOrigin::Parent,
          AggregateMessageOrigin::Sibling(para),
        ] {
          assert_eq!(crate::MessageQueue::footprint(origin).storage.count, 0);
        }
      });
      prefix.commit_all().unwrap();
      let (snapshot, parent_root) = prefix.into_raw_snapshot();
      let messages = inbound_messages_data.encode();
      assert_eq!(
        all_messages.get_or_insert_with(|| messages.clone()),
        &messages
      );
      assert_eq!(
        *shared_root.get_or_insert(parent_root),
        parent_root,
        "unequal local prefixes"
      );
      sizes.push((xt.encoded_size(), data.relay_chain_state.encoded_size()));
      let fresh =
        || TestExternalities::from_raw_snapshot(snapshot.clone(), parent_root, StateVersion::V1);
      // Author API runs after initialization; the validator checks the actual block from parent state.
      // Compare exact bytes outside the measured apply, without priming its storage/proof recorder.
      fresh().execute_with(|| {
        let generated =
          <Runtime as BlockBuilder<Block>>::inherent_extrinsics(authored.inherent_data.clone());
        assert_eq!(generated[0].encode(), xt.encode());
      });
      let mut captured = fresh();
      let (end, proof) = captured.execute_and_prove(|| run(xt.clone()));
      let compact = proof.to_compact_proof::<BlakeTwo256>(parent_root).unwrap();
      captured.commit_all().unwrap();
      captured.execute_with(|| {
        assert_eq!(
          parachain_system::ValidationData::<Runtime>::get().unwrap(),
          data.validation_data
        );
        assert_eq!(
          parachain_system::RelayStateProof::<Runtime>::get().unwrap(),
          data.relay_chain_state
        );
        assert_eq!(
          parachain_system::LastDmqMqcHead::<Runtime>::get().head(),
          queues.downward.head()
        );
        let snapshot = parachain_system::RelevantMessagingState::<Runtime>::get().unwrap();
        let expected: Vec<_> = std::iter::once(para)
          .chain(idle.iter().copied().map(ParaId::from))
          .collect();
        for channels in [&snapshot.ingress_channels, &snapshot.egress_channels] {
          assert_eq!(
            channels.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
            expected
          );
          for (_, channel) in channels.iter().skip(1) {
            assert!(channel.mqc_head.is_none());
            assert_eq!(channel.msg_count, 0);
            assert_eq!(channel.max_capacity, 8);
          }
        }
        for peer in expected.iter().skip(1) {
          assert_eq!(
            crate::MessageQueue::footprint(AggregateMessageOrigin::Sibling(*peer))
              .storage
              .count,
            0
          );
        }
        assert_eq!(
          parachain_system::LastHrmpMqcHeads::<Runtime>::get()[&para].head(),
          queues.horizontal[&para].head()
        );
        for origin in [
          AggregateMessageOrigin::Parent,
          AggregateMessageOrigin::Sibling(para),
        ] {
          assert_eq!(crate::MessageQueue::footprint(origin).storage.count, 1);
        }
      });
      println!(
        "CONTEXT_BODY previous_each={previous} ingress_channels={open} egress_channels={open} senders=1 encoded={} relay_proof_encoded={} ingress={ingress:?} raw={} compact={} old_service_outside=true",
        xt.encoded_size(),
        data.relay_chain_state.encoded_size(),
        proof.encoded_size(),
        compact.encoded_size()
      );
      cells.push((open, snapshot, parent_root, xt.clone(), end));
      let before = TestExternalities::new(authored.post_state.clone())
        .execute_with(|| Balances::free_balance(&bob));
      let final_block = author(
        authored.post_state,
        &authored.block.header,
        3,
        context_with_messages(&authored.block.header, 3, vec![], None, &mut queues, idle),
      );
      assert_complete_block_replays_with_aura(&final_block);
      TestExternalities::new(final_block.post_state).execute_with(|| {
        let mut done = Vec::new();
        for r in System::events() {
          if let RuntimeEvent::MessageQueue(
            polkadot_sdk::pallet_message_queue::Event::Processed {
              id,
              origin,
              success,
              ..
            },
          ) = r.event
          {
            assert!(success);
            done.push((origin, id.0));
          }
        }
        assert_eq!(done.len(), 2);
        assert!(done.contains(&(AggregateMessageOrigin::Parent, id(&dmp(2)))));
        assert!(done.contains(&(AggregateMessageOrigin::Sibling(para), topic)));
        assert!(Balances::free_balance(&bob) > before);
      });
    }
    let [(xt_small, relay_small), (xt_wide, relay_wide)] = sizes[..] else {
      unreachable!()
    };
    assert!(relay_wide > relay_small);
    // In these matched operands the extra proof bytes are already inside the extrinsic.
    assert_eq!(xt_wide - xt_small, relay_wide - relay_small);
    // Fresh copies of the same local parent, one warmup per arm, then ABBA/BAAB.
    for (i, arm) in [0, 1, 0, 1, 1, 0, 1, 0, 0, 1].into_iter().enumerate() {
      let (open, snapshot, parent_root, xt, end) = &cells[arm];
      let mut ext =
        TestExternalities::from_raw_snapshot(snapshot.clone(), *parent_root, StateVersion::V1);
      let call = xt.clone();
      let start = std::time::Instant::now();
      let actual = ext.execute_with(|| run(call));
      ext.commit_all().unwrap();
      let ns = start.elapsed().as_nanos();
      assert_eq!(&actual, end);
      if i >= 2 {
        println!(
          "CONTEXT_NATIVE previous_each={previous} open_each_direction={open} sample={} apply_root_memory_commit_ns={ns}",
          i - 2
        );
      }
    }
  }
}
