//! Cross-process witness link: relay close notice -> sender collation UMP -> signed relay inclusion.
use super::*;
use codec::DecodeAll;
use frame_support::{traits::QueueFootprintQuery, StorageHasher, Twox64Concat};
use polkadot_primitives::{
  AvailabilityBitfield, BackedCandidate, CandidateCommitments, CandidateDescriptorV2,
  CommittedCandidateReceiptV2, CompactStatement, CoreIndex, GroupIndex, InherentData,
  OccupiedCoreAssumption, OutboundHrmpMessage, PersistedValidationData, SigningContext,
  UncheckedSignedAvailabilityBitfield, ValidatorIndex, ValidatorPair, ValidityAttestation,
};
use polkadot_runtime_parachains::{
  configuration,
  inclusion::{self, AggregateMessageOrigin, UmpQueueId},
  paras, scheduler, shared,
};
use rococo_runtime::{Header, MessageQueue, ParaInherent, RuntimeEvent};
use sp_runtime::{
  app_crypto::Pair,
  traits::{BlakeTwo256, Hash as _, Header as _},
};
use xcm::{latest::Xcm, VersionedXcm};

fn ordinary(topic: u8) -> Vec<u8> {
  VersionedXcm::from(Xcm::<()>(vec![xcm::latest::prelude::SetTopic([topic; 32])])).encode()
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

fn build_link_ext() -> sp_io::TestExternalities {
  build_link_ext_for(ParaId::from(2000), ParaId::from(1000), &[])
}

fn build_link_ext_for(
  sender: ParaId,
  recipient: ParaId,
  extras: &[ParaId],
) -> sp_io::TestExternalities {
  fn merge_json(base: &mut serde_json::Value, patch: serde_json::Value) {
    match (base, patch) {
      (serde_json::Value::Object(b), serde_json::Value::Object(p)) => {
        for (k, v) in p {
          merge_json(b.entry(k).or_insert(serde_json::Value::Null), v);
        }
      }
      (b, p) => *b = p,
    }
  }
  let mut base: serde_json::Value = serde_json::from_slice(
    &<Runtime as GenesisBuilder<rococo_runtime::Block>>::get_preset(&None).unwrap(),
  )
  .unwrap();
  let patch: serde_json::Value = serde_json::from_slice(
    &<Runtime as GenesisBuilder<rococo_runtime::Block>>::get_preset(&Some(PresetId::from(
      "local_testnet",
    )))
    .unwrap(),
  )
  .unwrap();
  merge_json(&mut base, patch);
  if let Some(cfg) = base
    .get_mut("configuration")
    .and_then(|c| c.get_mut("config"))
  {
    cfg["max_head_data_size"] = serde_json::json!(512);
    cfg["hrmp_max_parachain_inbound_channels"] = serde_json::json!(4);
    cfg["hrmp_max_parachain_outbound_channels"] = serde_json::json!(4);
    cfg["hrmp_channel_max_capacity"] = serde_json::json!(8);
    cfg["hrmp_channel_max_total_size"] = serde_json::json!(4096);
    cfg["hrmp_channel_max_message_size"] = serde_json::json!(4096);
  }
  let full_json = serde_json::to_vec(&base).unwrap();
  let mut ext =
    sp_io::TestExternalities::new_with_code_and_state(&[], Default::default(), StateVersion::V1);
  ext.execute_with(|| {
    <Runtime as GenesisBuilder<rococo_runtime::Block>>::build_state(full_json).unwrap();
    System::set_block_number(1);
    let mut ids = vec![u32::from(recipient), u32::from(sender)];
    for &extra in extras {
      ids.push(u32::from(extra));
    }
    let entries: Vec<_> = ids
      .iter()
      .map(|&id| {
        (
          ParaId::from(id),
          polkadot_runtime_parachains::paras::ParaGenesisArgs {
            genesis_head: HeadData(vec![id as u8; 32]),
            validation_code: ValidationCode(vec![0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00]),
            para_kind: polkadot_runtime_parachains::paras::ParaKind::Parachain,
          },
        )
      })
      .collect();
    polkadot_runtime_parachains::paras::GenesisConfig::<Runtime> {
      paras: entries,
      ..Default::default()
    }
    .build();
    let ensure_channel = |to: ParaId| {
      let ch = HrmpChannelId { sender, recipient: to };
      hrmp::HrmpChannels::<Runtime>::insert(
        &ch,
        hrmp::HrmpChannel {
          max_capacity: 8,
          max_total_size: 4096,
          max_message_size: 4096,
          msg_count: 0,
          total_size: 0,
          mqc_head: None,
          sender_deposit: 0,
          recipient_deposit: 0,
          pending_close_dmq_head: None,
        },
      );
      hrmp::HrmpEgressChannelsIndex::<Runtime>::mutate(sender, |v| {
        v.push(to);
        v.sort();
      });
      hrmp::HrmpIngressChannelsIndex::<Runtime>::mutate(to, |v| {
        v.push(sender);
        v.sort();
      });
    };
    ensure_channel(recipient);
    for &extra in extras {
      ensure_channel(extra);
    }
    sp_io::storage::set(&wk::dmq_mqc_head(sender), &Hash::default().encode());
  });
  ext
}

fn close_link_channel(sender: ParaId, recipient: ParaId) -> Hash {
  let ch = HrmpChannelId { sender, recipient };
  assert_ok!(Hrmp::hrmp_close_channel(
    polkadot_runtime_parachains::Origin::Parachain(ch.recipient).into(),
    ch.clone()
  ));
  read_dmq_head(ch.sender)
}

#[test]
fn relay_link_close_witness() {
  let out = std::env::var_os("DEOS_RELAY_LINK_IN").expect("relay witness output path");
  build_link_ext().execute_with(|| {
    let ch = HrmpChannelId {
      sender: 2000.into(),
      recipient: 1000.into(),
    };
    let prior = read_dmq_head(ch.sender);
    let final_head = close_link_channel(ch.sender, ch.recipient);
    let msgs = Dmp::dmq_contents_do_not_call_in_consensus(ch.sender);
    assert_eq!(
      msgs.len(),
      1,
      "link setup must queue only the closing notice"
    );
    let notice = &msgs[0];
    let versioned = <VersionedXcm<()> as Decode>::decode(&mut &notice.msg[..]).unwrap();
    let Xcm(instructions) = Xcm::<()>::try_from(versioned).unwrap();
    assert!(matches!(
      instructions.as_slice(),
      [xcm::latest::Instruction::HrmpChannelClosing {
        initiator: 1000,
        sender: 2000,
        recipient: 1000,
      }]
    ));
    std::fs::write(
      out,
      (prior, notice.sent_at, notice.msg.clone(), final_head).encode(),
    )
    .expect("write relay witness");
  });
}

#[test]
fn sender_emitted_ack_is_included() {
  let input = std::env::var_os("DEOS_RELAY_LINK_OUT").expect("sender output path");
  let raw = std::fs::read(input).expect("read sender output");
  let emitted = Vec::<Vec<u8>>::decode(&mut &raw[..]).expect("decode sender output");
  assert_eq!(emitted.len(), 1, "sender emitted one upward message");
  build_link_ext().execute_with(|| {
    let ch = HrmpChannelId {
      sender: 2000.into(),
      recipient: 1000.into(),
    };
    let bound = close_link_channel(ch.sender, ch.recipient);
    let ack = &emitted[0];
    assert_eq!(ack.len(), 44);
    assert_eq!(&ack[..8], b"DEOSHACK");
    assert_eq!(&ack[8..12], &1000u32.to_le_bytes());
    assert_eq!(&ack[12..], bound.as_bytes());
    let dmq = || Dmp::dmq_contents_do_not_call_in_consensus(ch.sender);
    let processed = dmq().len();
    assert_eq!(processed, 1);
    let pages = dmq();
    let mqc = read_dmq_head(ch.sender);
    let cfg = configuration::ActiveConfig::<Runtime>::get();
    assert_eq!(cfg.max_upward_message_num_per_candidate, 5);
    let outputs = CandidateCommitments {
      upward_messages: emitted.try_into().unwrap(),
      processed_downward_messages: processed as u32,
      hrmp_watermark: 1,
      head_data: HeadData(vec![9, 8, 7]),
      ..Default::default()
    };
    let eligible = |candidate: &CandidateCommitments| {
      let reply = rococo_runtime::api::dispatch(
        "ParachainHost_check_validation_outputs",
        &(ch.sender, candidate).encode(),
      )
      .unwrap();
      bool::decode_all(&mut &reply[..]).unwrap()
    };
    let mut limit = outputs.clone();
    for i in 1..=4 {
      limit.upward_messages.try_push(ordinary(i)).unwrap();
    }
    assert!(eligible(&limit));
    limit.upward_messages.try_push(ordinary(5)).unwrap();
    assert!(!eligible(&limit));
    assert!(eligible(&outputs));
    let state = |included: bool| {
      assert_eq!(
        hrmp::HrmpCloseDrainState::<Runtime>::get(&ch),
        Some((bound, included))
      );
      assert_eq!(
        hrmp::HrmpChannels::<Runtime>::get(&ch)
          .unwrap()
          .pending_close_dmq_head,
        Some(bound)
      );
      assert!(hrmp::HrmpCloseChannelRequests::<Runtime>::contains_key(&ch));
      assert_eq!(read_dmq_head(ch.sender), mqc);
      assert_eq!(dmq(), pages[if included { processed } else { 0 }..]);
      check_queue(ch.sender, &[]);
      check_queue(ch.recipient, &[]);
    };
    state(false);
    include(ch.sender, CoreIndex(1), outputs, 0, state);
    assert!(hrmp::HrmpChannelContents::<Runtime>::get(&ch).is_empty());
    advance_session();
    assert!(!hrmp::HrmpChannels::<Runtime>::contains_key(&ch));
    assert!(!hrmp::HrmpCloseChannelRequests::<Runtime>::contains_key(
      &ch
    ));
    assert_eq!(hrmp::HrmpCloseDrainState::<Runtime>::get(&ch), None);
    check_queue(ch.sender, &[]);
  });
}

#[test]
fn response_link_close_witness() {
  let out = std::env::var_os("DEOS_RELAY_RESPONSE_LINK_IN")
    .expect("relay response witness output path");
  let sender = ParaId::from(1000);
  let recipient = ParaId::from(2000);
  build_link_ext_for(sender, recipient, &[]).execute_with(|| {
    let ch = HrmpChannelId { sender, recipient };
    let prior = read_dmq_head(ch.sender);
    let final_head = close_link_channel(ch.sender, ch.recipient);
    let msgs = Dmp::dmq_contents_do_not_call_in_consensus(ch.sender);
    assert_eq!(
      msgs.len(),
      1,
      "link setup must queue only the closing notice"
    );
    let notice = &msgs[0];
    let versioned = <VersionedXcm<()> as Decode>::decode(&mut &notice.msg[..]).unwrap();
    let Xcm(instructions) = Xcm::<()>::try_from(versioned).unwrap();
    assert!(matches!(
      instructions.as_slice(),
      [xcm::latest::Instruction::HrmpChannelClosing {
        initiator: 2000,
        sender: 1000,
        recipient: 2000,
      }]
    ));
    std::fs::write(
      out,
      (prior, notice.sent_at, notice.msg.clone(), final_head).encode(),
    )
    .expect("write relay response witness");
  });
}

#[test]
fn response_sender_emitted_ack_is_included() {
  let input = std::env::var_os("DEOS_RELAY_RESPONSE_LINK_OUT")
    .expect("sender response output path");
  let raw = std::fs::read(input).expect("read sender response output");
  let emitted = Vec::<Vec<u8>>::decode(&mut &raw[..]).expect("decode sender output");
  assert_eq!(emitted.len(), 1, "sender emitted one upward message");
  let sender = ParaId::from(1000);
  let recipient = ParaId::from(2000);
  build_link_ext_for(sender, recipient, &[]).execute_with(|| {
    let ch = HrmpChannelId { sender, recipient };
    let bound = close_link_channel(ch.sender, ch.recipient);
    let ack = &emitted[0];
    assert_eq!(ack.len(), 44);
    assert_eq!(&ack[..8], b"DEOSHACK");
    assert_eq!(&ack[8..12], &2000u32.to_le_bytes());
    assert_eq!(&ack[12..], bound.as_bytes());
    let dmq = || Dmp::dmq_contents_do_not_call_in_consensus(ch.sender);
    let processed = dmq().len();
    assert_eq!(processed, 1);
    let pages = dmq();
    let mqc = read_dmq_head(ch.sender);
    let outputs = CandidateCommitments {
      upward_messages: emitted.try_into().unwrap(),
      processed_downward_messages: processed as u32,
      hrmp_watermark: 1,
      head_data: HeadData(vec![9, 8, 7]),
      ..Default::default()
    };
    let eligible = |candidate: &CandidateCommitments| {
      let reply = rococo_runtime::api::dispatch(
        "ParachainHost_check_validation_outputs",
        &(ch.sender, candidate).encode(),
      )
      .unwrap();
      bool::decode_all(&mut &reply[..]).unwrap()
    };
    assert!(eligible(&outputs));
    let state = |included: bool| {
      assert_eq!(
        hrmp::HrmpCloseDrainState::<Runtime>::get(&ch),
        Some((bound, included))
      );
      assert_eq!(
        hrmp::HrmpChannels::<Runtime>::get(&ch)
          .unwrap()
          .pending_close_dmq_head,
        Some(bound)
      );
      assert!(hrmp::HrmpCloseChannelRequests::<Runtime>::contains_key(&ch));
      assert_eq!(read_dmq_head(ch.sender), mqc);
      assert_eq!(dmq(), pages[if included { processed } else { 0 }..]);
      check_queue(ch.sender, &[]);
      check_queue(ch.recipient, &[]);
    };
    state(false);
    include(ch.sender, CoreIndex(1), outputs, 0, state);
    assert!(hrmp::HrmpChannelContents::<Runtime>::get(&ch).is_empty());
    advance_session();
    assert!(!hrmp::HrmpChannels::<Runtime>::contains_key(&ch));
    assert!(!hrmp::HrmpCloseChannelRequests::<Runtime>::contains_key(
      &ch
    ));
    assert_eq!(hrmp::HrmpCloseDrainState::<Runtime>::get(&ch), None);
    check_queue(ch.sender, &[]);
  });
}

#[test]
fn sender_emitted_horizontal_suspend_is_delivered() {
  deliver_sender_horizontal_page(
    ParaId::from(2000),
    ParaId::from(1000),
    "DEOS_RELAY_LINK_OUT",
    "DEOS_RELAY_LINK_HORIZONTAL_OUT",
    [2, 0],
  );
}

#[test]
fn sender_emitted_horizontal_resume_is_delivered() {
  deliver_sender_horizontal_page(
    ParaId::from(2000),
    ParaId::from(1000),
    "DEOS_RELAY_LINK_OUT",
    "DEOS_RELAY_LINK_RESUME_OUT",
    [2, 1],
  );
}

#[test]
fn response_sender_emitted_horizontal_suspend_is_delivered() {
  deliver_sender_horizontal_page(
    ParaId::from(1000),
    ParaId::from(2000),
    "DEOS_RELAY_RESPONSE_LINK_OUT",
    "DEOS_RELAY_RESPONSE_LINK_HORIZONTAL_OUT",
    [2, 0],
  );
}

#[test]
fn response_sender_emitted_horizontal_resume_is_delivered() {
  deliver_sender_horizontal_page(
    ParaId::from(1000),
    ParaId::from(2000),
    "DEOS_RELAY_RESPONSE_LINK_OUT",
    "DEOS_RELAY_RESPONSE_LINK_RESUME_OUT",
    [2, 1],
  );
}

#[test]
fn sender_emitted_horizontal_multi_peer_is_delivered() {
  deliver_sender_horizontal_multi_peer(
    ParaId::from(2000),
    &[ParaId::from(1000), ParaId::from(1001)],
    ParaId::from(1002),
    "DEOS_RELAY_LINK_OUT",
    "DEOS_RELAY_LINK_MULTI_OUT",
  );
}

#[test]
fn response_sender_emitted_horizontal_multi_peer_is_delivered() {
  deliver_sender_horizontal_multi_peer(
    ParaId::from(1000),
    &[ParaId::from(2000), ParaId::from(2001)],
    ParaId::from(2002),
    "DEOS_RELAY_RESPONSE_LINK_OUT",
    "DEOS_RELAY_RESPONSE_LINK_MULTI_OUT",
  );
}

#[test]
fn response_sender_emitted_horizontal_four_peer_is_delivered() {
  deliver_sender_horizontal_multi_peer(
    ParaId::from(1000),
    &[
      ParaId::from(2000),
      ParaId::from(2001),
      ParaId::from(2002),
      ParaId::from(2003),
    ],
    ParaId::from(2004),
    "DEOS_RELAY_RESPONSE_LINK_OUT",
    "DEOS_RELAY_RESPONSE_LINK_FOUR_OUT",
  );
}

fn deliver_sender_horizontal_multi_peer(
  sender: ParaId,
  recipients: &[ParaId],
  missing_recipient: ParaId,
  ack_env: &str,
  multi_env: &str,
) {
  assert!(
    recipients.len() >= 2 && recipients.windows(2).all(|pair| pair[0] < pair[1]),
    "fanout requires a sorted closed recipient and open peer"
  );
  let recipient = recipients[0];
  let ack_path = std::env::var_os(ack_env).expect("sender output path");
  let ack_raw = std::fs::read(ack_path).expect("read sender output");
  let emitted = Vec::<Vec<u8>>::decode(&mut &ack_raw[..]).expect("decode sender output");
  assert_eq!(emitted.len(), 1, "sender emitted one upward message");
  let multi_path = std::env::var_os(multi_env).expect("sender multi-peer output path");
  let multi_raw = std::fs::read(multi_path).expect("read sender multi-peer output");
  let emitted_horizontal = Vec::<OutboundHrmpMessage<ParaId>>::decode(&mut &multi_raw[..])
    .expect("decode sender multi-peer output");
  assert_eq!(
    emitted_horizontal.len(),
    recipients.len(),
    "sender emitted one horizontal page per recipient"
  );
  for (index, message) in emitted_horizontal.iter().enumerate() {
    assert_eq!(message.recipient, recipients[index]);
    assert_eq!(message.data, vec![2, 0]);
  }
  build_link_ext_for(sender, recipient, &recipients[1..]).execute_with(|| {
    let channels: Vec<HrmpChannelId> = recipients
      .iter()
      .map(|&recipient| HrmpChannelId { sender, recipient })
      .collect();
    let closed = HrmpChannelId { sender, recipient };
    let bound = close_link_channel(closed.sender, closed.recipient);
    for channel in &channels[1..] {
      let open = hrmp::HrmpChannels::<Runtime>::get(channel).unwrap();
      assert_eq!(open.pending_close_dmq_head, None);
      assert_eq!((open.msg_count, open.total_size), (0, 0));
      assert!(!hrmp::HrmpCloseChannelRequests::<Runtime>::contains_key(channel));
      assert_eq!(hrmp::HrmpCloseDrainState::<Runtime>::get(channel), None);
    }
    let ack = &emitted[0];
    assert_eq!(ack.len(), 44);
    assert_eq!(&ack[..8], b"DEOSHACK");
    assert_eq!(&ack[8..12], &u32::from(recipient).to_le_bytes());
    assert_eq!(&ack[12..], bound.as_bytes());
    let dmq = || Dmp::dmq_contents_do_not_call_in_consensus(closed.sender);
    let processed = dmq().len();
    assert_eq!(processed, 1);
    let pages = dmq();
    let mqc = read_dmq_head(closed.sender);
    let outputs = CandidateCommitments {
      upward_messages: emitted.try_into().unwrap(),
      horizontal_messages: emitted_horizontal.clone().try_into().unwrap(),
      processed_downward_messages: processed as u32,
      hrmp_watermark: 1,
      head_data: HeadData(vec![9, 8, 7]),
      ..Default::default()
    };
    let eligible = |candidate: &CandidateCommitments| {
      let reply = rococo_runtime::api::dispatch(
        "ParachainHost_check_validation_outputs",
        &(closed.sender, candidate).encode(),
      )
      .unwrap();
      bool::decode_all(&mut &reply[..]).unwrap()
    };
    let mut oversized = outputs.clone();
    oversized.horizontal_messages = emitted_horizontal
      .iter()
      .enumerate()
      .map(|(index, message)| OutboundHrmpMessage {
        recipient: message.recipient,
        data: if index + 1 == recipients.len() {
          vec![0u8; 4097]
        } else {
          message.data.clone()
        },
      })
      .collect::<Vec<_>>()
      .try_into()
      .unwrap();
    assert!(!eligible(&oversized));
    let mut duplicate = outputs.clone();
    duplicate.horizontal_messages = emitted_horizontal
      .iter()
      .enumerate()
      .map(|(index, message)| {
        if index == 1 {
          emitted_horizontal[0].clone()
        } else {
          message.clone()
        }
      })
      .collect::<Vec<_>>()
      .try_into()
      .unwrap();
    assert!(!eligible(&duplicate));
    let mut unsorted = outputs.clone();
    let mut swapped = emitted_horizontal.clone();
    swapped.swap(0, 1);
    unsorted.horizontal_messages = swapped.try_into().unwrap();
    assert!(!eligible(&unsorted));
    let mut missing_channel = outputs.clone();
    missing_channel.horizontal_messages = emitted_horizontal
      .iter()
      .enumerate()
      .map(|(index, message)| {
        if index + 1 == recipients.len() {
          OutboundHrmpMessage {
            recipient: missing_recipient,
            data: message.data.clone(),
          }
        } else {
          message.clone()
        }
      })
      .collect::<Vec<_>>()
      .try_into()
      .unwrap();
    assert!(!eligible(&missing_channel));
    assert!(eligible(&outputs));
    let sent_at = std::cell::Cell::new(0u32);
    let expected_head = |data: &[u8], at: u32| {
      BlakeTwo256::hash_of(&(Hash::default(), at, BlakeTwo256::hash_of(&data.to_vec())))
    };
    let state = |included: bool| {
      assert_eq!(read_dmq_head(closed.sender), mqc);
      assert_eq!(dmq(), pages[if included { processed } else { 0 }..]);
      check_queue(closed.sender, &[]);
      for channel in &channels {
        check_queue(channel.recipient, &[]);
      }
      for (index, channel) in channels.iter().enumerate() {
        let message = &emitted_horizontal[index];
        let current = hrmp::HrmpChannels::<Runtime>::get(channel).unwrap();
        let contents = hrmp::HrmpChannelContents::<Runtime>::get(channel);
        let digests = hrmp::HrmpChannelDigests::<Runtime>::get(channel.recipient);
        let watermark = hrmp::HrmpWatermarks::<Runtime>::get(channel.recipient);
        if index == 0 {
          assert_eq!(current.pending_close_dmq_head, Some(bound));
          assert!(hrmp::HrmpCloseChannelRequests::<Runtime>::contains_key(channel));
          assert_eq!(
            hrmp::HrmpCloseDrainState::<Runtime>::get(channel),
            Some((bound, included))
          );
        } else {
          assert_eq!(current.pending_close_dmq_head, None);
          assert!(!hrmp::HrmpCloseChannelRequests::<Runtime>::contains_key(channel));
          assert_eq!(hrmp::HrmpCloseDrainState::<Runtime>::get(channel), None);
        }
        if included {
          assert_eq!(current.msg_count, 1);
          assert_eq!(current.total_size, message.data.len() as u32);
          assert_eq!(contents.len(), 1);
          assert_eq!(&contents[0].data, &message.data);
          let at = contents[0].sent_at;
          if sent_at.get() == 0 {
            sent_at.set(at);
          } else {
            assert_eq!(sent_at.get(), at);
          }
          assert_eq!(current.mqc_head, Some(expected_head(&message.data, at)));
          assert_eq!(digests, vec![(at, vec![channel.sender])]);
          assert_eq!(watermark, None);
        } else {
          assert_eq!(
            (current.msg_count, current.total_size, current.mqc_head),
            (0, 0, None)
          );
          assert!(contents.is_empty());
          assert!(digests.is_empty());
          assert_eq!(watermark, None);
        }
      }
    };
    include(closed.sender, CoreIndex(1), outputs, 0, state);
    let at = sent_at.get();
    assert!(at > 0);
    let expected_heads: Vec<_> = emitted_horizontal
      .iter()
      .map(|message| expected_head(&message.data, at))
      .collect();
    advance_session();
    assert_eq!(
      hrmp::HrmpCloseDrainState::<Runtime>::get(&closed),
      Some((bound, true))
    );
    for (index, channel) in channels.iter().enumerate() {
      let current =
        hrmp::HrmpChannels::<Runtime>::get(channel).expect("in-flight page keeps channel");
      assert_eq!(current.msg_count, 1);
      assert_eq!(current.total_size, emitted_horizontal[index].data.len() as u32);
      assert_eq!(current.mqc_head, Some(expected_heads[index]));
      assert_eq!(
        current.pending_close_dmq_head,
        if index == 0 { Some(bound) } else { None }
      );
      assert_eq!(
        hrmp::HrmpCloseDrainState::<Runtime>::get(channel),
        if index == 0 { Some((bound, true)) } else { None }
      );
      assert_eq!(
        hrmp::HrmpCloseChannelRequests::<Runtime>::contains_key(channel),
        index == 0
      );
    }
    let recipient_outputs = CandidateCommitments {
      hrmp_watermark: at,
      head_data: HeadData(vec![7, 6, 5]),
      ..Default::default()
    };
    include(
      recipient,
      CoreIndex(0),
      recipient_outputs.clone(),
      0,
      |included| {
        assert_eq!(
          hrmp::HrmpCloseDrainState::<Runtime>::get(&closed),
          Some((bound, true))
        );
        assert_eq!(
          hrmp::HrmpChannels::<Runtime>::get(&closed)
            .unwrap()
            .pending_close_dmq_head,
          Some(bound)
        );
        assert!(hrmp::HrmpCloseChannelRequests::<Runtime>::contains_key(&closed));
        for (index, channel) in channels.iter().enumerate() {
          let current = hrmp::HrmpChannels::<Runtime>::get(channel).unwrap();
          let contents = hrmp::HrmpChannelContents::<Runtime>::get(channel);
          let digests = hrmp::HrmpChannelDigests::<Runtime>::get(channel.recipient);
          let watermark = hrmp::HrmpWatermarks::<Runtime>::get(channel.recipient);
          assert_eq!(current.mqc_head, Some(expected_heads[index]));
          if index == 0 {
            if included {
              assert_eq!((current.msg_count, current.total_size), (0, 0));
              assert!(contents.is_empty());
              assert!(digests.is_empty());
              assert_eq!(watermark, Some(at));
            } else {
              assert_eq!(current.msg_count, 1);
              assert_eq!(
                current.total_size,
                emitted_horizontal[index].data.len() as u32
              );
              assert_eq!(contents.len(), 1);
              assert_eq!(&contents[0].data, &emitted_horizontal[index].data);
              assert_eq!(digests, vec![(at, vec![sender])]);
              assert_eq!(watermark, None);
            }
          } else {
            assert_eq!(current.msg_count, 1);
            assert_eq!(
              current.total_size,
              emitted_horizontal[index].data.len() as u32
            );
            assert_eq!(contents.len(), 1);
            assert_eq!(&contents[0].data, &emitted_horizontal[index].data);
            assert_eq!(digests, vec![(at, vec![sender])]);
            assert_eq!(watermark, None);
          }
        }
      },
    );
    advance_session();
    assert!(!hrmp::HrmpChannels::<Runtime>::contains_key(&closed));
    assert!(!hrmp::HrmpCloseChannelRequests::<Runtime>::contains_key(&closed));
    assert_eq!(hrmp::HrmpCloseDrainState::<Runtime>::get(&closed), None);
    assert!(hrmp::HrmpChannelContents::<Runtime>::get(&closed).is_empty());
    assert_eq!(
      hrmp::HrmpEgressChannelsIndex::<Runtime>::get(sender),
      recipients[1..].to_vec()
    );
    assert!(hrmp::HrmpIngressChannelsIndex::<Runtime>::get(recipient).is_empty());
    for (index, channel) in channels.iter().enumerate().skip(1) {
      assert_eq!(
        hrmp::HrmpIngressChannelsIndex::<Runtime>::get(channel.recipient),
        vec![sender]
      );
      let current = hrmp::HrmpChannels::<Runtime>::get(channel)
        .expect("open peer channel must remain");
      assert_eq!(current.pending_close_dmq_head, None);
      assert_eq!(current.msg_count, 1);
      assert_eq!(current.total_size, emitted_horizontal[index].data.len() as u32);
      assert_eq!(current.mqc_head, Some(expected_heads[index]));
      let contents = hrmp::HrmpChannelContents::<Runtime>::get(channel);
      assert_eq!(contents.len(), 1);
      assert_eq!(&contents[0].data, &emitted_horizontal[index].data);
      assert_eq!(
        hrmp::HrmpChannelDigests::<Runtime>::get(channel.recipient),
        vec![(at, vec![sender])]
      );
      assert_eq!(hrmp::HrmpWatermarks::<Runtime>::get(channel.recipient), None);
    }
    for target_index in 1..recipients.len() {
      let mut pruned = vec![false; recipients.len()];
      for flag in pruned.iter_mut().take(target_index).skip(1) {
        *flag = true;
      }
      let state = |included: bool| {
        assert!(!hrmp::HrmpChannels::<Runtime>::contains_key(&closed));
        assert!(!hrmp::HrmpCloseChannelRequests::<Runtime>::contains_key(&closed));
        assert_eq!(hrmp::HrmpCloseDrainState::<Runtime>::get(&closed), None);
        for (index, open_channel) in channels.iter().enumerate().skip(1) {
          let current = hrmp::HrmpChannels::<Runtime>::get(open_channel).unwrap();
          assert_eq!(current.pending_close_dmq_head, None);
          assert!(!hrmp::HrmpCloseChannelRequests::<Runtime>::contains_key(open_channel));
          assert_eq!(hrmp::HrmpCloseDrainState::<Runtime>::get(open_channel), None);
          assert_eq!(current.mqc_head, Some(expected_heads[index]));
          let contents = hrmp::HrmpChannelContents::<Runtime>::get(open_channel);
          let digests = hrmp::HrmpChannelDigests::<Runtime>::get(open_channel.recipient);
          let watermark = hrmp::HrmpWatermarks::<Runtime>::get(open_channel.recipient);
          if pruned[index] || (index == target_index && included) {
            assert_eq!((current.msg_count, current.total_size), (0, 0));
            assert!(contents.is_empty());
            assert!(digests.is_empty());
            assert_eq!(watermark, Some(at));
          } else {
            assert_eq!(current.msg_count, 1);
            assert_eq!(
              current.total_size,
              emitted_horizontal[index].data.len() as u32
            );
            assert_eq!(contents.len(), 1);
            assert_eq!(&contents[0].data, &emitted_horizontal[index].data);
            assert_eq!(digests, vec![(at, vec![sender])]);
            assert_eq!(watermark, None);
          }
        }
      };
      let core = CoreIndex((target_index + 1) as u32);
      include(
        recipients[target_index],
        core,
        recipient_outputs.clone(),
        0,
        state,
      );
      for (index, open_channel) in channels.iter().enumerate().skip(1) {
        let current = hrmp::HrmpChannels::<Runtime>::get(open_channel).unwrap();
        assert_eq!(current.mqc_head, Some(expected_heads[index]));
        let contents = hrmp::HrmpChannelContents::<Runtime>::get(open_channel);
        let digests = hrmp::HrmpChannelDigests::<Runtime>::get(open_channel.recipient);
        let watermark = hrmp::HrmpWatermarks::<Runtime>::get(open_channel.recipient);
        if index <= target_index {
          assert_eq!((current.msg_count, current.total_size), (0, 0));
          assert!(contents.is_empty());
          assert!(digests.is_empty());
          assert_eq!(watermark, Some(at));
        } else {
          assert_eq!(current.msg_count, 1);
          assert_eq!(
            current.total_size,
            emitted_horizontal[index].data.len() as u32
          );
          assert_eq!(contents.len(), 1);
          assert_eq!(&contents[0].data, &emitted_horizontal[index].data);
          assert_eq!(digests, vec![(at, vec![sender])]);
          assert_eq!(watermark, None);
        }
      }
      if target_index + 1 < recipients.len() {
        advance_session();
      }
    }
    assert_eq!(
      hrmp::HrmpEgressChannelsIndex::<Runtime>::get(sender),
      recipients[1..].to_vec()
    );
    assert!(hrmp::HrmpIngressChannelsIndex::<Runtime>::get(recipient).is_empty());
    for &open in &recipients[1..] {
      assert_eq!(
        hrmp::HrmpIngressChannelsIndex::<Runtime>::get(open),
        vec![sender]
      );
    }
  });
}

fn deliver_sender_horizontal_page(
  sender: ParaId,
  recipient: ParaId,
  ack_env: &str,
  horizontal_env: &str,
  expected_data: [u8; 2],
) {
  let ack_path = std::env::var_os(ack_env).expect("sender output path");
  let ack_raw = std::fs::read(ack_path).expect("read sender output");
  let emitted = Vec::<Vec<u8>>::decode(&mut &ack_raw[..]).expect("decode sender output");
  assert_eq!(emitted.len(), 1, "sender emitted one upward message");
  let horizontal_path = std::env::var_os(horizontal_env).expect("sender horizontal output path");
  let horizontal_raw = std::fs::read(horizontal_path).expect("read sender horizontal output");
  let emitted_horizontal = Vec::<OutboundHrmpMessage<ParaId>>::decode(&mut &horizontal_raw[..])
    .expect("decode sender horizontal output");
  assert_eq!(
    emitted_horizontal.len(),
    1,
    "sender emitted one horizontal page"
  );
  let horizontal = emitted_horizontal[0].clone();
  assert_eq!(horizontal.recipient, recipient);
  assert_eq!(horizontal.data, expected_data.to_vec());
  build_link_ext_for(sender, recipient, &[]).execute_with(|| {
    let ch = HrmpChannelId { sender, recipient };
    let bound = close_link_channel(ch.sender, ch.recipient);
    let ack = &emitted[0];
    assert_eq!(ack.len(), 44);
    assert_eq!(&ack[..8], b"DEOSHACK");
    assert_eq!(&ack[8..12], &u32::from(recipient).to_le_bytes());
    assert_eq!(&ack[12..], bound.as_bytes());
    let before = hrmp::HrmpChannels::<Runtime>::get(&ch).unwrap();
    assert_eq!(before.pending_close_dmq_head, Some(bound));
    assert_eq!(
      (before.msg_count, before.total_size, before.mqc_head),
      (0, 0, None)
    );
    assert!(hrmp::HrmpChannelContents::<Runtime>::get(&ch).is_empty());
    assert!(hrmp::HrmpChannelDigests::<Runtime>::get(ch.recipient).is_empty());
    assert_eq!(hrmp::HrmpWatermarks::<Runtime>::get(ch.recipient), None);
    let dmq = || Dmp::dmq_contents_do_not_call_in_consensus(ch.sender);
    let processed = dmq().len();
    assert_eq!(processed, 1);
    let pages = dmq();
    let mqc = read_dmq_head(ch.sender);
    let outputs = CandidateCommitments {
      upward_messages: emitted.try_into().unwrap(),
      horizontal_messages: emitted_horizontal.try_into().unwrap(),
      processed_downward_messages: processed as u32,
      hrmp_watermark: 1,
      head_data: HeadData(vec![9, 8, 7]),
      ..Default::default()
    };
    let eligible = |candidate: &CandidateCommitments| {
      let reply = rococo_runtime::api::dispatch(
        "ParachainHost_check_validation_outputs",
        &(ch.sender, candidate).encode(),
      )
      .unwrap();
      bool::decode_all(&mut &reply[..]).unwrap()
    };
    let mut oversized = outputs.clone();
    oversized.horizontal_messages = vec![OutboundHrmpMessage {
      recipient,
      data: vec![0u8; 4097],
    }]
    .try_into()
    .unwrap();
    assert!(!eligible(&oversized));
    let mut duplicate = outputs.clone();
    duplicate.horizontal_messages = vec![horizontal.clone(), horizontal.clone()]
      .try_into()
      .unwrap();
    assert!(!eligible(&duplicate));
    assert!(eligible(&outputs));
    let sent_at = std::cell::Cell::new(0u32);
    let state = |included: bool| {
      assert_eq!(
        hrmp::HrmpCloseDrainState::<Runtime>::get(&ch),
        Some((bound, included))
      );
      let channel = hrmp::HrmpChannels::<Runtime>::get(&ch).unwrap();
      assert_eq!(channel.pending_close_dmq_head, Some(bound));
      assert!(hrmp::HrmpCloseChannelRequests::<Runtime>::contains_key(&ch));
      assert_eq!(read_dmq_head(ch.sender), mqc);
      assert_eq!(dmq(), pages[if included { processed } else { 0 }..]);
      check_queue(ch.sender, &[]);
      check_queue(ch.recipient, &[]);
      let contents = hrmp::HrmpChannelContents::<Runtime>::get(&ch);
      let digests = hrmp::HrmpChannelDigests::<Runtime>::get(ch.recipient);
      let watermark = hrmp::HrmpWatermarks::<Runtime>::get(ch.recipient);
      if included {
        assert_eq!(channel.msg_count, 1);
        assert_eq!(channel.total_size, horizontal.data.len() as u32);
        assert_eq!(contents.len(), 1);
        assert_eq!(&contents[0].data, &horizontal.data);
        let at = contents[0].sent_at;
        if sent_at.get() == 0 {
          sent_at.set(at);
        } else {
          assert_eq!(sent_at.get(), at);
        }
        let expected_head =
          BlakeTwo256::hash_of(&(Hash::default(), at, BlakeTwo256::hash_of(&contents[0].data)));
        assert_eq!(channel.mqc_head, Some(expected_head));
        assert_eq!(digests, vec![(at, vec![ch.sender])]);
        assert_eq!(watermark, None);
      } else {
        assert_eq!(
          (channel.msg_count, channel.total_size, channel.mqc_head),
          (0, 0, None)
        );
        assert!(contents.is_empty());
        assert!(digests.is_empty());
        assert_eq!(watermark, None);
      }
    };
    include(ch.sender, CoreIndex(1), outputs, 0, state);
    let at = sent_at.get();
    assert!(at > 0);
    let expected_head =
      BlakeTwo256::hash_of(&(Hash::default(), at, BlakeTwo256::hash_of(&horizontal.data)));
    assert_eq!(
      hrmp::HrmpCloseDrainState::<Runtime>::get(&ch),
      Some((bound, true))
    );
    let contents = hrmp::HrmpChannelContents::<Runtime>::get(&ch);
    assert_eq!(contents.len(), 1);
    assert_eq!(&contents[0].data, &horizontal.data);
    assert_eq!(
      hrmp::HrmpChannelDigests::<Runtime>::get(ch.recipient),
      vec![(at, vec![ch.sender])]
    );
    advance_session();
    let channel = hrmp::HrmpChannels::<Runtime>::get(&ch).expect("in-flight page must defer close");
    assert_eq!(
      (channel.msg_count, channel.total_size, channel.mqc_head),
      (1, horizontal.data.len() as u32, Some(expected_head))
    );
    assert_eq!(channel.pending_close_dmq_head, Some(bound));
    assert_eq!(
      hrmp::HrmpCloseDrainState::<Runtime>::get(&ch),
      Some((bound, true))
    );
    assert!(hrmp::HrmpCloseChannelRequests::<Runtime>::contains_key(&ch));
    let contents = hrmp::HrmpChannelContents::<Runtime>::get(&ch);
    assert_eq!(contents.len(), 1);
    assert_eq!(&contents[0].data, &horizontal.data);
    assert_eq!(
      hrmp::HrmpChannelDigests::<Runtime>::get(ch.recipient),
      vec![(at, vec![ch.sender])]
    );
    let recipient_outputs = CandidateCommitments {
      hrmp_watermark: at,
      head_data: HeadData(vec![7, 6, 5]),
      ..Default::default()
    };
    include(
      ch.recipient,
      CoreIndex(0),
      recipient_outputs,
      0,
      |included| {
        let channel = hrmp::HrmpChannels::<Runtime>::get(&ch)
          .expect("channel survives until the session after recipient pruning");
        assert_eq!(channel.pending_close_dmq_head, Some(bound));
        assert_eq!(
          hrmp::HrmpCloseDrainState::<Runtime>::get(&ch),
          Some((bound, true))
        );
        assert!(hrmp::HrmpCloseChannelRequests::<Runtime>::contains_key(&ch));
        let contents = hrmp::HrmpChannelContents::<Runtime>::get(&ch);
        let digests = hrmp::HrmpChannelDigests::<Runtime>::get(ch.recipient);
        let watermark = hrmp::HrmpWatermarks::<Runtime>::get(ch.recipient);
        if included {
          assert_eq!((channel.msg_count, channel.total_size), (0, 0));
          assert_eq!(channel.mqc_head, Some(expected_head));
          assert!(contents.is_empty());
          assert!(digests.is_empty());
          assert_eq!(watermark, Some(at));
        } else {
          assert_eq!(
            (channel.msg_count, channel.total_size),
            (1, horizontal.data.len() as u32)
          );
          assert_eq!(channel.mqc_head, Some(expected_head));
          assert_eq!(contents.len(), 1);
          assert_eq!(&contents[0].data, &horizontal.data);
          assert_eq!(digests, vec![(at, vec![ch.sender])]);
          assert_eq!(watermark, None);
        }
      },
    );
    advance_session();
    assert!(!hrmp::HrmpChannels::<Runtime>::contains_key(&ch));
    assert!(!hrmp::HrmpCloseChannelRequests::<Runtime>::contains_key(
      &ch
    ));
    assert_eq!(hrmp::HrmpCloseDrainState::<Runtime>::get(&ch), None);
    assert!(hrmp::HrmpChannelContents::<Runtime>::get(&ch).is_empty());
    assert!(hrmp::HrmpIngressChannelsIndex::<Runtime>::get(ch.recipient).is_empty());
    assert!(hrmp::HrmpEgressChannelsIndex::<Runtime>::get(ch.sender).is_empty());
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
  let n_cores = configuration::ActiveConfig::<Runtime>::get()
    .scheduler_params
    .num_cores as usize;
  let validators: Vec<_> = (1u8..)
    .take(n_cores * 2)
    .map(|s| ValidatorPair::from_seed(&[s; 32]))
    .collect();
  shared::ActiveValidatorKeys::<Runtime>::put(
    validators
      .iter()
      .map(|k| k.public())
      .collect::<Vec<_>>(),
  );
  scheduler::ValidatorGroups::<Runtime>::put(
    (0..n_cores)
      .map(|group| {
        vec![
          ValidatorIndex((group * 2) as _),
          ValidatorIndex((group * 2 + 1) as _),
        ]
      })
      .collect::<Vec<_>>(),
  );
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
  let session_index = shared::CurrentSessionIndex::<Runtime>::get();
  let context = SigningContext {
    parent_hash: parent.hash(),
    session_index,
  };
  let receipt = CommittedCandidateReceiptV2 {
    descriptor: CandidateDescriptorV2::new(
      para,
      parent.hash(),
      core,
      session_index,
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
  let first = pvd.relay_parent_number + 1;
  System::reset_events();
  System::initialize(&first, &parent.hash(), &Default::default());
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
  let wrong = if group_start == 0 {
    &validators[2]
  } else {
    &validators[0]
  };
  frame_support::assert_noop!(
    ParaInherent::enter(RuntimeOrigin::none(), submission(wrong)),
    inclusion::Error::<Runtime>::InvalidBacking
  );
  state(false);
  assert!(pending().is_empty());
  assert_ok!(ParaInherent::enter(
    RuntimeOrigin::none(),
    submission(&validators[group_start + 1])
  ));
  ParaInherent::on_finalize(first);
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
      session_index: shared::CurrentSessionIndex::<Runtime>::get(),
    };
    System::reset_events();
    System::initialize(&(at + 1), &context.parent_hash, &Default::default());
    let bitfields = voters
      .iter()
      .map(|&i| {
        let field = AvailabilityBitfield(
          (0..n_cores)
            .map(|core_index| core.0 as usize == core_index)
            .collect(),
        );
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
  let remaining: Vec<u32> = (2..validators.len() as u32).collect();
  enter(&remaining);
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
