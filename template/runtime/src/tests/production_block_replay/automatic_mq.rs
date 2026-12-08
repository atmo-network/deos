//! Automatic service from ready MQ custody; this does not exercise sibling HRMP ingress.
use super::*;
use cumulus_primitives_parachain_inherent::MessageQueueChain;
use polkadot_sdk::{
  cumulus_primitives_core::{AggregateMessageOrigin, InboundDownwardMessage, ParaId},
  frame_support::traits::{EnqueueMessage, QueueFootprintQuery},
  pallet_message_queue::{Config, WeightInfo},
  polkadot_parachain_primitives::primitives::Sibling,
  sp_runtime::traits::AccountIdConversion,
  staging_xcm::{VersionedXcm, latest::prelude::*},
  staging_xcm_executor::traits::WeightBounds,
};

#[path = "automatic_mq/channel_snapshot.rs"]
mod channel_snapshot;
#[path = "automatic_mq/governance_calendar.rs"]
mod governance_calendar;
#[path = "automatic_mq/reward_expiry.rs"]
mod reward_expiry;

fn subscription(query_id: u64) -> Xcm<RuntimeCall> {
  Xcm::<RuntimeCall>(vec![
    UnpaidExecution {
      weight_limit: Unlimited,
      check_origin: None,
    },
    SubscribeVersion {
      query_id,
      max_response_weight: Weight::zero(),
    },
    UnsubscribeVersion,
  ])
}

fn sized_message(index: u8, bytes: usize) -> InboundDownwardMessage {
  // Ordinary typed XCM. The uninvoked error handler carries inert bytes; no runtime call or padding after SCALE.
  let encode = |n| {
    VersionedXcm::from(Xcm::<RuntimeCall>(vec![
      UnpaidExecution {
        weight_limit: Unlimited,
        check_origin: None,
      },
      SetErrorHandler(Xcm(vec![ExpectPallet {
        index: 0,
        name: vec![b'x'; n],
        module_name: vec![],
        crate_major: 0,
        min_crate_minor: 0,
      }])),
      SetTopic([index; 32]),
    ]))
    .encode()
  };
  let overhead = encode(bytes - 128).len() - (bytes - 128);
  let msg = encode(bytes - overhead);
  assert_eq!(msg.len(), bytes);
  InboundDownwardMessage { sent_at: 2, msg }
}

fn paid_transfer(amount: crate::Balance, bob: &crate::AccountId) -> ([u8; 32], Xcm<RuntimeCall>) {
  let mut topic = [0; 32];
  topic[..4].copy_from_slice(&1000u32.to_le_bytes());
  topic[4] = 1;
  let paid = Xcm::<RuntimeCall>(vec![
    WithdrawAsset((Here, amount).into()),
    BuyExecution {
      fees: (Here, amount).into(),
      weight_limit: Unlimited,
    },
    RefundSurplus,
    DepositAsset {
      assets: Wild(All),
      beneficiary: Location::new(
        0,
        [AccountId32 {
          network: None,
          id: bob.clone().into(),
        }],
      ),
    },
    SetTopic(topic),
  ]);
  (topic, paid)
}

fn pad_paid_head(program: &mut Xcm<RuntimeCall>) {
  // Straight-line, paid execution: vary the declared head cost without dispatching a call.
  const HEAD_INSTRUCTIONS: usize = 100;
  let padding = HEAD_INSTRUCTIONS - program.0.len();
  drop(
    program
      .0
      .splice(2..2, std::iter::repeat_n(ClearError, padding)),
  );
}

fn single_head_control() -> Weight {
  type W = <Runtime as Config>::WeightInfo;
  // MQ53 deducts these charges before classifying a head as permanently overweight.
  W::bump_service_head()
    + W::service_queue_base()
    + W::ready_ring_unknit()
    + W::service_page_base_completion().max(W::service_page_base_no_completion())
    + W::service_page_item()
}

#[test]
fn ready_parent_and_paid_sibling_execute_at_stock_mq_budget() {
  type Weigher = <Runtime as polkadot_sdk::pallet_xcm::Config>::Weigher;
  let signer = polkadot_sdk::sp_keyring::Sr25519Keyring::Alice.pair();
  let bob = polkadot_sdk::sp_keyring::Sr25519Keyring::Bob.to_account_id();
  let para = ParaId::from(1000u32);
  let sibling = AggregateMessageOrigin::Sibling(para);
  let amount = 10_000 * crate::EXISTENTIAL_DEPOSIT;
  let mut parent_program = subscription(1);
  let (topic, mut paid) = paid_transfer(amount, &bob);
  let cap = crate::configs::MessageQueueServiceWeight::get()
    .checked_sub(&single_head_control())
    .unwrap();
  let parent_required = Weigher::weight(&mut parent_program, Weight::MAX).unwrap();
  let paid_required = Weigher::weight(&mut paid, Weight::MAX).unwrap();
  assert!(parent_required.all_lte(cap) && paid_required.all_lte(cap));
  assert!(
    paid_required.any_gt(parent_required),
    "a Parent-sized service budget must not stand in for sibling eligibility"
  );
  let parent_msg = InboundDownwardMessage {
    sent_at: 1,
    msg: VersionedXcm::from(parent_program).encode(),
  };
  let parent_id = polkadot_sdk::sp_io::hashing::blake2_256(&parent_msg.msg);
  let paid = VersionedXcm::from(paid).encode();
  let mut dmq = MessageQueueChain::default();
  dmq.extend_downward(&parent_msg);
  let author = |storage, header: &Header, number, message: Option<InboundDownwardMessage>| {
    let mut data = inherent_data_for(header, number);
    let mut context = data
      .get_data::<ParachainInherentData>(&INHERENT_IDENTIFIER)
      .unwrap()
      .unwrap();
    context.downward_messages = message.into_iter().collect();
    let builder = RelayStateSproofBuilder {
      para_id: crate::PARACHAIN_ID.into(),
      current_slot: u64::from(number).into(),
      included_para_head: Some(context.validation_data.parent_head.clone()),
      dmq_mqc_head: Some(dmq.head()),
      ..Default::default()
    };
    (
      context.validation_data.relay_parent_storage_root,
      context.relay_chain_state,
    ) = builder.into_state_root_and_proof();
    data.replace_data(INHERENT_IDENTIFIER, &context);
    author_complete_block_after_with_context(
      storage,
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
  let genesis = reference_genesis_storage(&[]);
  let ancestor = parent_header_for(genesis.clone(), &[], 0);
  let warm = author(genesis, &ancestor, 1, Some(parent_msg));
  let (storage, before) = TestExternalities::new(warm.post_state).execute_with(|| {
    assert_eq!(
      crate::MessageQueue::footprint(AggregateMessageOrigin::Parent)
        .storage
        .count,
      1
    );
    let sovereign: crate::AccountId = Sibling::from(para).into_account_truncating();
    assert_ok!(Balances::transfer_keep_alive(
      RuntimeOrigin::signed(crate::AccountId::from(signer.public())),
      MultiAddress::Id(sovereign),
      2 * amount
    ));
    crate::MessageQueue::enqueue_message(paid.as_slice().try_into().unwrap(), sibling.clone());
    (current_top_storage(), Balances::free_balance(&bob))
  });
  // Re-anchor after staging sibling custody. Neither item needs a signed/manual service call.
  let mut header = warm.block.header;
  header.set_state_root(*parent_header_for(storage.clone(), &[], 1).state_root());
  let authored = author(storage, &header, 2, None);
  assert_complete_block_replays_with_aura(&authored);
  TestExternalities::new(authored.post_state).execute_with(|| {
    use polkadot_sdk::pallet_message_queue::Event;
    let mut done = Vec::new();
    for record in System::events() {
      match record.event {
        RuntimeEvent::MessageQueue(Event::Processed {
          id,
          origin,
          success,
          ..
        }) => {
          assert!(success);
          done.push((id.0, origin));
        }
        RuntimeEvent::MessageQueue(
          Event::OverweightEnqueued { .. } | Event::ProcessingFailed { .. },
        ) => panic!("ready message did not execute automatically"),
        _ => (),
      }
    }
    assert_eq!(done.len(), 2);
    for (id, origin) in [
      (parent_id, AggregateMessageOrigin::Parent),
      (topic, sibling),
    ] {
      assert!(done.contains(&(id, origin.clone())));
      assert_eq!(crate::MessageQueue::footprint(origin).storage.count, 0);
    }
    assert!(Balances::free_balance(&bob) > before);
  });
}

#[test]
fn ready_paid_heads_defer_on_shared_proof_budget_without_becoming_permanently_overweight() {
  use polkadot_sdk::pallet_message_queue::Event;
  type Weigher = <Runtime as polkadot_sdk::pallet_xcm::Config>::Weigher;
  let signer = polkadot_sdk::sp_keyring::Sr25519Keyring::Alice.pair();
  let bob = polkadot_sdk::sp_keyring::Sr25519Keyring::Bob.to_account_id();
  let amount = 10_000 * crate::EXISTENTIAL_DEPOSIT;
  let service = crate::configs::MessageQueueServiceWeight::get();
  let control = single_head_control();
  let single_cap = service.checked_sub(&control).unwrap();

  for heavy in [false, true] {
    let (topics, queues) =
      TestExternalities::new(reference_genesis_storage(&[])).execute_with(|| {
        let mut topics = BTreeMap::new();
        for peer in [1000u32, 1001] {
          let para = ParaId::from(peer);
          let sovereign: crate::AccountId = Sibling::from(para).into_account_truncating();
          assert_ok!(Balances::transfer_keep_alive(
            RuntimeOrigin::signed(crate::AccountId::from(signer.public())),
            sovereign.into(),
            2 * amount
          ));
          let (mut topic, mut program) = paid_transfer(amount, &bob);
          topic[..4].copy_from_slice(&peer.to_le_bytes());
          *program.0.last_mut().unwrap() = SetTopic(topic);
          if heavy {
            pad_paid_head(&mut program);
            let mut outside_weigher = program.clone();
            outside_weigher.0.insert(2, ClearError);
            assert!(Weigher::weight(&mut outside_weigher, Weight::MAX).is_err());
          }
          let required = Weigher::weight(&mut program, Weight::MAX).unwrap();
          assert!(required.all_lte(single_cap));
          let pair = (required + control) * 2u64;
          assert!(pair.ref_time() < service.ref_time());
          assert_eq!(pair.proof_size() > service.proof_size(), heavy);
          if heavy {
            assert!(required.proof_size() * 2 > service.proof_size());
          }
          let encoded = VersionedXcm::from(program).encode();
          let origin = AggregateMessageOrigin::Sibling(para);
          crate::MessageQueue::enqueue_message(encoded.as_slice().try_into().unwrap(), origin);
          assert!(
            topics
              .insert(para, (topic, encoded.len() as u64, required))
              .is_none()
          );
        }
        (topics, current_top_storage())
      });
    let mut state = queues;
    let mut header = parent_header_for(state.clone(), &[], 0);
    let mut pending = topics;
    let mut balance =
      TestExternalities::new(state.clone()).execute_with(|| Balances::free_balance(&bob));
    // The second block is a recovery check for heavy heads and a duplicate check for light heads.
    for number in 1..=2 {
      let authored = author_complete_block_after(
        state,
        &[],
        &header,
        number,
        UserDemand::ActorOnly,
        &signer,
        0,
        &BTreeMap::new(),
      );
      assert_complete_block_replays_with_aura(&authored);
      let expected = if heavy {
        1
      } else if number == 1 {
        2
      } else {
        0
      };
      balance = TestExternalities::new(authored.post_state.clone()).execute_with(|| {
        let mut processed = 0;
        for record in System::events() {
          match record.event {
            RuntimeEvent::MessageQueue(Event::Processed {
              id,
              origin: AggregateMessageOrigin::Sibling(para),
              weight_used,
              success,
            }) => {
              let (topic, _, required) = pending
                .remove(&para)
                .expect("unexpected or repeated message");
              assert!(success);
              assert_eq!(id.0, topic);
              assert!(weight_used.all_lte(required));
              if heavy {
                assert!(weight_used.proof_size() + required.proof_size() > service.proof_size());
              }
              processed += 1;
            }
            RuntimeEvent::MessageQueue(
              Event::Processed { .. }
              | Event::OverweightEnqueued { .. }
              | Event::ProcessingFailed { .. },
            ) => {
              panic!("a supported ready head was not serviced normally");
            }
            _ => (),
          }
        }
        assert_eq!(processed, expected);
        for peer in [1000u32, 1001] {
          let para = ParaId::from(peer);
          let footprint = crate::MessageQueue::footprint(AggregateMessageOrigin::Sibling(para));
          assert_eq!(
            footprint.ready_pages,
            u32::from(pending.contains_key(&para))
          );
          assert_eq!(
            footprint.storage.count,
            u64::from(pending.contains_key(&para))
          );
          assert_eq!(
            footprint.storage.size,
            pending.get(&para).map_or(0, |(_, bytes, _)| *bytes)
          );
        }
        let next = Balances::free_balance(&bob);
        if expected == 0 {
          assert_eq!(next, balance);
        } else {
          assert!(next > balance);
        }
        next
      });
      header = authored.block.header;
      state = authored.post_state;
    }
    assert!(pending.is_empty());
  }
}
