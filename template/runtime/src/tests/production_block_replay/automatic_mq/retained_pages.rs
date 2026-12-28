//! Retained outbound XCMP pages gate post-take acknowledgment admission.
use super::*;
use crate::configs::close_binding::{
  CloseBinding, DeferHead, DeliveryProbeAccount, DeliveryProbeBalance, ExecuteNotices, GuardSends,
  RefuseDelivery, TrialDrain,
};
use polkadot_sdk::{
  cumulus_primitives_core::{InboundHrmpMessage, XcmpMessageFormat, relay_chain::HrmpChannelId},
  pallet_message_queue::Event as MqEvent,
  staging_xcm_builder::ParentIsPreset,
  staging_xcm_executor::traits::ConvertLocation,
};

fn with_drain(f: impl FnOnce()) {
  struct Reset;
  impl Drop for Reset {
    fn drop(&mut self) {
      DeferHead::reset();
      ExecuteNotices::reset();
      TrialDrain::reset();
      GuardSends::reset();
      RefuseDelivery::reset();
      DeliveryProbeAccount::reset();
      DeliveryProbeBalance::reset();
    }
  }
  assert!(!GuardSends::get());
  assert!(!RefuseDelivery::get());
  assert!(DeliveryProbeAccount::get().is_none() && DeliveryProbeBalance::get().is_none());
  assert!(!ExecuteNotices::get() && DeferHead::get().is_none() && !TrialDrain::get());
  let _reset = Reset;
  ExecuteNotices::set(true);
  TrialDrain::set(true);
  with_single_head(f);
}

fn assert_rows(pending: Option<H256>, ingested: bool, executed: bool, admitted: bool) {
  assert_eq!(
    peers().as_slice(),
    &[Peer {
      recipient: 1000.into(),
      pending,
      ingested,
      executed,
      admitted,
    }]
  );
}

fn assert_service_notice(msg: &InboundDownwardMessage, processed: bool, queued: u64) {
  assert_service_result(msg, processed.then_some(true), queued);
}

fn assert_service_result(msg: &InboundDownwardMessage, expected: Option<bool>, queued: u64) {
  let mut outcomes = Vec::new();
  for record in System::events() {
    if let RuntimeEvent::MessageQueue(event) = record.event {
      match event {
        MqEvent::Processed {
          origin: AggregateMessageOrigin::Parent,
          id,
          success,
          ..
        } => {
          outcomes.push((id.0, success));
        }
        MqEvent::ProcessingFailed { .. } | MqEvent::OverweightEnqueued { .. } => {
          panic!("unexpected MQ rejection")
        }
        _ => {}
      }
    }
  }
  assert_eq!(
    outcomes,
    if let Some(success) = expected {
      vec![(polkadot_sdk::sp_io::hashing::blake2_256(&msg.msg), success)]
    } else {
      vec![]
    }
  );
  let fp = crate::MessageQueue::footprint(AggregateMessageOrigin::Parent);
  assert_eq!(
    (fp.storage.count, fp.storage.size),
    (queued, queued * (32 + msg.msg.len() as u64))
  );
}

fn context_queued(
  parent: &Header,
  at: u32,
  messages: Vec<InboundDownwardMessage>,
  egress: Option<(u32, Option<H256>)>,
  final_head: H256,
  usage: (u32, u32),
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
    relay_dispatch_queue_remaining_capacity: Some((8, 1024 * 1024)),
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
    channel.msg_count = usage.0;
    channel.total_size = usage.1;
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

fn queued_page() -> Option<Vec<u8>> {
  let prefix =
    polkadot_sdk::frame_support::storage::storage_prefix(b"XcmpQueue", b"OutboundXcmpMessages");
  let recipient = ParaId::from(1000u32);
  let page_idx = 0u16;
  let r_enc = recipient.encode();
  let i_enc = page_idx.encode();
  let mut key = Vec::with_capacity(prefix.len() + 16 + r_enc.len() + 8 + i_enc.len());
  key.extend_from_slice(&prefix);
  key.extend_from_slice(&polkadot_sdk::sp_io::hashing::blake2_128(&r_enc));
  key.extend_from_slice(&r_enc);
  key.extend_from_slice(&polkadot_sdk::sp_io::hashing::twox_64(&i_enc));
  key.extend_from_slice(&i_enc);
  let raw = polkadot_sdk::sp_io::storage::get(&key)?;
  <Vec<u8> as codec::Decode>::decode(&mut &raw[..]).ok()
}

fn assert_page(page: &[u8], expected_query: u64) {
  let mut input = page;
  let format = <XcmpMessageFormat as codec::Decode>::decode(&mut input).unwrap();
  assert_eq!(format, XcmpMessageFormat::ConcatenatedVersionedXcm);
  let versioned = <VersionedXcm<()> as codec::Decode>::decode(&mut input).unwrap();
  assert!(input.is_empty());
  let Xcm(instructions) = Xcm::<()>::try_from(versioned).unwrap();
  assert_eq!(instructions.len(), 2, "{instructions:?}");
  assert!(matches!(
    instructions[0],
    QueryResponse {
      query_id,
      response: Response::ExecutionResult(None),
      ..
    } if query_id == expected_query
  ));
  assert!(matches!(instructions[1], SetTopic(_)));
}

fn author_funding(
  state: Storage,
  parent: &Header,
  at: u32,
  data: InherentData,
  nonce: crate::Nonce,
  call: &RuntimeCall,
) -> AuthoredBlock {
  let signer = polkadot_sdk::sp_keyring::Sr25519Keyring::Alice.pair();
  let signed = [(&signer, nonce, call)];
  let authored = author_complete_block_after_with_context(
    state,
    &[],
    parent,
    at,
    UserDemand::ActorOnly,
    &signer,
    nonce,
    &BTreeMap::new(),
    &signed,
    data,
  );
  assert_complete_block_replays_with_aura(&authored);
  TestExternalities::new(authored.pre_state.clone()).execute_with(|| {
    assert!(
      <Runtime as BlockBuilder<Block>>::check_inherents(
        authored.block.clone().into(),
        authored.inherent_data.clone()
      )
      .ok()
    );
    let generated =
      <Runtime as BlockBuilder<Block>>::inherent_extrinsics(authored.inherent_data.clone());
    assert_eq!(generated[0].encode(), authored.block.extrinsics[0].encode());
  });
  authored
}

#[test]
fn retained_outbound_pages_delay_ack_until_local_channel_drains() {
  for guarded in [false, true] {
    replay_retained_pages(guarded);
  }
}

fn replay_retained_pages(guarded: bool) {
  with_drain(|| {
    GuardSends::set(guarded);
    let genesis = reference_genesis_storage(&[]);
    let initial_parent = parent_header_for(genesis.clone(), &[], 0);
    let notice = InboundDownwardMessage {
      sent_at: 2,
      msg: VersionedXcm::from(Xcm::<()>(vec![HrmpChannelClosing {
        initiator: 1000,
        sender: 2000,
        recipient: 1000,
      }]))
      .encode(),
    };
    let report = |sent_at, query_id| InboundDownwardMessage {
      sent_at,
      msg: VersionedXcm::from(Xcm::<()>(vec![
        UnpaidExecution {
          weight_limit: Unlimited,
          check_origin: Some(Location::parent()),
        },
        SetFeesMode { jit_withdraw: true },
        ReportError(QueryResponseInfo {
          destination: Location::new(1, [Parachain(1000)]),
          query_id,
          max_weight: Weight::zero(),
        }),
      ]))
      .encode(),
    };
    let request = report(1, 42);
    let fresh = report(8, 43);
    let mut chain = MessageQueueChain::default();
    let start = chain.extend_downward(&request).head();
    let head = chain.extend_downward(&notice).head();
    let fresh_head = chain.extend_downward(&fresh).head();
    let sovereign =
      ParentIsPreset::<crate::AccountId>::convert_location(&Location::parent()).unwrap();
    let funding = RuntimeCall::Balances(polkadot_sdk::pallet_balances::Call::transfer_keep_alive {
      dest: sovereign.clone().into(),
      value: 10 * crate::UNIT,
    });
    for usage in [(8u32, 0u32), (0, 4096)] {
      let funded = author_funding(
        genesis.clone(),
        &initial_parent,
        1,
        context_queued(
          &initial_parent,
          1,
          vec![request.clone()],
          Some((1000, None)),
          start,
          usage,
        ),
        0,
        &funding,
      );
      TestExternalities::new(funded.post_state.clone()).execute_with(|| {
        assert_service_notice(&request, false, 1);
        assert!(queued_page().is_none());
      });
      let one = author(
        funded.post_state.clone(),
        &funded.block.header,
        2,
        context_queued(
          &funded.block.header,
          2,
          vec![],
          Some((1000, None)),
          start,
          usage,
        ),
      );
      let page = TestExternalities::new(one.post_state.clone()).execute_with(|| {
        let page = queued_page().expect("DMP response is buffered");
        assert_page(&page, 42);
        assert_rows(None, false, false, false);
        assert_service_notice(&request, true, 0);
        assert!(Balances::free_balance(&sovereign) < 10 * crate::UNIT);
        let info = crate::ParachainSystem::collect_collation_info(&one.block.header);
        assert!(info.horizontal_messages.is_empty());
        assert!(info.upward_messages.is_empty());
        assert!(parachain_system::PendingUpwardMessages::<Runtime>::get().is_empty());
        assert_eq!(
          parachain_system::LastDmqMqcHead::<Runtime>::get().head(),
          start
        );
        page
      });
      let two = author(
        one.post_state.clone(),
        &one.block.header,
        3,
        context_queued(
          &one.block.header,
          3,
          vec![notice.clone()],
          Some((1000, Some(head))),
          head,
          usage,
        ),
      );
      TestExternalities::new(two.post_state.clone()).execute_with(|| {
        assert_rows(Some(head), true, false, false);
        assert_eq!(queued_page().as_deref(), Some(page.as_slice()));
        assert_service_notice(&notice, false, 1);
        let info = crate::ParachainSystem::collect_collation_info(&two.block.header);
        assert!(info.horizontal_messages.is_empty());
        assert!(info.upward_messages.is_empty());
        assert!(parachain_system::PendingUpwardMessages::<Runtime>::get().is_empty());
        assert_eq!(
          parachain_system::ProcessedDownwardMessages::<Runtime>::get(),
          1
        );
        assert_eq!(
          parachain_system::LastDmqMqcHead::<Runtime>::get().head(),
          head
        );
      });
      let three = author(
        two.post_state.clone(),
        &two.block.header,
        4,
        context_queued(
          &two.block.header,
          4,
          vec![],
          Some((1000, Some(head))),
          head,
          usage,
        ),
      );
      TestExternalities::new(three.post_state.clone()).execute_with(|| {
        assert_rows(Some(head), true, true, false);
        assert_eq!(queued_page().as_deref(), Some(page.as_slice()));
        assert_service_notice(&notice, true, 0);
        let info = crate::ParachainSystem::collect_collation_info(&three.block.header);
        assert!(info.horizontal_messages.is_empty());
        assert!(info.upward_messages.is_empty());
        assert!(parachain_system::PendingUpwardMessages::<Runtime>::get().is_empty());
        assert_eq!(
          parachain_system::LastDmqMqcHead::<Runtime>::get().head(),
          head
        );
      });
      let ack = (*b"DEOSHACK", 1000u32, head).encode();
      assert_eq!(ack.len(), 44);
      let four = author(
        three.post_state.clone(),
        &three.block.header,
        5,
        context_queued(
          &three.block.header,
          5,
          vec![],
          Some((1000, Some(head))),
          head,
          (0, 0),
        ),
      );
      TestExternalities::new(four.post_state.clone()).execute_with(|| {
        assert_rows(Some(head), true, true, true);
        assert!(queued_page().is_none());
        assert_service_notice(&notice, false, 0);
        let info = crate::ParachainSystem::collect_collation_info(&four.block.header);
        assert_eq!(info.horizontal_messages.len(), 1);
        assert_eq!(info.horizontal_messages[0].recipient, ParaId::from(1000u32));
        assert_eq!(info.horizontal_messages[0].data, page);
        assert!(info.upward_messages.is_empty());
        assert_eq!(
          parachain_system::PendingUpwardMessages::<Runtime>::get(),
          vec![ack.clone()]
        );
        assert_eq!(
          parachain_system::LastDmqMqcHead::<Runtime>::get().head(),
          head
        );
      });
      let five = author(
        four.post_state.clone(),
        &four.block.header,
        6,
        context_queued(
          &four.block.header,
          6,
          vec![],
          Some((1000, Some(head))),
          head,
          (0, 0),
        ),
      );
      TestExternalities::new(five.post_state.clone()).execute_with(|| {
        assert_rows(Some(head), true, true, true);
        assert!(queued_page().is_none());
        assert_service_notice(&notice, false, 0);
        let info = crate::ParachainSystem::collect_collation_info(&five.block.header);
        assert_eq!(info.horizontal_messages.len(), 1);
        // SDK format advertisement, not another XCM or a duplicate response.
        let advertisement = &info.horizontal_messages[0];
        assert_eq!(advertisement.recipient, ParaId::from(1000u32));
        assert_eq!(
          advertisement.data,
          XcmpMessageFormat::ConcatenatedOpaqueVersionedXcm.encode()
        );
        assert_eq!(info.upward_messages, vec![ack.clone()]);
        assert!(parachain_system::PendingUpwardMessages::<Runtime>::get().is_empty());
      });
      let six = author(
        five.post_state.clone(),
        &five.block.header,
        7,
        context_queued(
          &five.block.header,
          7,
          vec![],
          Some((1000, Some(head))),
          head,
          (0, 0),
        ),
      );
      TestExternalities::new(six.post_state.clone()).execute_with(|| {
        assert_rows(Some(head), true, true, true);
        assert!(queued_page().is_none());
        assert_service_notice(&notice, false, 0);
        let info = crate::ParachainSystem::collect_collation_info(&six.block.header);
        assert!(info.horizontal_messages.is_empty());
        assert!(info.upward_messages.is_empty());
        assert!(parachain_system::PendingUpwardMessages::<Runtime>::get().is_empty());
      });

      // A ticket validated against the open snapshot cannot bypass the later close.
      if guarded {
        let ticket = TestExternalities::new(one.post_state.clone()).execute_with(|| {
          validate_send::<CloseBinding>(Location::new(1, [Parachain(1000)]), Xcm(vec![ClearOrigin]))
            .unwrap()
            .0
        });
        TestExternalities::new(six.post_state.clone()).execute_with(|| {
          assert_eq!(CloseBinding::deliver(ticket), Err(SendError::Unroutable));
          assert!(queued_page().is_none());
        });
      }
      // The unguarded arm isolates admission from fresh-send exclusion.
      let queued = author(
        six.post_state,
        &six.block.header,
        8,
        context_queued(
          &six.block.header,
          8,
          vec![fresh.clone()],
          Some((1000, Some(head))),
          fresh_head,
          (0, 0),
        ),
      );
      let before = TestExternalities::new(queued.post_state.clone()).execute_with(|| {
        assert_rows(Some(head), true, true, true);
        assert_service_notice(&fresh, false, 1);
        let info = crate::ParachainSystem::collect_collation_info(&queued.block.header);
        assert!(info.horizontal_messages.is_empty());
        assert!(info.upward_messages.is_empty());
        Balances::free_balance(&sovereign)
      });
      let sent = author(
        queued.post_state,
        &queued.block.header,
        9,
        context_queued(
          &queued.block.header,
          9,
          vec![],
          Some((1000, Some(head))),
          fresh_head,
          (0, 0),
        ),
      );
      TestExternalities::new(sent.post_state).execute_with(|| {
        assert_rows(Some(head), true, true, true);
        assert_service_result(&fresh, Some(!guarded), 0);
        assert!(queued_page().is_none());
        let info = crate::ParachainSystem::collect_collation_info(&sent.block.header);
        if guarded {
          assert_eq!(Balances::free_balance(&sovereign), before);
          assert!(info.horizontal_messages.is_empty());
        } else {
          assert!(Balances::free_balance(&sovereign) < before);
          assert_eq!(info.horizontal_messages.len(), 1);
          assert_eq!(info.horizontal_messages[0].recipient, ParaId::from(1000u32));
          assert_page(&info.horizontal_messages[0].data, 43);
        }
        assert!(info.upward_messages.is_empty());
        assert!(parachain_system::PendingUpwardMessages::<Runtime>::get().is_empty());
      });
    }
  });
}

#[test]
fn admitted_close_does_not_block_sdk_queue_signals() {
  use polkadot_sdk::{
    cumulus_pallet_xcmp_queue::{ChannelSignal, InboundXcmpSuspended},
    cumulus_primitives_core::XcmpMessageSource,
    frame_support::BoundedSlice,
  };

  with_drain(|| {
    GuardSends::set(true);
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
    let head = MessageQueueChain::default().extend_downward(&notice).head();
    let binding = Some((1000, Some(head)));
    let one = author(
      genesis,
      &parent,
      1,
      context(&parent, 1, vec![notice], binding, head),
    );
    let two = author(
      one.post_state.clone(),
      &one.block.header,
      2,
      context(&one.block.header, 2, vec![], binding, head),
    );
    TestExternalities::new(two.post_state.clone()).execute_with(|| {
      assert_rows(Some(head), true, true, true);
      assert_ok!(crate::XcmpQueue::update_resume_threshold(
        RuntimeOrigin::root(),
        1
      ));
      assert_ok!(crate::XcmpQueue::update_suspend_threshold(
        RuntimeOrigin::root(),
        2
      ));
      let origin = || AggregateMessageOrigin::Sibling(ParaId::from(1000u32));
      let body = vec![0u8; 60_000];
      let enqueue = || {
        let bounded: BoundedSlice<
          u8,
          <crate::MessageQueue as polkadot_sdk::frame_support::traits::EnqueueMessage<
            AggregateMessageOrigin,
          >>::MaxMessageLen,
        > = body.as_slice().try_into().unwrap();
        crate::MessageQueue::enqueue_message(bounded, origin());
      };
      enqueue();
      enqueue();
      assert_eq!(crate::MessageQueue::footprint(origin()).ready_pages, 2);
      assert!(InboundXcmpSuspended::<Runtime>::get().contains(&ParaId::from(1000u32)));
      assert_eq!(
        CloseBinding::take_outbound_messages(10, &[]),
        vec![(
          ParaId::from(1000u32),
          (XcmpMessageFormat::Signals, ChannelSignal::Suspend).encode()
        )]
      );
      assert_ok!(crate::XcmpQueue::update_suspend_threshold(
        RuntimeOrigin::root(),
        4
      ));
      assert_ok!(crate::XcmpQueue::update_resume_threshold(
        RuntimeOrigin::root(),
        3
      ));
      enqueue();
      assert_eq!(crate::MessageQueue::footprint(origin()).ready_pages, 3);
      assert!(!InboundXcmpSuspended::<Runtime>::get().contains(&ParaId::from(1000u32)));
      assert_eq!(
        CloseBinding::take_outbound_messages(10, &[]),
        vec![(
          ParaId::from(1000u32),
          (XcmpMessageFormat::Signals, ChannelSignal::Resume).encode()
        )]
      );
      assert_rows(Some(head), true, true, true);
    });
  });
}

#[test]
fn jit_delivery_fee_is_restored_when_sibling_delivery_fails() {
  let report = |sent_at, query_id| InboundDownwardMessage {
    sent_at,
    msg: VersionedXcm::from(Xcm::<()>(vec![
      UnpaidExecution {
        weight_limit: Unlimited,
        check_origin: Some(Location::parent()),
      },
      SetFeesMode { jit_withdraw: true },
      ReportError(QueryResponseInfo {
        destination: Location::new(1, [Parachain(1000)]),
        query_id,
        max_weight: Weight::zero(),
      }),
    ]))
    .encode(),
  };
  let request = report(1, 42);
  let head = MessageQueueChain::default()
    .extend_downward(&request)
    .head();
  for refused in [false, true] {
    with_drain(|| {
      RefuseDelivery::set(refused);
      let genesis = reference_genesis_storage(&[]);
      let initial_parent = parent_header_for(genesis.clone(), &[], 0);
      let sovereign =
        ParentIsPreset::<crate::AccountId>::convert_location(&Location::parent()).unwrap();
      let funding =
        RuntimeCall::Balances(polkadot_sdk::pallet_balances::Call::transfer_keep_alive {
          dest: sovereign.clone().into(),
          value: 10 * crate::UNIT,
        });
      let funded = author_funding(
        genesis,
        &initial_parent,
        1,
        context_queued(
          &initial_parent,
          1,
          vec![request.clone()],
          Some((1000, None)),
          head,
          (8, 0),
        ),
        0,
        &funding,
      );
      let (before, before_supply, before_sink, fee_sink) =
        TestExternalities::new(funded.post_state.clone()).execute_with(|| {
          assert_service_notice(&request, false, 1);
          assert_eq!(Balances::free_balance(&sovereign), 10 * crate::UNIT);
          assert!(queued_page().is_none());
          let fee_sink = crate::configs::actor_config::ActorFeeRecipient::get();
          assert_ne!(fee_sink, sovereign);
          (
            Balances::free_balance(&sovereign),
            Balances::total_issuance(),
            Balances::free_balance(&fee_sink),
            fee_sink,
          )
        });
      DeliveryProbeAccount::set(Some(sovereign.clone()));
      let one = author(
        funded.post_state,
        &funded.block.header,
        2,
        context_queued(
          &funded.block.header,
          2,
          vec![],
          Some((1000, None)),
          head,
          (8, 0),
        ),
      );
      let delivered_balance =
        DeliveryProbeBalance::get().expect("deliver observed the origin balance");
      TestExternalities::new(one.post_state).execute_with(|| {
        let mut processed = Vec::new();
        let mut sent = 0;
        let mut failed = Vec::new();
        let mut withdraws = Vec::new();
        let mut burned_debt = Vec::new();
        for record in System::events() {
          match record.event {
            RuntimeEvent::MessageQueue(MqEvent::Processed {
              origin: AggregateMessageOrigin::Parent,
              success,
              ..
            }) => processed.push(success),
            RuntimeEvent::MessageQueue(
              MqEvent::ProcessingFailed { .. } | MqEvent::OverweightEnqueued { .. },
            ) => panic!("unexpected MQ rejection"),
            RuntimeEvent::PolkadotXcm(polkadot_sdk::pallet_xcm::Event::Sent {
              destination,
              ..
            }) => {
              assert_eq!(destination, Location::new(1, [Parachain(1000)]));
              sent += 1;
            }
            RuntimeEvent::PolkadotXcm(polkadot_sdk::pallet_xcm::Event::SendFailed {
              destination,
              error,
              ..
            }) => {
              assert_eq!(destination, Location::new(1, [Parachain(1000)]));
              failed.push(error);
            }
            RuntimeEvent::Balances(event) => match event {
              polkadot_sdk::pallet_balances::Event::Withdraw { who, amount } => {
                if who == sovereign {
                  withdraws.push(amount);
                }
              }
              polkadot_sdk::pallet_balances::Event::BurnedDebt { amount } => {
                burned_debt.push(amount);
              }
              _ => {}
            },
            _ => {}
          }
        }
        assert_eq!(processed, vec![!refused]);
        let after = Balances::free_balance(&sovereign);
        assert!(
          delivered_balance < before,
          "JIT delivery fee was already withdrawn before deliver"
        );
        if refused {
          assert_eq!(sent, 0);
          assert_eq!(failed, vec![SendError::Unroutable]);
          assert!(queued_page().is_none());
          assert_eq!(after, before);
          assert!(withdraws.is_empty());
          assert!(burned_debt.is_empty());
          assert_eq!(Balances::total_issuance(), before_supply);
          assert_eq!(Balances::free_balance(&fee_sink), before_sink);
        } else {
          assert_eq!(sent, 1);
          assert!(failed.is_empty());
          assert!(queued_page().is_some());
          assert_eq!(after, delivered_balance);
          let fee = before - delivered_balance;
          assert!(fee > 0);
          assert_eq!(withdraws, vec![fee]);
          assert_eq!(burned_debt, vec![fee]);
          assert_eq!(Balances::total_issuance(), before_supply - fee);
          assert_eq!(
            Balances::free_balance(&fee_sink),
            before_sink,
            "XcmConfig::FeeManager = () burns the delivery fee without crediting Fee Sink"
          );
        }
      });
    });
  }
}

#[test]
fn authored_blocks_emit_sdk_queue_signals_through_close_binding() {
  use crate::tests::production_block_replay::automatic_mq::channel_snapshot::opaque_hrmp_packet;
  use polkadot_sdk::{
    cumulus_pallet_xcmp_queue::{ChannelSignal, InboundXcmpSuspended, WeightInfoExt},
    frame_support::traits::BatchFootprint,
  };

  type X = <Runtime as polkadot_sdk::cumulus_pallet_xcmp_queue::Config>::WeightInfo;
  // Each opaque body fits one MQ page; the pair crosses the heap and needs two ready pages.
  let body = vec![0u8; 60_000];
  let allowance = X::uncached_enqueue_xcmp_messages()
    + X::enqueue_xcmp_messages(
      0,
      &BatchFootprint {
        msgs_count: 2,
        size_in_bytes: body.len() * 2,
        new_pages_count: 2,
      },
      true,
    );
  with_drain(|| {
    GuardSends::set(true);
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
    let head = MessageQueueChain::default().extend_downward(&notice).head();
    let binding = Some((1000, Some(head)));
    let one = author(
      genesis,
      &parent,
      1,
      context(&parent, 1, vec![notice], binding, head),
    );
    let two = author(
      one.post_state.clone(),
      &one.block.header,
      2,
      context(&one.block.header, 2, vec![], binding, head),
    );
    let origin = ParaId::from(1000u32);
    let suspend_state = TestExternalities::new(two.post_state.clone()).execute_with(|| {
      assert_rows(Some(head), true, true, true);
      assert_ok!(crate::XcmpQueue::update_resume_threshold(
        RuntimeOrigin::root(),
        1
      ));
      assert_ok!(crate::XcmpQueue::update_suspend_threshold(
        RuntimeOrigin::root(),
        2
      ));
      parachain_system::ReservedXcmpWeightOverride::<Runtime>::put(allowance);
      assert_eq!(
        crate::MessageQueue::footprint(AggregateMessageOrigin::Sibling(origin)).ready_pages,
        0
      );
      current_top_storage()
    });
    let mut suspend_parent = two.block.header.clone();
    suspend_parent.set_state_root(*parent_header_for(suspend_state.clone(), &[], 2).state_root());
    // The real inbound HRMP page lands during authored block 3, after MQ initialization.
    let inbound = opaque_hrmp_packet(3, [body.as_slice(), body.as_slice()]);
    let three = author(
      suspend_state,
      &suspend_parent,
      3,
      context_with_inbound_page(&suspend_parent, 3, binding, head, (1000, inbound)),
    );
    TestExternalities::new(three.post_state.clone()).execute_with(|| {
      assert_rows(Some(head), true, true, true);
      assert!(InboundXcmpSuspended::<Runtime>::get().contains(&origin));
      let fp = crate::MessageQueue::footprint(AggregateMessageOrigin::Sibling(origin));
      assert_eq!((fp.ready_pages, fp.storage.count), (2, 2));
      let info = crate::ParachainSystem::collect_collation_info(&three.block.header);
      assert_eq!(
        info.horizontal_messages,
        vec![polkadot_sdk::cumulus_primitives_core::OutboundHrmpMessage {
          recipient: origin,
          data: (XcmpMessageFormat::Signals, ChannelSignal::Suspend).encode(),
        }]
      );
      assert_eq!(
        info.upward_messages,
        vec![(*b"DEOSHACK", 1000u32, head).encode()]
      );
      assert!(parachain_system::PendingUpwardMessages::<Runtime>::get().is_empty());
    });
    // Block 4's stock MQ service drops the two diagnostic bodies, crossing the resume threshold.
    let four = author(
      three.post_state.clone(),
      &three.block.header,
      4,
      context(&three.block.header, 4, vec![], binding, head),
    );
    TestExternalities::new(four.post_state.clone()).execute_with(|| {
      assert_rows(Some(head), true, true, true);
      assert!(!InboundXcmpSuspended::<Runtime>::get().contains(&origin));
      let info = crate::ParachainSystem::collect_collation_info(&four.block.header);
      assert_eq!(
        info.horizontal_messages,
        vec![polkadot_sdk::cumulus_primitives_core::OutboundHrmpMessage {
          recipient: origin,
          data: (XcmpMessageFormat::Signals, ChannelSignal::Resume).encode(),
        }]
      );
      assert!(info.upward_messages.is_empty());
      assert!(parachain_system::PendingUpwardMessages::<Runtime>::get().is_empty());
    });
  });
}

fn context_with_peer_activity(
  parent: &Header,
  at: u32,
  messages: Vec<InboundDownwardMessage>,
  egress: &[(u32, Option<H256>)],
  final_head: H256,
  inbound: &[(u32, InboundHrmpMessage)],
) -> InherentData {
  context_with_peer_activity_for_para_with_mqc(
    parent,
    at,
    crate::PARACHAIN_ID.into(),
    messages,
    egress,
    final_head,
    inbound,
    None,
  )
}

fn context_with_peer_activity_and_relay_mqc(
  parent: &Header,
  at: u32,
  messages: Vec<InboundDownwardMessage>,
  egress: &[(u32, Option<H256>)],
  final_head: H256,
  inbound: &[(u32, InboundHrmpMessage)],
  relay_mqc_override: Option<H256>,
) -> InherentData {
  context_with_peer_activity_for_para_with_mqc(
    parent,
    at,
    crate::PARACHAIN_ID.into(),
    messages,
    egress,
    final_head,
    inbound,
    relay_mqc_override,
  )
}

fn context_with_peer_activity_for_para(
  parent: &Header,
  at: u32,
  para_id: ParaId,
  messages: Vec<InboundDownwardMessage>,
  egress: &[(u32, Option<H256>)],
  final_head: H256,
  inbound: &[(u32, InboundHrmpMessage)],
) -> InherentData {
  context_with_peer_activity_for_para_with_mqc(
    parent, at, para_id, messages, egress, final_head, inbound, None,
  )
}

#[allow(clippy::too_many_arguments)]
fn context_with_peer_activity_for_para_with_mqc(
  parent: &Header,
  at: u32,
  para_id: ParaId,
  messages: Vec<InboundDownwardMessage>,
  egress: &[(u32, Option<H256>)],
  final_head: H256,
  inbound: &[(u32, InboundHrmpMessage)],
  relay_mqc_override: Option<H256>,
) -> InherentData {
  let packets = inbound
    .iter()
    .map(|(peer, packet)| (*peer, vec![packet.clone()]))
    .collect::<Vec<_>>();
  context_with_peer_packets_for_para_with_mqc(
    parent,
    at,
    para_id,
    messages,
    egress,
    final_head,
    &packets,
    relay_mqc_override,
  )
}

#[allow(clippy::too_many_arguments)]
fn context_with_peer_packets_for_para(
  parent: &Header,
  at: u32,
  para_id: ParaId,
  messages: Vec<InboundDownwardMessage>,
  egress: &[(u32, Option<H256>)],
  final_head: H256,
  inbound: &[(u32, Vec<InboundHrmpMessage>)],
) -> InherentData {
  context_with_peer_packets_for_para_with_mqc(
    parent, at, para_id, messages, egress, final_head, inbound, None,
  )
}

#[allow(clippy::too_many_arguments)]
fn context_with_peer_packets_for_para_with_mqc(
  parent: &Header,
  at: u32,
  para_id: ParaId,
  messages: Vec<InboundDownwardMessage>,
  egress: &[(u32, Option<H256>)],
  final_head: H256,
  inbound: &[(u32, Vec<InboundHrmpMessage>)],
  relay_mqc_override: Option<H256>,
) -> InherentData {
  let mut data = inherent_data_for_para(parent, at, para_id);
  let mut ctx = data
    .get_data::<ParachainInherentData>(&INHERENT_IDENTIFIER)
    .unwrap()
    .unwrap();
  ctx.downward_messages = messages;
  let sender = para_id;
  let mut relay = RelayStateSproofBuilder {
    para_id: sender,
    current_slot: u64::from(at).into(),
    included_para_head: Some(ctx.validation_data.parent_head.clone()),
    dmq_mqc_head: Some(final_head),
    relay_dispatch_queue_remaining_capacity: Some((8, 1024 * 1024)),
    ..Default::default()
  };
  relay.host_config.max_head_data_size = 512;
  relay.host_config.max_upward_message_num_per_candidate = 5;
  relay.host_config.max_upward_queue_count = 8;
  relay.host_config.max_upward_queue_size = 1024 * 1024;
  relay.host_config.max_upward_message_size = 50 * 1024;
  for (peer, packets) in inbound {
    assert!(!packets.is_empty());
    assert!(packets.len() <= 8, "closed-profile HRMP capacity");
    let peer = ParaId::from(*peer);
    let mut chain = MessageQueueChain::default();
    let mut total_size = 0u32;
    let mut max_message_size = 0u32;
    for packet in packets {
      chain.extend_hrmp(packet);
      let size = u32::try_from(packet.data.len()).unwrap();
      total_size = total_size.checked_add(size).expect("bounded ingress bytes");
      max_message_size = max_message_size.max(size);
    }
    let channel = relay.upsert_inbound_channel(peer);
    channel.max_capacity = 8;
    channel.max_total_size = total_size;
    channel.max_message_size = max_message_size;
    channel.mqc_head = Some(relay_mqc_override.unwrap_or_else(|| chain.head()));
    channel.msg_count = u32::try_from(packets.len()).expect("packet count");
    channel.total_size = total_size;
    ctx.horizontal_messages.insert(peer, packets.clone());
  }
  if egress.is_empty() {
    relay.hrmp_egress_channel_index = Some(vec![]);
  }
  for (id, pending) in egress {
    let recipient = ParaId::from(*id);
    let channel = relay.upsert_outbound_channel(recipient);
    channel.max_capacity = 8;
    channel.max_total_size = 4096;
    channel.max_message_size = 4096;
    let full = (channel.clone(), 0u128, 0u128, *pending).encode();
    relay
      .additional_key_values
      .push((wk::hrmp_channels(HrmpChannelId { sender, recipient }), full));
  }
  let (root, proof) = relay.into_state_root_and_proof();
  ctx.validation_data.relay_parent_storage_root = root;
  ctx.relay_chain_state = proof;
  data.replace_data(INHERENT_IDENTIFIER, &ctx);
  data
}

fn context_with_inbound_page(
  parent: &Header,
  at: u32,
  egress: Option<(u32, Option<H256>)>,
  final_head: H256,
  inbound: (u32, InboundHrmpMessage),
) -> InherentData {
  let egress = egress.into_iter().collect::<Vec<_>>();
  context_with_peer_activity(parent, at, vec![], &egress, final_head, &[inbound])
}

#[test]
#[ignore = "driven by research relay inclusion link"]
fn relay_sender_link_emits_collation_output() {
  let input = std::env::var_os("DEOS_RELAY_LINK_IN").expect("relay witness input");
  let output = std::env::var_os("DEOS_RELAY_LINK_OUT").expect("sender output path");
  let raw = std::fs::read(input).expect("read relay witness");
  let (prior, sent_at, body, final_head): (H256, u32, Vec<u8>, H256) =
    codec::Decode::decode(&mut &raw[..]).expect("decode relay witness");
  let notice = InboundDownwardMessage { sent_at, msg: body };
  with_drain(|| {
    let mut genesis = reference_genesis_storage(&[]);
    genesis.top.insert(
      parachain_system::LastDmqMqcHead::<Runtime>::hashed_key().to_vec(),
      MessageQueueChain::new(prior).encode(),
    );
    let initial_parent = parent_header_for(genesis.clone(), &[], 0);
    let binding = Some((1000, Some(final_head)));
    let one = author(
      genesis,
      &initial_parent,
      1,
      context_capacity(
        &initial_parent,
        1,
        vec![notice.clone()],
        binding,
        final_head,
        (8, 1024 * 1024),
      ),
    );
    let parent = &one.block.header;
    let two = author(
      one.post_state.clone(),
      parent,
      2,
      context_capacity(parent, 2, vec![], binding, final_head, (8, 1024 * 1024)),
    );
    TestExternalities::new(two.post_state.clone()).execute_with(|| {
      assert_eq!(
        parachain_system::LastDmqMqcHead::<Runtime>::get().head(),
        final_head
      );
      assert_eq!(
        parachain_system::PendingUpwardMessages::<Runtime>::get().len(),
        1
      );
      let info = crate::ParachainSystem::collect_collation_info(&two.block.header);
      assert!(info.upward_messages.is_empty());
      assert!(info.horizontal_messages.is_empty());
    });
    let parent = &two.block.header;
    let three = author(
      two.post_state,
      parent,
      3,
      context_capacity(parent, 3, vec![], binding, final_head, (8, 1024 * 1024)),
    );
    TestExternalities::new(three.post_state).execute_with(|| {
      let info = crate::ParachainSystem::collect_collation_info(&three.block.header);
      assert!(info.horizontal_messages.is_empty());
      assert_eq!(info.upward_messages.len(), 1);
      assert!(parachain_system::PendingUpwardMessages::<Runtime>::get().is_empty());
      std::fs::write(output, info.upward_messages.encode()).expect("write sender output");
    });
  });
}

#[test]
#[ignore = "driven by research relay horizontal inclusion link"]
fn relay_sender_link_emits_horizontal_suspend() {
  use crate::tests::production_block_replay::automatic_mq::channel_snapshot::opaque_hrmp_packet;
  use polkadot_sdk::{
    cumulus_pallet_xcmp_queue::{ChannelSignal, InboundXcmpSuspended, WeightInfoExt},
    frame_support::traits::BatchFootprint,
  };

  type X = <Runtime as polkadot_sdk::cumulus_pallet_xcmp_queue::Config>::WeightInfo;
  let input = std::env::var_os("DEOS_RELAY_LINK_IN").expect("relay witness input");
  let output =
    std::env::var_os("DEOS_RELAY_LINK_HORIZONTAL_OUT").expect("sender horizontal output path");
  let raw = std::fs::read(input).expect("read relay witness");
  let (prior, sent_at, body, final_head): (H256, u32, Vec<u8>, H256) =
    codec::Decode::decode(&mut &raw[..]).expect("decode relay witness");
  let notice = InboundDownwardMessage { sent_at, msg: body };
  let body = vec![0u8; 60_000];
  let allowance = X::uncached_enqueue_xcmp_messages()
    + X::enqueue_xcmp_messages(
      0,
      &BatchFootprint {
        msgs_count: 2,
        size_in_bytes: body.len() * 2,
        new_pages_count: 2,
      },
      true,
    );
  with_drain(|| {
    GuardSends::set(true);
    let mut genesis = reference_genesis_storage(&[]);
    genesis.top.insert(
      parachain_system::LastDmqMqcHead::<Runtime>::hashed_key().to_vec(),
      MessageQueueChain::new(prior).encode(),
    );
    let initial_parent = parent_header_for(genesis.clone(), &[], 0);
    let binding = Some((1000, Some(final_head)));
    let one = author(
      genesis,
      &initial_parent,
      1,
      context_capacity(
        &initial_parent,
        1,
        vec![notice],
        binding,
        final_head,
        (8, 1024 * 1024),
      ),
    );
    let two = author(
      one.post_state.clone(),
      &one.block.header,
      2,
      context_capacity(
        &one.block.header,
        2,
        vec![],
        binding,
        final_head,
        (8, 1024 * 1024),
      ),
    );
    let origin = ParaId::from(1000u32);
    let suspend_state = TestExternalities::new(two.post_state.clone()).execute_with(|| {
      assert_rows(Some(final_head), true, true, true);
      assert_ok!(crate::XcmpQueue::update_resume_threshold(
        RuntimeOrigin::root(),
        1
      ));
      assert_ok!(crate::XcmpQueue::update_suspend_threshold(
        RuntimeOrigin::root(),
        2
      ));
      parachain_system::ReservedXcmpWeightOverride::<Runtime>::put(allowance);
      current_top_storage()
    });
    let mut suspend_parent = two.block.header.clone();
    suspend_parent.set_state_root(*parent_header_for(suspend_state.clone(), &[], 2).state_root());
    let inbound = opaque_hrmp_packet(3, [body.as_slice(), body.as_slice()]);
    let three = author(
      suspend_state,
      &suspend_parent,
      3,
      context_with_inbound_page(&suspend_parent, 3, binding, final_head, (1000, inbound)),
    );
    TestExternalities::new(three.post_state).execute_with(|| {
      assert_rows(Some(final_head), true, true, true);
      assert!(InboundXcmpSuspended::<Runtime>::get().contains(&origin));
      let info = crate::ParachainSystem::collect_collation_info(&three.block.header);
      assert_eq!(
        info.horizontal_messages,
        vec![polkadot_sdk::cumulus_primitives_core::OutboundHrmpMessage {
          recipient: origin,
          data: (XcmpMessageFormat::Signals, ChannelSignal::Suspend).encode(),
        }]
      );
      std::fs::write(output, info.horizontal_messages.encode())
        .expect("write sender horizontal output");
    });
  });
}

#[test]
#[ignore = "driven by research relay horizontal resume inclusion link"]
fn relay_sender_link_emits_horizontal_resume() {
  use crate::tests::production_block_replay::automatic_mq::channel_snapshot::opaque_hrmp_packet;
  use polkadot_sdk::{
    cumulus_pallet_xcmp_queue::{ChannelSignal, InboundXcmpSuspended, WeightInfoExt},
    frame_support::traits::BatchFootprint,
  };

  type X = <Runtime as polkadot_sdk::cumulus_pallet_xcmp_queue::Config>::WeightInfo;
  let input = std::env::var_os("DEOS_RELAY_LINK_IN").expect("relay witness input");
  let output =
    std::env::var_os("DEOS_RELAY_LINK_RESUME_OUT").expect("sender horizontal resume output path");
  let raw = std::fs::read(input).expect("read relay witness");
  let (prior, sent_at, body, final_head): (H256, u32, Vec<u8>, H256) =
    codec::Decode::decode(&mut &raw[..]).expect("decode relay witness");
  let notice = InboundDownwardMessage { sent_at, msg: body };
  let body = vec![0u8; 60_000];
  let allowance = X::uncached_enqueue_xcmp_messages()
    + X::enqueue_xcmp_messages(
      0,
      &BatchFootprint {
        msgs_count: 2,
        size_in_bytes: body.len() * 2,
        new_pages_count: 2,
      },
      true,
    );
  with_drain(|| {
    GuardSends::set(true);
    let mut genesis = reference_genesis_storage(&[]);
    genesis.top.insert(
      parachain_system::LastDmqMqcHead::<Runtime>::hashed_key().to_vec(),
      MessageQueueChain::new(prior).encode(),
    );
    let initial_parent = parent_header_for(genesis.clone(), &[], 0);
    let binding = Some((1000, Some(final_head)));
    let one = author(
      genesis,
      &initial_parent,
      1,
      context_capacity(
        &initial_parent,
        1,
        vec![notice],
        binding,
        final_head,
        (8, 1024 * 1024),
      ),
    );
    let two = author(
      one.post_state.clone(),
      &one.block.header,
      2,
      context_capacity(
        &one.block.header,
        2,
        vec![],
        binding,
        final_head,
        (8, 1024 * 1024),
      ),
    );
    let origin = ParaId::from(1000u32);
    let suspend_state = TestExternalities::new(two.post_state.clone()).execute_with(|| {
      assert_rows(Some(final_head), true, true, true);
      assert_ok!(crate::XcmpQueue::update_resume_threshold(
        RuntimeOrigin::root(),
        1
      ));
      assert_ok!(crate::XcmpQueue::update_suspend_threshold(
        RuntimeOrigin::root(),
        2
      ));
      parachain_system::ReservedXcmpWeightOverride::<Runtime>::put(allowance);
      current_top_storage()
    });
    let mut suspend_parent = two.block.header.clone();
    suspend_parent.set_state_root(*parent_header_for(suspend_state.clone(), &[], 2).state_root());
    let inbound = opaque_hrmp_packet(3, [body.as_slice(), body.as_slice()]);
    let three = author(
      suspend_state,
      &suspend_parent,
      3,
      context_with_inbound_page(&suspend_parent, 3, binding, final_head, (1000, inbound)),
    );
    TestExternalities::new(three.post_state.clone()).execute_with(|| {
      assert_rows(Some(final_head), true, true, true);
      assert!(InboundXcmpSuspended::<Runtime>::get().contains(&origin));
      let info = crate::ParachainSystem::collect_collation_info(&three.block.header);
      assert_eq!(
        info.horizontal_messages,
        vec![polkadot_sdk::cumulus_primitives_core::OutboundHrmpMessage {
          recipient: origin,
          data: (XcmpMessageFormat::Signals, ChannelSignal::Suspend).encode(),
        }]
      );
    });
    // The next quiet block services both queued bodies and crosses the resume threshold.
    let four = author(
      three.post_state.clone(),
      &three.block.header,
      4,
      context_capacity(
        &three.block.header,
        4,
        vec![],
        binding,
        final_head,
        (8, 1024 * 1024),
      ),
    );
    TestExternalities::new(four.post_state).execute_with(|| {
      assert_rows(Some(final_head), true, true, true);
      assert!(!InboundXcmpSuspended::<Runtime>::get().contains(&origin));
      let info = crate::ParachainSystem::collect_collation_info(&four.block.header);
      assert_eq!(
        info.horizontal_messages,
        vec![polkadot_sdk::cumulus_primitives_core::OutboundHrmpMessage {
          recipient: origin,
          data: (XcmpMessageFormat::Signals, ChannelSignal::Resume).encode(),
        }]
      );
      assert!(info.upward_messages.is_empty());
      assert!(parachain_system::PendingUpwardMessages::<Runtime>::get().is_empty());
      std::fs::write(output, info.horizontal_messages.encode())
        .expect("write sender horizontal resume output");
    });
  });
}

fn horizontal_multi_peer_fixture(
  sender: ParaId,
  recipients: &[u32],
  prior: H256,
  notice: InboundDownwardMessage,
  final_head: H256,
) -> Vec<polkadot_sdk::cumulus_primitives_core::OutboundHrmpMessage> {
  use crate::tests::production_block_replay::automatic_mq::channel_snapshot::opaque_hrmp_packet;
  use polkadot_sdk::{
    cumulus_pallet_xcmp_queue::{ChannelSignal, InboundXcmpSuspended, WeightInfoExt},
    frame_support::traits::BatchFootprint,
  };

  assert!(
    !recipients.is_empty(),
    "fanout requires at least one recipient"
  );
  type X = <Runtime as polkadot_sdk::cumulus_pallet_xcmp_queue::Config>::WeightInfo;
  let body = vec![0u8; 60_000];
  let one_page = X::uncached_enqueue_xcmp_messages()
    + X::enqueue_xcmp_messages(
      0,
      &BatchFootprint {
        msgs_count: 2,
        size_in_bytes: body.len() * 2,
        new_pages_count: 2,
      },
      true,
    );
  let mut allowance = one_page;
  for _ in 1..recipients.len() {
    allowance = allowance + one_page;
  }
  let recipient_ids: Vec<ParaId> = recipients.iter().map(|&id| ParaId::from(id)).collect();
  let recipient = recipients[0];
  let mut genesis = if sender == ParaId::from(crate::PARACHAIN_ID) {
    reference_genesis_storage(&[])
  } else {
    genesis_storage_for_para_id(u32::from(sender))
  };
  genesis.top.insert(
    parachain_system::LastDmqMqcHead::<Runtime>::hashed_key().to_vec(),
    MessageQueueChain::new(prior).encode(),
  );
  let initial_parent = parent_header_for(genesis.clone(), &[], 0);
  let egress: Vec<(u32, Option<H256>)> = recipients
    .iter()
    .enumerate()
    .map(|(index, &id)| (id, if index == 0 { Some(final_head) } else { None }))
    .collect();
  let expected_peers: Vec<Peer> = recipients
    .iter()
    .enumerate()
    .map(|(index, &id)| Peer {
      recipient: ParaId::from(id),
      pending: if index == 0 { Some(final_head) } else { None },
      ingested: index == 0,
      executed: index == 0,
      admitted: index == 0,
    })
    .collect();
  let one = author(
    genesis,
    &initial_parent,
    1,
    context_with_peer_activity_for_para(
      &initial_parent,
      1,
      sender,
      vec![notice],
      &egress,
      final_head,
      &[],
    ),
  );
  let two = author(
    one.post_state.clone(),
    &one.block.header,
    2,
    context_with_peer_activity_for_para(
      &one.block.header,
      2,
      sender,
      vec![],
      &egress,
      final_head,
      &[],
    ),
  );
  let suspend_state = TestExternalities::new(two.post_state.clone()).execute_with(|| {
    assert_eq!(peers().as_slice(), expected_peers.as_slice());
    assert_ok!(crate::XcmpQueue::update_resume_threshold(
      RuntimeOrigin::root(),
      1
    ));
    assert_ok!(crate::XcmpQueue::update_suspend_threshold(
      RuntimeOrigin::root(),
      2
    ));
    parachain_system::ReservedXcmpWeightOverride::<Runtime>::put(allowance);
    current_top_storage()
  });
  let mut suspend_parent = two.block.header.clone();
  suspend_parent.set_state_root(*parent_header_for(suspend_state.clone(), &[], 2).state_root());
  let inbound: Vec<(u32, InboundHrmpMessage)> = recipients
    .iter()
    .map(|&id| {
      (
        id,
        opaque_hrmp_packet(3, [body.as_slice(), body.as_slice()]),
      )
    })
    .collect();
  let three = author(
    suspend_state,
    &suspend_parent,
    3,
    context_with_peer_activity_for_para(
      &suspend_parent,
      3,
      sender,
      vec![],
      &egress,
      final_head,
      &inbound,
    ),
  );
  TestExternalities::new(three.post_state).execute_with(|| {
    assert_eq!(crate::ParachainInfo::parachain_id(), sender);
    assert_eq!(peers().as_slice(), expected_peers.as_slice());
    let suspended = InboundXcmpSuspended::<Runtime>::get();
    for origin in &recipient_ids {
      assert!(suspended.contains(origin));
      let fp = crate::MessageQueue::footprint(AggregateMessageOrigin::Sibling(*origin));
      assert_eq!((fp.ready_pages, fp.storage.count), (2, 2));
    }
    let info = crate::ParachainSystem::collect_collation_info(&three.block.header);
    let suspend = (XcmpMessageFormat::Signals, ChannelSignal::Suspend).encode();
    let expected_pages: Vec<_> = recipient_ids
      .iter()
      .map(
        |&recipient| polkadot_sdk::cumulus_primitives_core::OutboundHrmpMessage {
          recipient,
          data: suspend.clone(),
        },
      )
      .collect();
    assert_eq!(info.horizontal_messages, expected_pages);
    assert_eq!(
      info.upward_messages,
      vec![(*b"DEOSHACK", recipient, final_head).encode()]
    );
    assert!(parachain_system::PendingUpwardMessages::<Runtime>::get().is_empty());
    info.horizontal_messages
  })
}

#[test]
#[ignore = "driven by research relay horizontal multi-peer inclusion link"]
fn relay_sender_link_emits_horizontal_multi_peer() {
  let input = std::env::var_os("DEOS_RELAY_LINK_IN").expect("relay witness input");
  let output = std::env::var_os("DEOS_RELAY_LINK_MULTI_OUT")
    .expect("sender horizontal multi-peer output path");
  let raw = std::fs::read(input).expect("read relay witness");
  let (prior, sent_at, body, final_head): (H256, u32, Vec<u8>, H256) =
    codec::Decode::decode(&mut &raw[..]).expect("decode relay witness");
  let notice = InboundDownwardMessage { sent_at, msg: body };
  with_drain(|| {
    GuardSends::set(true);
    let pages = horizontal_multi_peer_fixture(
      ParaId::from(2000u32),
      &[1000, 1001],
      prior,
      notice,
      final_head,
    );
    std::fs::write(output, pages.encode()).expect("write sender horizontal multi-peer output");
  });
}

#[test]
#[ignore = "driven by research relay response horizontal multi-peer inclusion link"]
fn relay_sender_link_emits_response_horizontal_multi_peer() {
  let input =
    std::env::var_os("DEOS_RELAY_RESPONSE_LINK_IN").expect("relay response witness input");
  let output = std::env::var_os("DEOS_RELAY_RESPONSE_LINK_MULTI_OUT")
    .expect("sender response horizontal multi-peer output path");
  let raw = std::fs::read(input).expect("read relay response witness");
  let (prior, sent_at, body, final_head): (H256, u32, Vec<u8>, H256) =
    codec::Decode::decode(&mut &raw[..]).expect("decode relay response witness");
  let notice = InboundDownwardMessage { sent_at, msg: body };
  with_drain(|| {
    GuardSends::set(true);
    let pages = horizontal_multi_peer_fixture(
      ParaId::from(1000u32),
      &[2000, 2001],
      prior,
      notice,
      final_head,
    );
    std::fs::write(output, pages.encode())
      .expect("write sender response horizontal multi-peer output");
  });
}

#[test]
#[ignore = "driven by research relay response horizontal four-peer inclusion link"]
fn relay_sender_link_emits_response_horizontal_four_peer() {
  let input =
    std::env::var_os("DEOS_RELAY_RESPONSE_LINK_IN").expect("relay response witness input");
  let output = std::env::var_os("DEOS_RELAY_RESPONSE_LINK_FOUR_OUT")
    .expect("sender response horizontal four-peer output path");
  let raw = std::fs::read(input).expect("read relay response witness");
  let (prior, sent_at, body, final_head): (H256, u32, Vec<u8>, H256) =
    codec::Decode::decode(&mut &raw[..]).expect("decode relay response witness");
  let notice = InboundDownwardMessage { sent_at, msg: body };
  with_drain(|| {
    GuardSends::set(true);
    let pages = horizontal_multi_peer_fixture(
      ParaId::from(1000u32),
      &[2000, 2001, 2002, 2003],
      prior,
      notice,
      final_head,
    );
    std::fs::write(output, pages.encode())
      .expect("write sender response horizontal four-peer output");
  });
}

#[test]
fn sdk_queue_signal_writer_replaces_pending_tag_under_close_binding() {
  use polkadot_sdk::{
    cumulus_pallet_xcmp_queue::{ChannelSignal, InboundXcmpSuspended},
    cumulus_primitives_core::XcmpMessageSource,
    frame_support::BoundedSlice,
  };

  with_drain(|| {
    GuardSends::set(true);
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
    let head = MessageQueueChain::default().extend_downward(&notice).head();
    let binding = Some((1000, Some(head)));
    let one = author(
      genesis,
      &parent,
      1,
      context(&parent, 1, vec![notice], binding, head),
    );
    let two = author(
      one.post_state.clone(),
      &one.block.header,
      2,
      context(&one.block.header, 2, vec![], binding, head),
    );
    TestExternalities::new(two.post_state).execute_with(|| {
      assert_rows(Some(head), true, true, true);
      assert_ok!(crate::XcmpQueue::update_resume_threshold(
        RuntimeOrigin::root(),
        1
      ));
      assert_ok!(crate::XcmpQueue::update_suspend_threshold(
        RuntimeOrigin::root(),
        2
      ));
      let origin = ParaId::from(1000u32);
      let body = vec![0u8; 60_000];
      let enqueue = || {
        let bounded: BoundedSlice<
          u8,
          <crate::MessageQueue as polkadot_sdk::frame_support::traits::EnqueueMessage<
            AggregateMessageOrigin,
          >>::MaxMessageLen,
        > = body.as_slice().try_into().unwrap();
        crate::MessageQueue::enqueue_message(bounded, AggregateMessageOrigin::Sibling(origin));
      };
      enqueue();
      enqueue();
      assert_eq!(
        crate::MessageQueue::footprint(AggregateMessageOrigin::Sibling(origin)).ready_pages,
        2
      );
      assert!(InboundXcmpSuspended::<Runtime>::get().contains(&origin));
      // Cross the resume threshold without draining the pending Suspend page.
      assert_ok!(crate::XcmpQueue::update_suspend_threshold(
        RuntimeOrigin::root(),
        4
      ));
      assert_ok!(crate::XcmpQueue::update_resume_threshold(
        RuntimeOrigin::root(),
        3
      ));
      enqueue();
      assert!(!InboundXcmpSuspended::<Runtime>::get().contains(&origin));
      // Cross Suspend again; the writer replaces the pending Resume tag at the same key.
      assert_ok!(crate::XcmpQueue::update_resume_threshold(
        RuntimeOrigin::root(),
        1
      ));
      assert_ok!(crate::XcmpQueue::update_suspend_threshold(
        RuntimeOrigin::root(),
        2
      ));
      enqueue();
      assert!(InboundXcmpSuspended::<Runtime>::get().contains(&origin));
      assert_eq!(
        CloseBinding::take_outbound_messages(10, &[]),
        vec![(
          origin,
          (XcmpMessageFormat::Signals, ChannelSignal::Suspend).encode()
        )]
      );
      assert_rows(Some(head), true, true, true);
    });
  });
}

#[test]
fn raw_signal_pages_and_mixed_payloads_share_xcmp_meter() {
  use crate::tests::production_block_replay::automatic_mq::channel_snapshot::opaque_hrmp_packet;
  use polkadot_sdk::{
    cumulus_pallet_xcmp_queue::{ChannelSignal, WeightInfo},
    cumulus_primitives_core::XcmpMessageHandler,
  };

  type X = <Runtime as polkadot_sdk::cumulus_pallet_xcmp_queue::Config>::WeightInfo;
  let suspend = X::suspend_channel();
  let resume = X::resume_channel();
  let page = |tags: &[ChannelSignal]| {
    let mut data = XcmpMessageFormat::Signals.encode();
    for tag in tags {
      data.extend_from_slice(&tag.encode());
    }
    data
  };
  let signals_s = page(&[ChannelSignal::Suspend]);
  let signals_r = page(&[ChannelSignal::Resume]);
  let signals_sr = page(&[ChannelSignal::Suspend, ChannelSignal::Resume]);
  let signals_srs = page(&[
    ChannelSignal::Suspend,
    ChannelSignal::Resume,
    ChannelSignal::Suspend,
  ]);
  let body = vec![0u8; 60_000];
  let payload = opaque_hrmp_packet(4, [body.as_slice(), body.as_slice()]).data;
  let sr = suspend.checked_add(&resume).unwrap();
  let srs = sr.checked_add(&suspend).unwrap();
  let generous = Weight::from_parts(1_000_000_000_000_000, 1_000_000_000);

  with_drain(|| {
    GuardSends::set(true);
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
    let head = MessageQueueChain::default().extend_downward(&notice).head();
    let binding = Some((1000, Some(head)));
    let one = author(
      genesis,
      &parent,
      1,
      context(&parent, 1, vec![notice], binding, head),
    );
    let two = author(
      one.post_state.clone(),
      &one.block.header,
      2,
      context(&one.block.header, 2, vec![], binding, head),
    );
    TestExternalities::new(two.post_state).execute_with(|| {
      assert_rows(Some(head), true, true, true);
      let sender = ParaId::from(1000u32);
      let origin = AggregateMessageOrigin::Sibling(sender);
      assert_eq!(
        crate::MessageQueue::footprint(origin.clone()).storage.count,
        0
      );
      let baseline = polkadot_sdk::sp_io::storage::root(crate::VERSION.state_version());
      let run = |pages: &[&[u8]], limit: Weight| {
        polkadot_sdk::sp_io::storage::start_transaction();
        let (processed, used) = <crate::XcmpQueue as XcmpMessageHandler>::handle_xcmp_messages(
          pages.iter().map(|page| (sender, 4u32, *page)),
          limit,
        );
        let root = polkadot_sdk::sp_io::storage::root(crate::VERSION.state_version());
        let queued = crate::MessageQueue::footprint(origin.clone()).storage.count;
        polkadot_sdk::sp_io::storage::rollback_transaction();
        (processed, used, root, queued)
      };

      let payload_only = run(&[payload.as_slice()], generous);
      assert_eq!((payload_only.0, payload_only.3), (1, 2));
      assert!(payload_only.1.any_gt(Weight::zero()));
      let payload_weight = payload_only.1;

      let mixed_limit = srs.checked_add(&payload_weight).unwrap();
      let mixed = run(&[signals_srs.as_slice(), payload.as_slice()], mixed_limit);
      assert_eq!(mixed.0, 2);
      assert_eq!(mixed.1, mixed_limit);
      assert_eq!(mixed.3, 2);

      let signals_only = run(&[signals_srs.as_slice()], srs);
      assert_eq!((signals_only.0, signals_only.1), (1, srs));
      let denied_payload = run(&[signals_srs.as_slice(), payload.as_slice()], srs);
      assert_eq!(
        (denied_payload.0, denied_payload.1, denied_payload.3),
        (1, srs, 0)
      );
      // SDK 0.36 commits the opaque capability flag before page weight exhaustion, so assert
      // repeatable refusal without claiming the refused page leaves the root untouched.
      let denied_repeat = run(&[signals_srs.as_slice(), payload.as_slice()], srs);
      assert_eq!(denied_payload.2, denied_repeat.2);

      let payload_then_signals = run(
        &[payload.as_slice(), signals_srs.as_slice()],
        payload_weight,
      );
      assert_eq!(
        (
          payload_then_signals.0,
          payload_then_signals.1,
          payload_then_signals.3
        ),
        (1, payload_weight, 2)
      );
      assert_eq!(payload_then_signals.2, payload_only.2);

      let first_suspend_only = run(&[signals_s.as_slice()], suspend);
      assert_eq!((first_suspend_only.0, first_suspend_only.1), (1, suspend));
      assert_ne!(first_suspend_only.2, baseline);
      let first_tag_later = run(&[signals_s.as_slice(), signals_r.as_slice()], suspend);
      assert_eq!((first_tag_later.0, first_tag_later.1), (1, suspend));
      assert_eq!(first_tag_later.2, first_suspend_only.2);

      let partial_prefix_control = run(&[signals_sr.as_slice()], sr);
      assert_eq!(
        (partial_prefix_control.0, partial_prefix_control.1),
        (1, sr)
      );
      let partial_first = run(&[signals_srs.as_slice()], sr);
      assert_eq!(
        (partial_first.0, partial_first.1, partial_first.3),
        (0, sr, 0)
      );
      assert_eq!(partial_first.2, baseline);
      // Suspend then Resume removes the empty channel row, so a successful control can
      // share the empty root; the processed-page count still distinguishes it.
      assert_eq!(partial_prefix_control.2, baseline);

      let later_limit = sr.checked_add(&suspend).unwrap();
      let later = run(&[signals_sr.as_slice(), signals_sr.as_slice()], later_limit);
      assert_eq!((later.0, later.1), (1, later_limit));
      assert_eq!(later.2, partial_prefix_control.2);

      assert_eq!(
        polkadot_sdk::sp_io::storage::root(crate::VERSION.state_version()),
        baseline
      );
      assert_rows(Some(head), true, true, true);
    });
  });
}

#[test]
fn authored_raw_sibling_signal_pages_are_meter_bounded() {
  use polkadot_sdk::cumulus_pallet_xcmp_queue::{ChannelSignal, WeightInfo};

  type X = <Runtime as polkadot_sdk::cumulus_pallet_xcmp_queue::Config>::WeightInfo;
  let suspend = X::suspend_channel();
  let resume = X::resume_channel();
  let two_tags = suspend.checked_add(&resume).unwrap();
  let three_tags = two_tags.checked_add(&suspend).unwrap();
  let signals = {
    let mut data = XcmpMessageFormat::Signals.encode();
    for tag in [
      ChannelSignal::Suspend,
      ChannelSignal::Resume,
      ChannelSignal::Suspend,
    ] {
      data.extend_from_slice(&tag.encode());
    }
    data
  };
  let four_tags = three_tags.checked_add(&resume).unwrap();
  let five_tags = three_tags.checked_add(&two_tags).unwrap();
  let six_tags = three_tags.checked_add(&three_tags).unwrap();
  let eight_tags = four_tags.checked_add(&four_tags).unwrap();
  let signals_four = {
    let mut data = XcmpMessageFormat::Signals.encode();
    for tag in [
      ChannelSignal::Suspend,
      ChannelSignal::Resume,
      ChannelSignal::Suspend,
      ChannelSignal::Resume,
    ] {
      data.extend_from_slice(&tag.encode());
    }
    data
  };
  let stored_status = || {
    let key =
      polkadot_sdk::frame_support::storage::storage_prefix(b"XcmpQueue", b"OutboundXcmpStatus");
    polkadot_sdk::sp_io::storage::get(&key)
      .map(|raw| {
        <Vec<(ParaId, u8, bool, u16, u16, u32, u32)> as codec::DecodeAll>::decode_all(&mut &raw[..])
          .expect("SDK outbound status")
      })
      .unwrap_or_default()
  };
  with_drain(|| {
    GuardSends::set(true);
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
    let head = MessageQueueChain::default().extend_downward(&notice).head();
    let binding = Some((1000, Some(head)));
    let one = author(
      genesis,
      &parent,
      1,
      context(&parent, 1, vec![notice], binding, head),
    );
    let two = author(
      one.post_state.clone(),
      &one.block.header,
      2,
      context(&one.block.header, 2, vec![], binding, head),
    );
    let egress = [(1000u32, Some(head))];
    let prepare = |limit: Option<Weight>| {
      let state = TestExternalities::new(two.post_state.clone()).execute_with(|| {
        assert_rows(Some(head), true, true, true);
        assert!(
          !stored_status()
            .iter()
            .any(|row| row.0 == ParaId::from(1000u32) || row.0 == ParaId::from(1001u32))
        );
        match limit {
          Some(limit) => parachain_system::ReservedXcmpWeightOverride::<Runtime>::put(limit),
          None => assert!(!parachain_system::ReservedXcmpWeightOverride::<Runtime>::exists()),
        }
        current_top_storage()
      });
      let mut parent = two.block.header.clone();
      parent.set_state_root(*parent_header_for(state.clone(), &[], 2).state_root());
      (state, parent)
    };
    for (expected_tags, limit, _ignored_row) in [
      (1u8, suspend, true),
      (2, two_tags, false),
      (3, three_tags, true),
    ] {
      let label = format!("{expected_tags}-tag meter arm");
      let (state, suspend_parent) = prepare(Some(limit));
      let packet_1000 = InboundHrmpMessage {
        sent_at: 3,
        data: signals.clone(),
      };
      let packet_1001 = InboundHrmpMessage {
        sent_at: 3,
        data: signals.clone(),
      };
      let chain_1000 = MessageQueueChain::default()
        .extend_hrmp(&packet_1000)
        .head();
      let three = author(
        state,
        &suspend_parent,
        3,
        context_with_peer_activity(
          &suspend_parent,
          3,
          vec![],
          &egress,
          head,
          &[(1000, packet_1000), (1001, packet_1001)],
        ),
      );
      TestExternalities::new(three.post_state.clone()).execute_with(|| {
        assert_eq!(
          parachain_system::ReservedXcmpWeightOverride::<Runtime>::get(),
          Some(limit),
          "{label}: the authored block keeps the finite meter override"
        );
        assert_rows(Some(head), true, true, true);
        let status = stored_status();
        let row_1000 = status
          .iter()
          .find(|row| row.0 == ParaId::from(1000u32))
          .map(|(_, state, signal, first, last, flags, bytes)| {
            (*state, *signal, *first, *last, *flags, *bytes)
          });
        if expected_tags == 3 {
          assert_eq!(
            row_1000,
            Some((1, false, 0, 0, 0, 0)),
            "{label}: the complete tag page commits"
          );
        } else {
          assert_eq!(
            row_1000, None,
            "{label}: the incomplete page rolls back transactionally"
          );
        }
        assert!(
          !status.iter().any(|row| row.0 == ParaId::from(1001u32)),
          "{label}: later raw page refuses with RetryPage rollback"
        );
        let heads = parachain_system::LastHrmpMqcHeads::<Runtime>::get();
        if expected_tags == 3 {
          assert_eq!(
            heads
              .get(&ParaId::from(1000u32))
              .map(MessageQueueChain::head),
            Some(chain_1000)
          );
        } else {
          assert!(
            !heads.contains_key(&ParaId::from(1000u32)),
            "{label}: refused page advances no MQC head"
          );
        }
        assert!(!heads.contains_key(&ParaId::from(1001u32)));
      });
    }
    let packet_four = InboundHrmpMessage {
      sent_at: 3,
      data: signals_four,
    };
    let chain_four = MessageQueueChain::default()
      .extend_hrmp(&packet_four)
      .head();
    let mut stock_mandatory = None;
    for (label, limit, expected_consumed, row_suspended, override_retained) in [
      (
        "stock production zero-proof meter",
        None,
        Weight::zero(),
        false,
        false,
      ),
      (
        "explicit four-tag RefTime with zero ProofSize meter",
        Some(Weight::from_parts(four_tags.ref_time(), 0)),
        Weight::zero(),
        false,
        true,
      ),
      (
        "four-tag meter with SDK page cap",
        Some(four_tags),
        three_tags,
        true,
        true,
      ),
    ] {
      let (state, parent) = prepare(limit);
      let three = author(
        state,
        &parent,
        3,
        context_with_peer_activity(
          &parent,
          3,
          vec![],
          &egress,
          head,
          &[(1000, packet_four.clone())],
        ),
      );
      let mandatory = TestExternalities::new(three.post_state.clone()).execute_with(|| {
        assert_eq!(
          parachain_system::ReservedXcmpWeightOverride::<Runtime>::get(),
          limit,
          "{label}: override state matches the authored arm"
        );
        assert_rows(Some(head), true, true, true);
        let status = stored_status();
        let row_1000 = status
          .iter()
          .find(|row| row.0 == ParaId::from(1000u32))
          .map(|(_, state, signal, first, last, flags, bytes)| {
            (*state, *signal, *first, *last, *flags, *bytes)
          });
        if row_suspended {
          assert_eq!(
            row_1000,
            Some((1, false, 0, 0, 0, 0)),
            "{label}: SDK page cap leaves the three-tag prefix"
          );
        } else {
          assert_eq!(row_1000, None, "{label}: zero tag weight commits nothing");
        }
        assert!(!status.iter().any(|row| row.0 == ParaId::from(1001u32)));
        let heads = parachain_system::LastHrmpMqcHeads::<Runtime>::get();
        if row_suspended {
          assert_eq!(
            heads
              .get(&ParaId::from(1000u32))
              .map(MessageQueueChain::head),
            Some(chain_four)
          );
        } else {
          assert!(!heads.contains_key(&ParaId::from(1000u32)));
        }
        assert!(!heads.contains_key(&ParaId::from(1001u32)));
        *System::block_weight().get(polkadot_sdk::frame_support::dispatch::DispatchClass::Mandatory)
      });
      if let Some(base) = stock_mandatory {
        assert_eq!(
          mandatory.checked_sub(&base).unwrap(),
          expected_consumed,
          "{label}: outer mandatory weight equals exact handler consumption"
        );
        if expected_consumed == three_tags {
          assert_ne!(
            mandatory.checked_sub(&base).unwrap(),
            four_tags,
            "{label}: SDK page cap drops the fourth tag despite four-tag meter"
          );
        }
      } else {
        assert_eq!(override_retained, false);
        assert_eq!(crate::configs::ReservedXcmpWeight::get().proof_size(), 0);
        assert!(four_tags.proof_size() > 0);
        assert!(four_tags.ref_time() > three_tags.ref_time());
        assert_eq!(
          polkadot_sdk::cumulus_pallet_xcmp_queue::MAX_SIGNALS_PER_PAGE,
          3
        );
        stock_mandatory = Some(mandatory);
      }
      assert_eq!(
        limit.is_some(),
        override_retained,
        "{label}: stock production arm has no override"
      );
    }
    let egress_two = [(1000u32, Some(head)), (1001u32, None)];
    let mut stock_two_mandatory = None;
    for (label, limit, expected_consumed, rows_suspended, both_heads) in [
      (
        "two-page stock zero-proof meter",
        None,
        Weight::zero(),
        false,
        false,
      ),
      (
        "two-page five-tag partial meter",
        Some(five_tags),
        five_tags,
        true,
        false,
      ),
      (
        "two-page six-tag meter funds both capped pages",
        Some(six_tags),
        six_tags,
        true,
        true,
      ),
    ] {
      let (state, parent) = prepare(limit);
      let three = author(
        state,
        &parent,
        3,
        context_with_peer_activity(
          &parent,
          3,
          vec![],
          &egress_two,
          head,
          &[(1000, packet_four.clone()), (1001, packet_four.clone())],
        ),
      );
      let mandatory = TestExternalities::new(three.post_state.clone()).execute_with(|| {
        assert_eq!(
          parachain_system::ReservedXcmpWeightOverride::<Runtime>::get(),
          limit,
          "{label}: override state matches the authored arm"
        );
        assert_eq!(
          peers().as_slice(),
          &[
            Peer {
              recipient: 1000.into(),
              pending: Some(head),
              ingested: true,
              executed: true,
              admitted: true,
            },
            Peer {
              recipient: 1001.into(),
              pending: None,
              ingested: false,
              executed: false,
              admitted: false,
            },
          ],
          "{label}: close row 1000 stays admitted and open peer 1001 remains unclosed"
        );
        let status = stored_status();
        let suspended = |peer: u32| {
          status.iter().find(|row| row.0 == ParaId::from(peer)).map(
            |(_, state, signal, first, last, flags, bytes)| {
              (*state, *signal, *first, *last, *flags, *bytes)
            },
          )
        };
        let expected_row = rows_suspended.then_some((1, false, 0, 0, 0, 0));
        assert_eq!(
          suspended(1000),
          expected_row,
          "{label}: sender 1000 row follows its capped prefix"
        );
        assert_eq!(
          suspended(1001),
          if rows_suspended && both_heads {
            expected_row
          } else {
            None
          },
          "{label}: sender 1001 either commits its capped prefix or rolls back"
        );
        assert!(
          !status
            .iter()
            .any(|row| row.0 != ParaId::from(1000u32) && row.0 != ParaId::from(1001u32)),
          "{label}: no unrelated peer rows"
        );
        let heads = parachain_system::LastHrmpMqcHeads::<Runtime>::get();
        if rows_suspended {
          assert_eq!(
            heads
              .get(&ParaId::from(1000u32))
              .map(MessageQueueChain::head),
            Some(chain_four),
            "{label}: sender 1000 MQC head"
          );
        } else {
          assert!(!heads.contains_key(&ParaId::from(1000u32)));
        }
        if both_heads {
          assert_eq!(
            heads
              .get(&ParaId::from(1001u32))
              .map(MessageQueueChain::head),
            Some(chain_four),
            "{label}: sender 1001 MQC head"
          );
        } else {
          assert!(
            !heads.contains_key(&ParaId::from(1001u32)),
            "{label}: sender 1001 remains unprocessed"
          );
        }
        *System::block_weight().get(polkadot_sdk::frame_support::dispatch::DispatchClass::Mandatory)
      });
      if let Some(base) = stock_two_mandatory {
        let delta = mandatory.checked_sub(&base).unwrap();
        assert_eq!(
          delta, expected_consumed,
          "{label}: outer mandatory weight equals exact handler consumption"
        );
        if expected_consumed == six_tags {
          assert_ne!(
            delta, eight_tags,
            "{label}: both fourth tags drop, so the eight-tag page total is not registered"
          );
        }
      } else {
        assert!(limit.is_none());
        stock_two_mandatory = Some(mandatory);
      }
    }
  });
}

#[test]
fn authored_arbitrary_raw_peer_signal_packets_cover_maximum_ingress_geometry() {
  use polkadot_sdk::cumulus_pallet_xcmp_queue::{ChannelSignal, MAX_SIGNALS_PER_PAGE, WeightInfo};

  type X = <Runtime as polkadot_sdk::cumulus_pallet_xcmp_queue::Config>::WeightInfo;
  let suspend = X::suspend_channel();
  let resume = X::resume_channel();
  let two_tags = suspend.checked_add(&resume).unwrap();
  let three_tags = two_tags.checked_add(&suspend).unwrap();
  let five_tags = three_tags.checked_add(&two_tags).unwrap();
  assert_eq!(MAX_SIGNALS_PER_PAGE, 3);
  let raw_packet = |resume_first: bool| {
    let tags = if resume_first {
      [
        ChannelSignal::Resume,
        ChannelSignal::Suspend,
        ChannelSignal::Resume,
      ]
    } else {
      [
        ChannelSignal::Suspend,
        ChannelSignal::Resume,
        ChannelSignal::Suspend,
      ]
    };
    let mut data = XcmpMessageFormat::Signals.encode();
    for tag in tags {
      data.extend_from_slice(&tag.encode());
    }
    data
  };
  assert_eq!(
    raw_packet(false).len(),
    4,
    "three signal tags plus the format byte match the four-byte boundary packet"
  );
  assert_eq!(
    raw_packet(true).len(),
    4,
    "both alternating phase packets keep the four-byte boundary"
  );
  let raw_peers = [1000u32, 1001, 1002, 1003];
  let packet_count = 8usize;
  let total_pages = raw_peers.len() * packet_count;
  let packets = (0..packet_count)
    .map(|page| InboundHrmpMessage {
      sent_at: 3,
      data: raw_packet(page % 2 == 1),
    })
    .collect::<Vec<_>>();
  let per_peer_chain = {
    let mut chain = MessageQueueChain::default();
    for packet in &packets {
      chain.extend_hrmp(packet);
    }
    chain.head()
  };
  let first_packet_chain = MessageQueueChain::default().extend_hrmp(&packets[0]).head();
  let opposite_phase = resume
    .checked_add(&suspend)
    .unwrap()
    .checked_add(&resume)
    .unwrap();
  let page_pair_weight = three_tags.checked_add(&opposite_phase).unwrap();
  let pair_count = u64::try_from(total_pages / 2).unwrap();
  let full_pages_weight = Weight::from_parts(
    page_pair_weight.ref_time().checked_mul(pair_count).unwrap(),
    page_pair_weight
      .proof_size()
      .checked_mul(pair_count)
      .unwrap(),
  );
  let stored_status = || {
    let key =
      polkadot_sdk::frame_support::storage::storage_prefix(b"XcmpQueue", b"OutboundXcmpStatus");
    polkadot_sdk::sp_io::storage::get(&key)
      .map(|raw| {
        <Vec<(ParaId, u8, bool, u16, u16, u32, u32)> as codec::DecodeAll>::decode_all(&mut &raw[..])
          .expect("SDK outbound status")
      })
      .unwrap_or_default()
  };
  let snapshot = || {
    (
      stored_status(),
      parachain_system::LastHrmpMqcHeads::<Runtime>::get()
        .into_iter()
        .map(|(peer, chain)| (peer, chain.head()))
        .collect::<Vec<_>>(),
      parachain_system::LastProcessedHrmpMessage::<Runtime>::get().map(|message| message.encode()),
      parachain_system::HrmpWatermark::<Runtime>::get(),
    )
  };

  with_drain(|| {
    GuardSends::set(true);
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
    let head = MessageQueueChain::default().extend_downward(&notice).head();
    let binding = Some((1000, Some(head)));
    let one = author(
      genesis,
      &parent,
      1,
      context(&parent, 1, vec![notice], binding, head),
    );
    let two = author(
      one.post_state.clone(),
      &one.block.header,
      2,
      context(&one.block.header, 2, vec![], binding, head),
    );
    let egress = [
      (1000u32, Some(head)),
      (1001u32, None),
      (1002u32, None),
      (1003u32, None),
    ];
    let prepare = |limit: Option<Weight>| {
      let state = TestExternalities::new(two.post_state.clone()).execute_with(|| {
        assert_rows(Some(head), true, true, true);
        assert!(stored_status().is_empty());
        match limit {
          Some(limit) => parachain_system::ReservedXcmpWeightOverride::<Runtime>::put(limit),
          None => assert!(!parachain_system::ReservedXcmpWeightOverride::<Runtime>::exists()),
        }
        current_top_storage()
      });
      let mut parent = two.block.header.clone();
      parent.set_state_root(*parent_header_for(state.clone(), &[], 2).state_root());
      (state, parent)
    };
    let inbound = raw_peers
      .iter()
      .map(|peer| (*peer, packets.clone()))
      .collect::<Vec<_>>();
    let mut stock_mandatory = None;
    let mut three_snapshot = None;
    let mut five_snapshot = None;
    for (label, limit, expected_consumed, all_peers) in [
      (
        "32-packet stock zero-proof meter",
        None,
        Weight::zero(),
        false,
      ),
      (
        "32-packet three-tag first-page meter",
        Some(three_tags),
        three_tags,
        false,
      ),
      (
        "32-packet five-tag rollback meter",
        Some(five_tags),
        five_tags,
        false,
      ),
      (
        "32-packet full three-tag-per-page meter",
        Some(full_pages_weight),
        full_pages_weight,
        true,
      ),
    ] {
      let (state, parent) = prepare(limit);
      let three = author(
        state,
        &parent,
        3,
        context_with_peer_packets_for_para(
          &parent,
          3,
          crate::PARACHAIN_ID.into(),
          vec![],
          &egress,
          head,
          &inbound,
        ),
      );
      TestExternalities::new(three.post_state.clone()).execute_with(|| {
        assert_eq!(
          parachain_system::ReservedXcmpWeightOverride::<Runtime>::get(),
          limit,
          "{label}: override state matches the authored arm"
        );
        assert_eq!(
          peers().as_slice(),
          &[
            Peer {
              recipient: 1000.into(),
              pending: Some(head),
              ingested: true,
              executed: true,
              admitted: true,
            },
            Peer {
              recipient: 1001.into(),
              pending: None,
              ingested: false,
              executed: false,
              admitted: false,
            },
            Peer {
              recipient: 1002.into(),
              pending: None,
              ingested: false,
              executed: false,
              admitted: false,
            },
            Peer {
              recipient: 1003.into(),
              pending: None,
              ingested: false,
              executed: false,
              admitted: false,
            },
          ],
          "{label}: close row 1000 stays admitted while the three open peers remain unclosed"
        );
        let status = stored_status();
        let heads = parachain_system::LastHrmpMqcHeads::<Runtime>::get();
        let mandatory = *System::block_weight()
          .get(polkadot_sdk::frame_support::dispatch::DispatchClass::Mandatory);
        let expected_row = (1, false, 0, 0, 0, 0);
        if all_peers {
          assert!(
            status.is_empty(),
            "{label}: alternating 24-tag streams return every raw peer row to empty"
          );
          assert_eq!(heads.len(), raw_peers.len());
          for peer in raw_peers {
            assert_eq!(
              heads.get(&ParaId::from(peer)).map(MessageQueueChain::head),
              Some(per_peer_chain),
              "{label}: peer {peer} advances through all eight raw packets"
            );
          }
        } else if limit.is_none() {
          assert!(
            status.is_empty(),
            "{label}: stock zero-proof commits no status"
          );
          assert!(
            heads.is_empty(),
            "{label}: stock zero-proof advances no MQC head"
          );
        } else {
          let expected_status = vec![(
            ParaId::from(raw_peers[0]),
            expected_row.0,
            expected_row.1,
            expected_row.2,
            expected_row.3,
            expected_row.4,
            expected_row.5,
          )];
          assert_eq!(
            status, expected_status,
            "{label}: only the first complete page commits and no arbitrary peer row leaks"
          );
          assert_eq!(
            heads.len(),
            1,
            "{label}: the first complete page advances one Relay MQC head"
          );
          assert_eq!(
            heads
              .get(&ParaId::from(raw_peers[0]))
              .map(MessageQueueChain::head),
            Some(first_packet_chain),
            "{label}: first arbitrary peer MQC head equals its first packet chain"
          );
        }
        if let Some(base) = stock_mandatory {
          assert_eq!(
            mandatory.checked_sub(&base).unwrap(),
            expected_consumed,
            "{label}: outer mandatory weight equals exact handler consumption"
          );
        } else {
          assert!(limit.is_none());
          assert_eq!(crate::configs::ReservedXcmpWeight::get().proof_size(), 0);
          assert!(three_tags.proof_size() > 0);
          stock_mandatory = Some(mandatory);
        }
        if limit == Some(three_tags) {
          three_snapshot = Some(snapshot());
        } else if limit == Some(five_tags) {
          five_snapshot = Some(snapshot());
        }
      });
    }
    assert_eq!(
      three_snapshot, five_snapshot,
      "the five-tag arm's second page rolls back completely and leaves the three-tag first-page root"
    );
  });
}

#[test]
fn stock_zero_proof_signal_page_is_refused_without_advancing_mqc() {
  use polkadot_sdk::cumulus_pallet_xcmp_queue::{ChannelSignal, MAX_SIGNALS_PER_PAGE, WeightInfo};

  type X = <Runtime as polkadot_sdk::cumulus_pallet_xcmp_queue::Config>::WeightInfo;
  let suspend = X::suspend_channel();
  let resume = X::resume_channel();
  let three_tags = suspend
    .checked_add(&resume)
    .unwrap()
    .checked_add(&suspend)
    .unwrap();
  assert_eq!(MAX_SIGNALS_PER_PAGE, 3);
  assert_eq!(crate::configs::ReservedXcmpWeight::get().proof_size(), 0);
  assert!(suspend.proof_size() > 0 && resume.proof_size() > 0);
  let signals = {
    let mut data = XcmpMessageFormat::Signals.encode();
    for tag in [
      ChannelSignal::Suspend,
      ChannelSignal::Resume,
      ChannelSignal::Suspend,
      ChannelSignal::Resume,
    ] {
      data.extend_from_slice(&tag.encode());
    }
    data
  };
  let stored_status = || {
    let key =
      polkadot_sdk::frame_support::storage::storage_prefix(b"XcmpQueue", b"OutboundXcmpStatus");
    polkadot_sdk::sp_io::storage::get(&key)
      .map(|raw| {
        <Vec<(ParaId, u8, bool, u16, u16, u32, u32)> as codec::DecodeAll>::decode_all(&mut &raw[..])
          .expect("SDK outbound status")
      })
      .unwrap_or_default()
  };
  with_drain(|| {
    GuardSends::set(true);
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
    let head = MessageQueueChain::default().extend_downward(&notice).head();
    let binding = Some((1000, Some(head)));
    let one = author(
      genesis,
      &parent,
      1,
      context(&parent, 1, vec![notice], binding, head),
    );
    let two = author(
      one.post_state.clone(),
      &one.block.header,
      2,
      context(&one.block.header, 2, vec![], binding, head),
    );
    let egress = [(1000u32, Some(head))];
    let packet = InboundHrmpMessage {
      sent_at: 3,
      data: signals,
    };
    let chain = MessageQueueChain::default().extend_hrmp(&packet).head();
    let accepted = author(
      two.post_state.clone(),
      &two.block.header,
      3,
      context_with_peer_activity(
        &two.block.header,
        3,
        vec![],
        &egress,
        head,
        &[(1000, packet.clone())],
      ),
    );
    let stock_mandatory = TestExternalities::new(accepted.post_state.clone()).execute_with(|| {
      assert!(!parachain_system::ReservedXcmpWeightOverride::<Runtime>::exists());
      assert_eq!(crate::configs::ReservedXcmpWeight::get().proof_size(), 0);
      assert_rows(Some(head), true, true, true);
      assert!(
        stored_status().is_empty(),
        "stock zero-proof meter refuses before status mutation"
      );
      let heads = parachain_system::LastHrmpMqcHeads::<Runtime>::get();
      assert!(
        heads.get(&ParaId::from(1000u32)).is_none(),
        "the refused page advances no local MQC head"
      );
      *System::block_weight().get(polkadot_sdk::frame_support::dispatch::DispatchClass::Mandatory)
    });
    let state = TestExternalities::new(two.post_state.clone()).execute_with(|| {
      assert_rows(Some(head), true, true, true);
      assert!(stored_status().is_empty());
      parachain_system::ReservedXcmpWeightOverride::<Runtime>::put(three_tags);
      current_top_storage()
    });
    let mut full_parent = two.block.header.clone();
    full_parent.set_state_root(*parent_header_for(state.clone(), &[], 2).state_root());
    let full = author(
      state,
      &full_parent,
      3,
      context_with_peer_activity(
        &full_parent,
        3,
        vec![],
        &egress,
        head,
        &[(1000, packet.clone())],
      ),
    );
    let full_mandatory = TestExternalities::new(full.post_state.clone()).execute_with(|| {
      assert_eq!(
        parachain_system::ReservedXcmpWeightOverride::<Runtime>::get(),
        Some(three_tags)
      );
      assert_rows(Some(head), true, true, true);
      assert_eq!(
        stored_status(),
        vec![(ParaId::from(1000u32), 1, false, 0, 0, 0, 0)]
      );
      let heads = parachain_system::LastHrmpMqcHeads::<Runtime>::get();
      assert_eq!(
        heads
          .get(&ParaId::from(1000u32))
          .map(MessageQueueChain::head),
        Some(chain)
      );
      *System::block_weight().get(polkadot_sdk::frame_support::dispatch::DispatchClass::Mandatory)
    });
    assert_eq!(
      full_mandatory.checked_sub(&stock_mandatory).unwrap(),
      three_tags,
      "the full-meter reference registers exactly three tags above stock zero-proof risk"
    );
    let wrong = H256::repeat_byte(0x5a);
    assert_ne!(wrong, chain);
    let rejected = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
      author(
        two.post_state.clone(),
        &two.block.header,
        3,
        context_with_peer_activity_and_relay_mqc(
          &two.block.header,
          3,
          vec![],
          &egress,
          head,
          &[(1000, packet)],
          Some(wrong),
        ),
      )
    }));
    let failure = match rejected {
      Ok(_) => panic!("mismatched Relay MQC head must be rejected"),
      Err(failure) => failure,
    };
    let message = failure
      .downcast_ref::<&str>()
      .copied()
      .or_else(|| failure.downcast_ref::<String>().map(String::as_str))
      .unwrap_or("<non-string panic>");
    assert!(
      message.contains("HRMP head mismatch"),
      "unexpected Relay MQC rejection: {message}"
    );
  });
}

fn response_sender_blocks(
  prior: H256,
  notice: InboundDownwardMessage,
  final_head: H256,
) -> Vec<Vec<u8>> {
  let response_para = ParaId::from(1000u32);
  let peer = 2000u32;
  let mut genesis = genesis_storage_for_para_id(1000);
  genesis.top.insert(
    parachain_system::LastDmqMqcHead::<Runtime>::hashed_key().to_vec(),
    MessageQueueChain::new(prior).encode(),
  );
  TestExternalities::new(genesis.clone()).execute_with(|| {
    assert_eq!(crate::ParachainInfo::parachain_id(), response_para);
    assert_ne!(
      crate::ParachainInfo::parachain_id(),
      ParaId::from(crate::PARACHAIN_ID)
    );
  });
  let initial_parent = parent_header_for(genesis.clone(), &[], 0);
  let egress = [(peer, Some(final_head))];
  let one = author(
    genesis,
    &initial_parent,
    1,
    context_with_peer_activity_for_para(
      &initial_parent,
      1,
      response_para,
      vec![notice],
      &egress,
      final_head,
      &[],
    ),
  );
  let two = author(
    one.post_state.clone(),
    &one.block.header,
    2,
    context_with_peer_activity_for_para(
      &one.block.header,
      2,
      response_para,
      vec![],
      &egress,
      final_head,
      &[],
    ),
  );
  TestExternalities::new(two.post_state.clone()).execute_with(|| {
    assert_eq!(crate::ParachainInfo::parachain_id(), response_para);
    assert_eq!(
      parachain_system::LastDmqMqcHead::<Runtime>::get().head(),
      final_head
    );
    assert_eq!(
      parachain_system::PendingUpwardMessages::<Runtime>::get().len(),
      1
    );
    let info = crate::ParachainSystem::collect_collation_info(&two.block.header);
    assert!(info.upward_messages.is_empty());
    assert!(info.horizontal_messages.is_empty());
  });
  let three = author(
    two.post_state,
    &two.block.header,
    3,
    context_with_peer_activity_for_para(
      &two.block.header,
      3,
      response_para,
      vec![],
      &egress,
      final_head,
      &[],
    ),
  );
  TestExternalities::new(three.post_state).execute_with(|| {
    let info = crate::ParachainSystem::collect_collation_info(&three.block.header);
    assert!(info.horizontal_messages.is_empty());
    assert_eq!(info.upward_messages.len(), 1);
    let expected = (*b"DEOSHACK", peer, final_head).encode();
    assert_eq!(info.upward_messages[0], expected);
    assert!(parachain_system::PendingUpwardMessages::<Runtime>::get().is_empty());
    info.upward_messages
  })
}

#[test]
fn response_sender_runtime_para_1000_emits_exact_upward_ack_for_2000() {
  let notice = InboundDownwardMessage {
    sent_at: 1,
    msg: VersionedXcm::from(Xcm::<()>(vec![HrmpChannelClosing {
      initiator: 2000,
      sender: 1000,
      recipient: 2000,
    }]))
    .encode(),
  };
  let prior = H256::default();
  let head = MessageQueueChain::new(prior)
    .extend_downward(&notice)
    .head();
  with_drain(|| {
    let emitted = response_sender_blocks(prior, notice, head);
    assert_eq!(emitted, vec![(*b"DEOSHACK", 2000u32, head).encode()]);
  });
}

#[test]
#[ignore = "driven by research relay response inclusion link"]
fn relay_sender_link_emits_response_collation_output() {
  let input =
    std::env::var_os("DEOS_RELAY_RESPONSE_LINK_IN").expect("relay response witness input");
  let output =
    std::env::var_os("DEOS_RELAY_RESPONSE_LINK_OUT").expect("sender response output path");
  let raw = std::fs::read(input).expect("read relay response witness");
  let (prior, sent_at, body, final_head): (H256, u32, Vec<u8>, H256) =
    codec::Decode::decode(&mut &raw[..]).expect("decode relay response witness");
  let notice = InboundDownwardMessage { sent_at, msg: body };
  with_drain(|| {
    let emitted = response_sender_blocks(prior, notice, final_head);
    assert_eq!(emitted.len(), 1);
    std::fs::write(output, emitted.encode()).expect("write sender response output");
  });
}

fn response_sender_horizontal_fixture(
  prior: H256,
  notice: InboundDownwardMessage,
  final_head: H256,
  resume: bool,
) -> Vec<polkadot_sdk::cumulus_primitives_core::OutboundHrmpMessage> {
  use crate::tests::production_block_replay::automatic_mq::channel_snapshot::opaque_hrmp_packet;
  use polkadot_sdk::{
    cumulus_pallet_xcmp_queue::{ChannelSignal, InboundXcmpSuspended, WeightInfoExt},
    frame_support::traits::BatchFootprint,
  };

  type X = <Runtime as polkadot_sdk::cumulus_pallet_xcmp_queue::Config>::WeightInfo;
  let response_para = ParaId::from(1000u32);
  let peer = 2000u32;
  let peer_id = ParaId::from(peer);
  let body = vec![0u8; 60_000];
  let allowance = X::uncached_enqueue_xcmp_messages()
    + X::enqueue_xcmp_messages(
      0,
      &BatchFootprint {
        msgs_count: 2,
        size_in_bytes: body.len() * 2,
        new_pages_count: 2,
      },
      true,
    );
  let mut genesis = genesis_storage_for_para_id(1000);
  genesis.top.insert(
    parachain_system::LastDmqMqcHead::<Runtime>::hashed_key().to_vec(),
    MessageQueueChain::new(prior).encode(),
  );
  let initial_parent = parent_header_for(genesis.clone(), &[], 0);
  let egress = [(peer, Some(final_head))];
  let one = author(
    genesis,
    &initial_parent,
    1,
    context_with_peer_activity_for_para(
      &initial_parent,
      1,
      response_para,
      vec![notice],
      &egress,
      final_head,
      &[],
    ),
  );
  let two = author(
    one.post_state.clone(),
    &one.block.header,
    2,
    context_with_peer_activity_for_para(
      &one.block.header,
      2,
      response_para,
      vec![],
      &egress,
      final_head,
      &[],
    ),
  );
  let suspend_state = TestExternalities::new(two.post_state.clone()).execute_with(|| {
    assert_eq!(
      peers().as_slice(),
      &[Peer {
        recipient: peer_id,
        pending: Some(final_head),
        ingested: true,
        executed: true,
        admitted: true,
      }]
    );
    assert_ok!(crate::XcmpQueue::update_resume_threshold(
      RuntimeOrigin::root(),
      1
    ));
    assert_ok!(crate::XcmpQueue::update_suspend_threshold(
      RuntimeOrigin::root(),
      2
    ));
    parachain_system::ReservedXcmpWeightOverride::<Runtime>::put(allowance);
    current_top_storage()
  });
  let mut suspend_parent = two.block.header.clone();
  suspend_parent.set_state_root(*parent_header_for(suspend_state.clone(), &[], 2).state_root());
  let inbound = opaque_hrmp_packet(3, [body.as_slice(), body.as_slice()]);
  let three = author(
    suspend_state,
    &suspend_parent,
    3,
    context_with_peer_activity_for_para(
      &suspend_parent,
      3,
      response_para,
      vec![],
      &egress,
      final_head,
      &[(peer, inbound)],
    ),
  );
  if !resume {
    return TestExternalities::new(three.post_state).execute_with(|| {
      assert_eq!(crate::ParachainInfo::parachain_id(), response_para);
      assert_eq!(
        peers().as_slice(),
        &[Peer {
          recipient: peer_id,
          pending: Some(final_head),
          ingested: true,
          executed: true,
          admitted: true,
        }]
      );
      assert!(InboundXcmpSuspended::<Runtime>::get().contains(&peer_id));
      let info = crate::ParachainSystem::collect_collation_info(&three.block.header);
      assert_eq!(
        info.horizontal_messages,
        vec![polkadot_sdk::cumulus_primitives_core::OutboundHrmpMessage {
          recipient: peer_id,
          data: (XcmpMessageFormat::Signals, ChannelSignal::Suspend).encode(),
        }]
      );
      info.horizontal_messages
    });
  }
  let four = author(
    three.post_state,
    &three.block.header,
    4,
    context_with_peer_activity_for_para(
      &three.block.header,
      4,
      response_para,
      vec![],
      &egress,
      final_head,
      &[],
    ),
  );
  TestExternalities::new(four.post_state).execute_with(|| {
    assert_eq!(crate::ParachainInfo::parachain_id(), response_para);
    assert_eq!(
      peers().as_slice(),
      &[Peer {
        recipient: peer_id,
        pending: Some(final_head),
        ingested: true,
        executed: true,
        admitted: true,
      }]
    );
    assert!(!InboundXcmpSuspended::<Runtime>::get().contains(&peer_id));
    let info = crate::ParachainSystem::collect_collation_info(&four.block.header);
    assert_eq!(
      info.horizontal_messages,
      vec![polkadot_sdk::cumulus_primitives_core::OutboundHrmpMessage {
        recipient: peer_id,
        data: (XcmpMessageFormat::Signals, ChannelSignal::Resume).encode(),
      }]
    );
    assert!(info.upward_messages.is_empty());
    assert!(parachain_system::PendingUpwardMessages::<Runtime>::get().is_empty());
    info.horizontal_messages
  })
}

#[test]
fn response_sender_runtime_para_1000_emits_exact_horizontal_pages_for_2000() {
  use polkadot_sdk::cumulus_pallet_xcmp_queue::ChannelSignal;
  let notice = InboundDownwardMessage {
    sent_at: 1,
    msg: VersionedXcm::from(Xcm::<()>(vec![HrmpChannelClosing {
      initiator: 2000,
      sender: 1000,
      recipient: 2000,
    }]))
    .encode(),
  };
  let prior = H256::default();
  let head = MessageQueueChain::new(prior)
    .extend_downward(&notice)
    .head();
  with_drain(|| {
    GuardSends::set(true);
    let suspend = response_sender_horizontal_fixture(prior, notice.clone(), head, false);
    let resume = response_sender_horizontal_fixture(prior, notice, head, true);
    let expected = |signal| {
      vec![polkadot_sdk::cumulus_primitives_core::OutboundHrmpMessage {
        recipient: 2000.into(),
        data: (XcmpMessageFormat::Signals, signal).encode(),
      }]
    };
    assert_eq!(suspend, expected(ChannelSignal::Suspend));
    assert_eq!(resume, expected(ChannelSignal::Resume));
  });
}

fn run_response_horizontal_fixture(input_env: &str, output_env: &str, resume: bool) {
  let input = std::env::var_os(input_env).expect("relay response witness input");
  let output = std::env::var_os(output_env).expect("sender response horizontal output path");
  let raw = std::fs::read(input).expect("read relay response witness");
  let (prior, sent_at, body, final_head): (H256, u32, Vec<u8>, H256) =
    codec::Decode::decode(&mut &raw[..]).expect("decode relay response witness");
  let notice = InboundDownwardMessage { sent_at, msg: body };
  with_drain(|| {
    GuardSends::set(true);
    let emitted = response_sender_horizontal_fixture(prior, notice, final_head, resume);
    std::fs::write(output, emitted.encode()).expect("write sender response horizontal output");
  });
}

#[test]
#[ignore = "driven by research relay response horizontal inclusion link"]
fn relay_sender_link_emits_response_horizontal_suspend() {
  run_response_horizontal_fixture(
    "DEOS_RELAY_RESPONSE_LINK_IN",
    "DEOS_RELAY_RESPONSE_LINK_HORIZONTAL_OUT",
    false,
  );
}

#[test]
#[ignore = "driven by research relay response horizontal resume inclusion link"]
fn relay_sender_link_emits_response_horizontal_resume() {
  run_response_horizontal_fixture(
    "DEOS_RELAY_RESPONSE_LINK_IN",
    "DEOS_RELAY_RESPONSE_LINK_RESUME_OUT",
    true,
  );
}

#[test]
fn response_sender_runtime_para_1000_emits_exact_horizontal_multi_peer_pages_for_2000_and_2001() {
  use polkadot_sdk::cumulus_pallet_xcmp_queue::ChannelSignal;
  let notice = InboundDownwardMessage {
    sent_at: 1,
    msg: VersionedXcm::from(Xcm::<()>(vec![HrmpChannelClosing {
      initiator: 2000,
      sender: 1000,
      recipient: 2000,
    }]))
    .encode(),
  };
  let prior = H256::default();
  let head = MessageQueueChain::new(prior)
    .extend_downward(&notice)
    .head();
  with_drain(|| {
    GuardSends::set(true);
    let pages =
      horizontal_multi_peer_fixture(ParaId::from(1000u32), &[2000, 2001], prior, notice, head);
    let suspend = (XcmpMessageFormat::Signals, ChannelSignal::Suspend).encode();
    assert_eq!(
      pages,
      vec![
        polkadot_sdk::cumulus_primitives_core::OutboundHrmpMessage {
          recipient: ParaId::from(2000u32),
          data: suspend.clone(),
        },
        polkadot_sdk::cumulus_primitives_core::OutboundHrmpMessage {
          recipient: ParaId::from(2001u32),
          data: suspend,
        },
      ]
    );
  });
}

#[test]
fn response_sender_runtime_para_1000_emits_exact_horizontal_four_peer_pages_for_2000_through_2003()
{
  use polkadot_sdk::cumulus_pallet_xcmp_queue::ChannelSignal;
  let notice = InboundDownwardMessage {
    sent_at: 1,
    msg: VersionedXcm::from(Xcm::<()>(vec![HrmpChannelClosing {
      initiator: 2000,
      sender: 1000,
      recipient: 2000,
    }]))
    .encode(),
  };
  let prior = H256::default();
  let head = MessageQueueChain::new(prior)
    .extend_downward(&notice)
    .head();
  with_drain(|| {
    GuardSends::set(true);
    let pages = horizontal_multi_peer_fixture(
      ParaId::from(1000u32),
      &[2000, 2001, 2002, 2003],
      prior,
      notice,
      head,
    );
    let suspend = (XcmpMessageFormat::Signals, ChannelSignal::Suspend).encode();
    let expected: Vec<_> = (2000u32..=2003)
      .map(
        |recipient| polkadot_sdk::cumulus_primitives_core::OutboundHrmpMessage {
          recipient: ParaId::from(recipient),
          data: suspend.clone(),
        },
      )
      .collect();
    assert_eq!(pages, expected);
  });
}
