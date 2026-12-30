//! Native single-full DMP, authenticated custody and optional parent queue execution.
#[path = "close_execution.rs"]
mod close_execution;
#[path = "retained_pages.rs"]
mod retained_pages;
use super::*;
use crate::configs::{
  close_binding::{Peer, peers, read_peers},
  unsigned::single_head::{SingleHead, admits, prepare},
};
use codec::DecodeAll;
use parachain_system::{
  RelayChainStateProof,
  parachain_inherent::{AbridgedInboundDownwardMessages, InboundMessagesData},
};
use polkadot_sdk::cumulus_primitives_core::{
  AbridgedHrmpChannel,
  relay_chain::{HrmpChannelId, well_known_keys as wk},
};

fn with_single_head<T>(f: impl FnOnce() -> T) -> T {
  struct Reset;
  impl Drop for Reset {
    fn drop(&mut self) {
      SingleHead::reset();
    }
  }
  assert!(!SingleHead::get());
  let _reset = Reset;
  SingleHead::set(true);
  f()
}

fn context(
  parent: &Header,
  at: u32,
  messages: Vec<InboundDownwardMessage>,
  egress: Option<(u32, Option<H256>)>,
  final_head: H256,
) -> InherentData {
  context_capacity(parent, at, messages, egress, final_head, (8, 1024 * 1024))
}

fn context_capacity(
  parent: &Header,
  at: u32,
  messages: Vec<InboundDownwardMessage>,
  egress: Option<(u32, Option<H256>)>,
  final_head: H256,
  capacity: (u32, u32),
) -> InherentData {
  let mut data = inherent_data_for(parent, at);
  let mut ctx = data
    .get_data::<ParachainInherentData>(&INHERENT_IDENTIFIER)
    .unwrap()
    .unwrap();
  ctx.downward_messages = messages;
  let sender = crate::PARACHAIN_ID.into();
  let mut relay = RelayStateSproofBuilder {
    para_id: sender,
    current_slot: u64::from(at).into(),
    included_para_head: Some(ctx.validation_data.parent_head.clone()),
    dmq_mqc_head: Some(final_head),
    relay_dispatch_queue_remaining_capacity: Some(capacity),
    ..Default::default()
  };
  relay.host_config.max_head_data_size = 512;
  relay.host_config.max_upward_message_num_per_candidate = 5;
  relay.host_config.max_upward_queue_count = 8;
  relay.host_config.max_upward_queue_size = 1024 * 1024;
  relay.host_config.max_upward_message_size = 50 * 1024;
  if let Some((id, pending)) = egress {
    let recipient = id.into();
    let channel = relay.upsert_outbound_channel(recipient);
    channel.max_capacity = 8;
    channel.max_total_size = 4096;
    channel.max_message_size = 4096;
    let full = (channel.clone(), 0u128, 0u128, pending).encode();
    relay
      .additional_key_values
      .push((wk::hrmp_channels(HrmpChannelId { sender, recipient }), full));
  } else {
    relay.hrmp_egress_channel_index = Some(vec![]);
  }
  let (root, proof) = relay.into_state_root_and_proof();
  ctx.validation_data.relay_parent_storage_root = root;
  ctx.relay_chain_state = proof;
  data.replace_data(INHERENT_IDENTIFIER, &ctx);
  data
}

fn split(messages: &[InboundDownwardMessage], keep: usize) -> AbridgedInboundDownwardMessages {
  let hashes = messages[keep..]
    .iter()
    .map(HashedMessage::from)
    .collect::<Vec<_>>();
  AbridgedInboundDownwardMessages::decode_all(&mut &(&messages[..keep], hashes).encode()[..])
    .unwrap()
}

fn inbound(xt: &mut crate::UncheckedExtrinsic) -> &mut InboundMessagesData {
  let RuntimeCall::ParachainSystem(parachain_system::Call::set_validation_data {
    inbound_messages_data,
    ..
  }) = &mut xt.function
  else {
    panic!("context first")
  };
  inbound_messages_data
}

fn reject(authored: &AuthoredBlock, replacement: AbridgedInboundDownwardMessages) {
  let mut block = authored.block.clone();
  inbound(&mut block.extrinsics[0]).downward_messages = replacement;
  TestExternalities::new(authored.pre_state.clone()).execute_with(|| {
    assert_geometry_refusal(block, authored.inherent_data.clone());
  });
}

fn assert_geometry_refusal(block: Block, data: InherentData) {
  let checked = <Runtime as BlockBuilder<Block>>::check_inherents(block.clone().into(), data);
  assert!(checked.fatal_error());
  assert_eq!(
    checked
      .get_error::<()>(&crate::apis::CONTEXT_GEOMETRY_INHERENT_IDENTIFIER)
      .unwrap(),
    Some(())
  );
  Executive::initialize_block(&block.header);
  let root = polkadot_sdk::sp_io::storage::root(StateVersion::V1);
  assert_eq!(
    apply_shared_candidate(block.extrinsics[0].clone()),
    Err(InvalidTransaction::BadMandatory.into())
  );
  assert_eq!(polkadot_sdk::sp_io::storage::root(StateVersion::V1), root);
  assert!(!parachain_system::ValidationData::<Runtime>::exists());
}

fn author(state: Storage, parent: &Header, at: u32, data: InherentData) -> AuthoredBlock {
  author_with_seal(state, parent, at, data).0
}

fn author_with_seal(
  state: Storage,
  parent: &Header,
  at: u32,
  data: InherentData,
) -> (AuthoredBlock, Header) {
  let signer = polkadot_sdk::sp_keyring::Sr25519Keyring::Alice.pair();
  let authored = author_complete_block_after_with_context(
    state,
    &[],
    parent,
    at,
    UserDemand::ActorOnly,
    &signer,
    0,
    &BTreeMap::new(),
    &[],
    data,
  );
  let (sealed, regenerated) = replay_and_regenerate(&authored);
  assert_eq!(regenerated.encode(), authored.block.extrinsics[0].encode());
  (authored, sealed)
}

fn replay_and_regenerate(authored: &AuthoredBlock) -> (Header, crate::UncheckedExtrinsic) {
  let sealed = assert_complete_block_replays_with_aura(authored);
  let regenerated = TestExternalities::new(authored.pre_state.clone()).execute_with(|| {
    assert!(
      <Runtime as BlockBuilder<Block>>::check_inherents(
        authored.block.clone().into(),
        authored.inherent_data.clone()
      )
      .ok()
    );
    <Runtime as BlockBuilder<Block>>::inherent_extrinsics(authored.inherent_data.clone()).remove(0)
  });
  (sealed, regenerated)
}

fn assert_parent_link(parent: &Header, pre: &Storage, child: &Header, block: &Block) {
  let RuntimeCall::ParachainSystem(parachain_system::Call::set_validation_data { data, .. }) =
    &block.extrinsics[0].function
  else {
    panic!("context first")
  };
  assert_eq!(child.parent_hash(), &parent.hash());
  assert_eq!(data.validation_data.parent_head, HeadData(parent.encode()));
  assert_eq!(
    externalities_with_bound_code(pre.clone()).backend.root(),
    parent.state_root()
  );
}

#[test]
fn single_head_author_check_dispatch_and_reoffer() {
  let genesis = reference_genesis_storage(&[]);
  let parent = parent_header_for(genesis.clone(), &[], 0);
  let notice = InboundDownwardMessage {
    sent_at: 1,
    msg: VersionedXcm::from(Xcm::<()>(vec![HrmpChannelClosing {
      initiator: 1000,
      sender: 2000,
      recipient: 1000,
    }]))
    .encode(),
  };
  let tail = InboundDownwardMessage {
    sent_at: 1,
    msg: VersionedXcm::from(Xcm::<()>(vec![SetTopic([7; 32])])).encode(),
  };
  let mut chain = MessageQueueChain::default();
  let bound = chain.extend_downward(&notice).head();
  let final_head = chain.extend_downward(&tail).head();
  assert_ne!(bound, final_head);
  let messages = vec![notice, tail];
  let closing = Some((1000, Some(bound)));
  let data = context(&parent, 1, messages.clone(), closing, final_head);
  // The unmodified SDK author fits both. This is not a size-driven stock split.
  TestExternalities::new(genesis.clone()).execute_with(|| {
    let mut stock = <Runtime as BlockBuilder<Block>>::inherent_extrinsics(data.clone());
    assert_eq!(
      inbound(&mut stock[0]).downward_messages,
      split(&messages, 2)
    );
  });
  with_single_head(|| {
    let first = author(genesis.clone(), &parent, 1, data);
    let mut xt = first.block.extrinsics[0].clone();
    assert_eq!(inbound(&mut xt).downward_messages, split(&messages, 1));
    let RuntimeCall::ParachainSystem(parachain_system::Call::set_validation_data { data, .. }) =
      xt.function
    else {
      unreachable!()
    };
    let sender = crate::PARACHAIN_ID.into();
    let proof = RelayChainStateProof::new(
      sender,
      data.validation_data.relay_parent_storage_root,
      data.relay_chain_state,
    )
    .unwrap();
    let key = wk::hrmp_channels(HrmpChannelId {
      sender,
      recipient: 1000.into(),
    });
    let (channel, a, b, binding): (AbridgedHrmpChannel, u128, u128, Option<H256>) =
      proof.read_entry(&key, None).unwrap();
    assert_eq!((a, b, binding), (0, 0, Some(bound)));
    let snapshot = proof
      .read_messaging_state_snapshot(&proof.read_abridged_host_configuration().unwrap())
      .unwrap();
    assert_eq!(snapshot.egress_channels, vec![(1000.into(), channel)]);
    assert_eq!(snapshot.dmq_mqc_head, final_head);
    let verify = |state: Storage, head, reverse_idx| {
      TestExternalities::new(state).execute_with(|| {
        assert_eq!(
          parachain_system::ProcessedDownwardMessages::<Runtime>::get(),
          1
        );
        assert_eq!(
          parachain_system::LastDmqMqcHead::<Runtime>::get().head(),
          head
        );
        let cursor = parachain_system::LastProcessedDownwardMessage::<Runtime>::get().unwrap();
        assert_eq!((cursor.sent_at, cursor.reverse_idx), (1, reverse_idx));
      })
    };
    let check_binding = |state: Storage, egress: Option<(u32, Option<H256>)>, ingested| {
      TestExternalities::new(state).execute_with(|| {
        let expected = egress
          .into_iter()
          .map(|(id, pending)| Peer {
            recipient: id.into(),
            pending,
            ingested,
            admitted: false,
            executed: false,
          })
          .collect::<Vec<_>>();
        assert_eq!(peers().as_slice(), expected.as_slice());
      });
    };
    verify(first.post_state.clone(), bound, 1);
    check_binding(first.post_state.clone(), closing, true);
    TestExternalities::new(first.post_state.clone()).execute_with(|| {
      let parent = crate::MessageQueue::footprint(AggregateMessageOrigin::Parent);
      assert_eq!(
        (parent.storage.count, parent.storage.size),
        (1, messages[0].msg.len() as u64)
      );
    });
    reject(&first, split(&messages, 2));
    reject(&first, split(&messages, 0));
    for (count, bytes) in [(34, 1), (1, 12_284), (1, 0)] {
      let invalid = vec![
        InboundDownwardMessage {
          sent_at: 1,
          msg: vec![1; bytes]
        };
        count
      ];
      reject(&first, split(&invalid, 1));
    }
    // Same proven DMP history, only the channel binding changes. The final
    // MQC including the hashed tail cannot stand in for the notice head.
    for egress in [
      None,
      Some((1000, None)),
      Some((1000, Some(final_head))),
      Some((1001, Some(bound))),
    ] {
      let stale = author(
        genesis.clone(),
        &parent,
        1,
        context(&parent, 1, messages.clone(), egress, final_head),
      );
      verify(stale.post_state.clone(), bound, 1);
      check_binding(stale.post_state.clone(), egress, false);
      TestExternalities::new(stale.post_state).execute_with(|| {
        let queue = crate::MessageQueue::footprint(AggregateMessageOrigin::Parent);
        assert_eq!((queue.storage.count, queue.storage.size), (0, 0));
      });
      // A replacement or removal must also retire an already ingested binding.
      let next = author(
        first.post_state.clone(),
        &first.block.header,
        2,
        context(
          &first.block.header,
          2,
          messages[1..].to_vec(),
          egress,
          final_head,
        ),
      );
      verify(next.post_state.clone(), final_head, 0);
      check_binding(next.post_state.clone(), egress, false);
      TestExternalities::new(next.post_state).execute_with(|| {
        let queue = crate::MessageQueue::footprint(AggregateMessageOrigin::Parent);
        assert_eq!(
          (queue.storage.count, queue.storage.size),
          (1, messages[1].msg.len() as u64)
        );
      });
    }
    let data = context(
      &first.block.header,
      2,
      messages[1..].to_vec(),
      closing,
      final_head,
    );
    let second = author(first.post_state, &first.block.header, 2, data);
    assert_eq!(
      inbound(&mut second.block.extrinsics[0].clone()).downward_messages,
      split(&messages[1..], 1)
    );
    verify(second.post_state.clone(), final_head, 0);
    check_binding(second.post_state, closing, true);
  });
  assert!(!SingleHead::get());
}

#[test]
fn equal_parent_splits_keep_mqc_positions_across_cursor_reoffer() {
  use crate::tests::asset_registry_integration_tests::assert_preset_assets;
  let pair = vec![
    InboundDownwardMessage {
      sent_at: 1,
      msg: parent_dmp::RELAY_SPLIT_PAYLOAD.to_vec(),
    };
    2
  ];
  for preset in crate::genesis_config_presets::preset_names() {
    let genesis = preset_genesis_storage(&[], &preset);
    let id = TestExternalities::new(genesis.clone()).execute_with(|| assert_preset_assets(&preset));
    reoffer_pair(genesis, &pair, |_, _, links| {
      let queue = crate::MessageQueue::footprint(AggregateMessageOrigin::Parent);
      // A fee refusal stops at the original split. Cursor reoffer must
      // append only new links, including when both bodies are identical.
      assert_eq!(queue.storage.count, links.len() as u64);
      assert_eq!(queue.storage.size, (links.len() * pair[0].msg.len()) as u64);
      parent_dmp::assert_fee_custody(id, 0, 0);
    });
  }
}

#[test]
fn shared_topic_claims_retire_in_original_order_across_reoffer() {
  check_claim_reoffer(false);
}

#[test]
fn identical_incomplete_claims_retire_distinct_links_across_reoffer() {
  check_claim_reoffer(true);
}

fn check_claim_reoffer(repeat_blocked: bool) {
  use crate::{
    Assets,
    tests::{
      asset_registry_integration_tests::assert_preset_assets, common::assert_parent_backing,
    },
  };
  use polkadot_sdk::{
    frame_support::traits::fungibles::Inspect, frame_system::Phase,
    pallet_message_queue::Event as QueueEvent, pallet_xcm::Event as XcmEvent,
    sp_keyring::Sr25519Keyring,
  };
  let destinations = [Sr25519Keyring::Bob, Sr25519Keyring::Charlie].map(|key| key.to_account_id());
  let topic = [42; 32];
  let unit = polkadot_sdk::staging_xcm::VersionedAssets::from(
    polkadot_sdk::staging_xcm::latest::Assets::from((Location::parent(), 1u128)),
  );
  for preset in crate::genesis_config_presets::preset_names() {
    let mut ext = TestExternalities::new(preset_genesis_storage(&[], &preset));
    let (state, class, mut pair) = ext.execute_with(|| {
      let class = assert_preset_assets(&preset);
      let pair = parent_dmp::overclaim::prepare_claim_pair(class, &destinations, topic);
      (current_top_storage(), class, pair)
    });
    if repeat_blocked {
      pair[1] = pair[0].clone();
    }
    assert_eq!(pair[0] == pair[1], repeat_blocked);
    let mut receipts = BTreeSet::new();
    let mut retired = Vec::new();
    reoffer_pair(state, &pair, |header, prior, links| {
      let at = *header.number();
      if at == 1 {
        retired.clear();
      }
      // Only a previously queued body can retire in Initialization. The preceding
      // block's exact page is checked below, before any subsequent service.
      let before = retired.len();
      let mut order = Vec::new();
      for record in System::events() {
        let label = match record.event {
          RuntimeEvent::MessageQueue(
            ref receipt @ QueueEvent::Processed {
              origin: AggregateMessageOrigin::Parent,
              id,
              success,
              ..
            },
          ) => {
            assert_eq!(id.0, topic);
            // Only the pre-service FIFO and retirement count select a position.
            let position = retired.len();
            assert!(position < prior);
            assert_eq!(success, !repeat_blocked && position == 1);
            receipts.insert(receipt.encode());
            retired.push(links[position]);
            if success { "delivered" } else { "incomplete" }
          }
          RuntimeEvent::PolkadotXcm(XcmEvent::ProcessXcmError {
            origin,
            message_id,
            error: XcmError::FailedToTransactAsset(_),
          }) => {
            assert_eq!(origin, Location::parent());
            assert_eq!(message_id, topic);
            "refused"
          }
          RuntimeEvent::PolkadotXcm(XcmEvent::AssetsClaimed { origin, assets, .. }) => {
            assert_eq!(origin, Location::parent());
            assert_eq!(assets, unit);
            "claim"
          }
          RuntimeEvent::PolkadotXcm(XcmEvent::AssetsTrapped { origin, assets, .. }) => {
            assert_eq!(origin, Location::parent());
            assert_eq!(assets, unit);
            "restored"
          }
          RuntimeEvent::Assets(polkadot_sdk::pallet_assets::Event::Deposited {
            asset_id,
            who,
            amount,
          }) if asset_id == class && destinations.contains(&who) => {
            assert_eq!(who, destinations[1]);
            assert_eq!(amount, 1);
            "credit"
          }
          RuntimeEvent::MessageQueue(_) | RuntimeEvent::PolkadotXcm(_) => {
            panic!("unexpected queue or XCM event")
          }
          _ => continue,
        };
        assert_eq!(record.phase, Phase::Initialization);
        order.push(label);
      }
      let mut expected = Vec::new();
      for position in before..prior {
        if position == 0 || repeat_blocked {
          expected.extend(["claim", "refused", "restored", "incomplete"]);
        } else {
          expected.extend(["claim", "credit", "delivered"]);
        }
      }
      assert_eq!(order, expected);
      assert_eq!(retired, links[..prior]);
      if at == 3 && repeat_blocked {
        // Independent expected sequence from the original offer, not receipt IDs.
        let matches_offer = |assignment: &[H256]| {
          let mut chain = MessageQueueChain::default();
          assignment.len() == pair.len()
            && pair
              .iter()
              .zip(assignment)
              .all(|(body, link)| chain.extend_downward(body).head() == *link)
        };
        let [first, second] = retired[..] else {
          panic!("expected exactly two retirements")
        };
        assert!(matches_offer(&retired));
        assert!(!matches_offer(&[first, first]));
        assert!(!matches_offer(&[second, second]));
        assert!(!matches_offer(&[second, first]));
      }
      let queued = pair[prior..links.len()]
        .iter()
        .map(|m| m.msg.as_slice())
        .collect::<Vec<_>>();
      parent_dmp::assert_pending(u32::from(prior == 1), &queued);
      // The cut arm drains page zero before the second body enters page one.
      let origin = AggregateMessageOrigin::Parent;
      if prior > 0 {
        assert!(!polkadot_sdk::pallet_message_queue::Pages::<Runtime>::contains_key(&origin, 0));
      }
      if at == 3 {
        assert!(!polkadot_sdk::pallet_message_queue::Pages::<Runtime>::contains_key(&origin, 1));
      }
      assert_eq!(Assets::balance(class, &destinations[0]), 0);
      let delivered = u128::from(!repeat_blocked && prior == 2);
      assert_eq!(Assets::balance(class, &destinations[1]), delivered);
      assert_eq!(Assets::total_issuance(class), 1);
      assert_parent_backing(class, 1 - delivered);
    });
    // Compare complete Processed payloads across both schedules, including charged Weight.
    assert_eq!(receipts.len(), if repeat_blocked { 1 } else { 2 });
  }
}

fn reoffer_pair(
  genesis: Storage,
  pair: &[InboundDownwardMessage],
  mut inspect: impl FnMut(&Header, usize, &[H256]),
) {
  use parachain_system::{
    LastDmqMqcHead, LastProcessedDownwardMessage, ProcessedDownwardMessages,
    RelevantMessagingState, UnincludedSegment,
  };

  let mut relay = MessageQueueChain::default();
  let first = relay.extend_downward(&pair[0]).head();
  let end = relay.extend_downward(&pair[1]).head();
  assert_ne!(first, end);

  let ancestor = parent_header_for(genesis.clone(), &[], 0);
  for schedule in [[2usize, 0, 0], [1, 1, 0]] {
    let mut state = genesis.clone();
    let mut parent = ancestor.clone();
    let mut links = Vec::new();
    for (index, keep) in schedule.into_iter().enumerate() {
      let at = index as u32 + 1;
      // Genesis remains included. Re-offer both bodies, not a manually sliced tail.
      let mut data = context(&ancestor, at, pair.to_vec(), None, end);
      let mut input = data
        .get_data::<ParachainInherentData>(&INHERENT_IDENTIFIER)
        .unwrap()
        .unwrap();
      input.validation_data.parent_head = HeadData(parent.encode());
      data.replace_data(INHERENT_IDENTIFIER, &input);
      let build = || author_with_seal(state, &parent, at, data);
      let cut = at == 1 && keep == 1;
      let (block, sealed) = if cut {
        let (shortened, _) = with_single_head(build);
        // Re-import the cut with the ordinary authoring rule restored.
        assert!(!SingleHead::get());
        let (sealed, mut stock) = replay_and_regenerate(&shortened);
        assert_eq!(inbound(&mut stock).downward_messages, split(pair, 2));
        (shortened, sealed)
      } else {
        build()
      };
      assert_parent_link(&parent, &block.pre_state, &sealed, &block.block);
      let mut xt = block.block.extrinsics[0].clone();
      let actual = &inbound(&mut xt).downward_messages;
      assert_eq!(*actual, split(&pair[links.len()..], keep));
      let (full, hashes) = actual.messages();
      let mut chain =
        TestExternalities::new(block.pre_state).execute_with(LastDmqMqcHead::<Runtime>::get);
      let prior = links.len();
      for message in full {
        links.push(chain.extend_downward(message).head());
      }
      let prefix = chain.head();
      for hash in hashes {
        chain.extend_with_hashed_msg(hash);
      }
      assert_eq!(chain.head(), end);
      state = block.post_state;
      parent = sealed;
      TestExternalities::new(state.clone()).execute_with(|| {
        assert_eq!(UnincludedSegment::<Runtime>::get().len(), index + 1);
        let snapshot = RelevantMessagingState::<Runtime>::get().unwrap();
        assert_eq!(snapshot.dmq_mqc_head, end);
        assert_eq!(LastDmqMqcHead::<Runtime>::get().head(), prefix);
        let cursor = LastProcessedDownwardMessage::<Runtime>::get().unwrap();
        assert_eq!((cursor.sent_at, cursor.reverse_idx), (1, u32::from(cut)));
        assert_eq!(ProcessedDownwardMessages::<Runtime>::get(), keep as u32);

        inspect(&parent, prior, &links);
      });
    }
    assert_eq!(links, [first, end]);
  }
}

#[test]
fn identical_notices_only_admit_the_current_mqc_link() {
  let genesis = reference_genesis_storage(&[]);
  let parent = parent_header_for(genesis.clone(), &[], 0);
  let notice = InboundDownwardMessage {
    sent_at: 1,
    msg: VersionedXcm::from(Xcm::<()>(vec![HrmpChannelClosing {
      initiator: 2000,
      sender: 2000,
      recipient: 1000,
    }]))
    .encode(),
  };
  let mut chain = MessageQueueChain::default();
  let old = chain.extend_downward(&notice).head();
  let current = chain.extend_downward(&notice).head();
  assert_ne!(old, current);
  let closing = Some((1000, Some(current)));
  with_single_head(|| {
    let first = author(
      genesis,
      &parent,
      1,
      context(&parent, 1, vec![notice.clone(); 2], closing, current),
    );
    let second = author(
      first.post_state.clone(),
      &first.block.header,
      2,
      context(
        &first.block.header,
        2,
        vec![notice.clone()],
        closing,
        current,
      ),
    );
    for (state, head, ingested) in [
      (first.post_state, old, false),
      (second.post_state, current, true),
    ] {
      TestExternalities::new(state).execute_with(|| {
        assert_eq!(
          parachain_system::LastDmqMqcHead::<Runtime>::get().head(),
          head
        );
        assert_eq!(
          peers().as_slice(),
          &[Peer {
            recipient: 1000.into(),
            pending: Some(current),
            admitted: false,
            executed: false,
            ingested
          }]
        );
        let queue = crate::MessageQueue::footprint(AggregateMessageOrigin::Parent);
        assert_eq!(
          (queue.storage.count, queue.storage.size),
          if ingested {
            (1, notice.msg.len() as u64)
          } else {
            (0, 0)
          }
        );
      });
    }
  });
}

#[test]
fn strict_egress_requires_complete_indexed_closed_values() {
  let sender = crate::PARACHAIN_ID.into();
  let recipient = 1000.into();
  let key = wk::hrmp_channels(HrmpChannelId { sender, recipient });
  let prove = |index: Vec<u8>, value: Option<Vec<u8>>| {
    let mut relay = RelayStateSproofBuilder {
      para_id: sender,
      ..Default::default()
    };
    relay
      .additional_key_values
      .push((wk::hrmp_egress_channel_index(sender), index));
    if let Some(bytes) = value {
      relay.additional_key_values.push((key.clone(), bytes));
    }
    let (root, proof) = relay.into_state_root_and_proof();
    RelayChainStateProof::new(sender, root, proof).unwrap()
  };
  let index = vec![recipient].encode();
  let head = H256::repeat_byte(3);
  let mut valid = Vec::new();
  for mqc_head in [None, Some(H256::repeat_byte(9))] {
    let channel = AbridgedHrmpChannel {
      max_capacity: 8,
      max_message_size: 4096,
      max_total_size: 4096,
      mqc_head,
      ..Default::default()
    };
    let stock = (channel.clone(), 0u128, 0u128).encode();
    let mut malformed = vec![channel.encode(), stock.clone(), [stock, vec![2]].concat()];
    for pending in [None, Some(head)] {
      let full = (channel.clone(), 0u128, 0u128, pending).encode();
      let proof = prove(index.clone(), Some(full.clone()));
      assert_eq!(
        read_peers(sender, &proof).unwrap().as_slice(),
        &[Peer {
          recipient,
          pending,
          admitted: false,
          executed: false,
          ingested: false
        }]
      );
      valid.push(full.clone());
      malformed.push(full[..full.len() - 1].to_vec());
      malformed.push([full, vec![0]].concat());
    }
    for raw in malformed {
      let proof = prove(index.clone(), Some(raw));
      // The SDK's prefix is intentionally decodable in every control.
      assert_eq!(
        proof.read_entry::<AbridgedHrmpChannel>(&key, None).unwrap(),
        channel
      );
      assert_eq!(
        read_peers(sender, &proof).unwrap_err(),
        "invalid indexed channel"
      );
    }
  }
  assert_eq!(
    valid.iter().map(Vec::len).collect::<Vec<_>>(),
    [54, 86, 86, 118]
  );
  assert_eq!(
    read_peers(sender, &prove(index.clone(), None)).unwrap_err(),
    "invalid indexed channel"
  );
  let value = Some(valid[1].clone());
  assert!(
    read_peers(sender, &prove(vec![0], value.clone()))
      .unwrap()
      .is_empty()
  );
  for (bad, expected) in [
    ([index, vec![0]].concat(), "invalid egress index"),
    (vec![1000u32, 1000].encode(), "invalid closed peers"),
    (vec![1001u32, 1000].encode(), "invalid closed peers"),
    (vec![1004u32].encode(), "invalid closed peers"),
    (
      (1000u32..=1004).collect::<Vec<_>>().encode(),
      "invalid egress index",
    ),
  ] {
    assert_eq!(
      read_peers(sender, &prove(bad, value.clone())).unwrap_err(),
      expected
    );
  }

  let mut relay = RelayStateSproofBuilder {
    para_id: sender,
    ..Default::default()
  };
  for (id, bytes) in (1000u32..=1003).zip(valid) {
    let recipient = id.into();
    relay.upsert_outbound_channel(recipient);
    relay.additional_key_values.push((
      wk::hrmp_channels(HrmpChannelId { sender, recipient }),
      bytes,
    ));
  }
  let (root, proof) = relay.into_state_root_and_proof();
  let proof = RelayChainStateProof::new(sender, root, proof).unwrap();
  let rows = read_peers(sender, &proof).unwrap();
  assert_eq!(rows.len(), 4);
  for (i, row) in rows.iter().enumerate() {
    assert_eq!(u32::from(row.recipient), 1000 + i as u32);
    assert_eq!(row.pending, (i % 2 == 1).then_some(head));
    assert!(!row.ingested);
  }
}

#[test]
fn single_head_preserves_existing_hash_suffix_and_full_boundary() {
  let mut msgs = vec![InboundDownwardMessage {
    sent_at: 1,
    msg: vec![3; 12_283],
  }];
  msgs.extend((1..33).map(|i| InboundDownwardMessage {
    sent_at: 1,
    msg: vec![i],
  }));
  let genesis = reference_genesis_storage(&[]);
  let parent = parent_header_for(genesis.clone(), &[], 0);
  TestExternalities::new(genesis).execute_with(|| {
    with_single_head(|| {
      let mut raw = inherent_data_for(&parent, 1).create_extrinsics();
      let data = inbound(&mut raw[0]);
      assert!(admits(data));
      for keep in [1, 2, 17, 33] {
        data.downward_messages = split(&msgs, keep);
        prepare(data);
        assert!(admits(data));
        assert_eq!(data.downward_messages, split(&msgs, 1));
      }
    })
  });
}
