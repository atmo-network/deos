//! Diagnostic ingress allowance only; the Executive and old MQ service remain stock.
use super::*;
use crate::tests::production_block_replay::automatic_mq::channel_snapshot::{
  RelayQueues, context_with_sibling_packets,
};
use polkadot_sdk::{
  cumulus_pallet_xcmp_queue::WeightInfoExt, frame_support::traits::BatchFootprint,
};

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

fn processed(peer: u32) -> Vec<[u8; 32]> {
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
        (origin == sibling(peer)).then_some(id.0)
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

#[test]
fn mixed_reward_expiry_with_cold_and_ready_tail_xcmp_in_one_context() {
  type X = <Runtime as polkadot_sdk::cumulus_pallet_xcmp_queue::Config>::WeightInfo;
  type Page = <Runtime as polkadot_sdk::cumulus_pallet_xcmp_queue::Config>::MaxInboundPageSize;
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
  let tail_access = X::enqueue_xcmp_page_access(Page::get(), true);
  let allowance =
    bootstrap * 2 + tail_access + publication(&cold_body, 1) + publication(&warm_body, 0);
  assert!(tail_access.proof_size() > 0);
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
    parachain_system::ReservedXcmpWeightOverride::<Runtime>::put(allowance);
    System::reset_events();
    let keys = Governance::expiry_bucket(due)
      .iter()
      .map(|touch| WinningVoteWindows::<Runtime>::hashed_key_for(touch.domain, &touch.account))
      .collect::<Vec<_>>();
    assert_eq!(keys.iter().collect::<BTreeSet<_>>().len(), 512);
    (current_top_storage(), keys, Balances::free_balance(&bob))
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
  let mut queues = RelayQueues::default();
  let data = context_with_sibling_packets(
    &parent,
    due,
    vec![],
    &[(WARM, &warm_body), (COLD, &cold_body)],
    &mut queues,
    peers,
  );
  let authored = author(pre, &parent, due, data);
  let RuntimeCall::ParachainSystem(parachain_system::Call::set_validation_data {
    inbound_messages_data,
    ..
  }) = &authored.block.extrinsics[0].function
  else {
    panic!("expected relay context first");
  };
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
    assert_eq!(processed(WARM), [old_head]);
    assert_custody(WARM, &[&second]);
    assert_custody(COLD, &[]);
  });
  let check_heads = |queues: &RelayQueues| {
    let stored = parachain_system::LastHrmpMqcHeads::<Runtime>::get();
    for peer in peers {
      let para = para_id(*peer);
      assert_eq!(stored[&para].head(), queues.horizontal[&para].head());
    }
  };
  let mut last_balance = TestExternalities::new(authored.post_state.clone()).execute_with(|| {
    check_heads(&queues);
    assert_eq!(processed(WARM), [old_head]);
    assert!(processed(COLD).is_empty());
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
  assert_import_from_serialized_witness(&authored, &parent, &keys, "xcmp-cold-tail");
  let mut parent = authored.block.header;
  let mut state = authored.post_state;
  // Two successor checks: one drains the old tail and both arrivals; one detects duplicates.
  for number in due + 1..=due + 2 {
    let data = context_with_sibling_packets(&parent, number, vec![], &[], &mut queues, peers);
    let next = author(state, &parent, number, data);
    last_balance = TestExternalities::new(next.post_state.clone()).execute_with(|| {
      check_heads(&queues);
      let balance = Balances::free_balance(&bob);
      if number == due + 1 {
        assert_eq!(processed(WARM), [old_tail, warm_id]);
        assert_eq!(processed(COLD), [cold_id]);
        assert!(balance > last_balance && balance - last_balance <= amount * 3);
      } else {
        assert!(processed(WARM).is_empty() && processed(COLD).is_empty());
        assert_eq!(balance, last_balance);
      }
      assert_custody(WARM, &[]);
      assert_custody(COLD, &[]);
      balance
    });
    assert_import_from_serialized_witness(&next, &parent, &[], "xcmp-cold-tail");
    parent = next.block.header;
    state = next.post_state;
  }
  println!(
    "REWARD_EXPIRY_XCMP_MIXED stockMq={stock_mq:?} diagnosticIngress={allowance:?} bootstrap={bootstrap:?} readyTailAccess={tail_access:?}"
  );
}
