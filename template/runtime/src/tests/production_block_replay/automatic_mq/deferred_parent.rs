//! Native Parent queue, with a prepared blocked beneficiary.
use super::*;
use crate::{
  AccountId, AssetRegistry, Assets, MessageQueue,
  configs::{assets_config::AssetRegistryAccount, with_split_cover},
  tests::production_block_replay::parent_dmp::{RELAY_SPLIT_PAYLOAD, SPLIT_FEE},
};
use polkadot_sdk::frame_support::{
  assert_ok,
  traits::{
    ServiceQueues,
    fungibles::{Inspect, Mutate},
  },
};

const PRINCIPAL: u128 = 3_000_000_000_000;

fn with_deferral(run: impl FnOnce()) {
  with_execution(|| with_split_cover(run));
}

use parent_dmp::with_batch;

fn admin() -> RuntimeOrigin {
  RuntimeOrigin::signed(AssetRegistryAccount::get())
}

fn block_credit(class: u32, who: &AccountId) {
  assert_eq!(Assets::mint_into(class, who, 1), Ok(1));
  assert_ok!(Assets::block(admin(), class, who.clone().into()));
}

fn relay_split() -> Xcm<()> {
  let VersionedXcm::V5(msg) =
    VersionedXcm::<()>::decode_all_with_mem_and_depth_limit(&mut &RELAY_SPLIT_PAYLOAD[..]).unwrap()
  else {
    panic!("expected V5")
  };
  msg
}

fn with_offer(amount: u128) -> Vec<u8> {
  let mut msg = relay_split();
  let fee: Asset = (Location::parent(), amount).into();
  msg.0[0] = ReserveAssetDeposited(fee.clone().into());
  msg.0[1] = PayFees { asset: fee };
  VersionedXcm::V5(msg).encode()
}

fn for_recipient(who: &AccountId) -> Vec<u8> {
  let mut msg = relay_split();
  let DepositAsset { beneficiary, .. } = &mut msg.0[4] else {
    panic!("expected beneficiary")
  };
  *beneficiary = Location::new(
    0,
    [AccountId32 {
      network: None,
      id: who.clone().into(),
    }],
  );
  VersionedXcm::V5(msg).encode()
}

fn count(origin: AggregateMessageOrigin) -> u64 {
  MessageQueue::footprint(origin).storage.count
}

fn service() {
  MessageQueue::service_queues(crate::configs::MessageQueueServiceWeight::get());
}

fn rollback(run: impl FnOnce()) {
  use polkadot_sdk::{
    frame_support::storage::{TransactionOutcome, with_transaction},
    sp_io::storage,
  };
  let before = storage::root(crate::VERSION.state_version());
  let result: Result<(), polkadot_sdk::sp_runtime::DispatchError> = with_transaction(|| {
    run();
    TransactionOutcome::Rollback(Ok(()))
  });
  assert_ok!(result);
  assert_eq!(storage::root(crate::VERSION.state_version()), before);
}

// Prepared queue boundary only; the complete-block case below checks stamp provenance.
fn queue(chain: &mut MessageQueueChain, body: Vec<u8>) -> H256 {
  let msg = InboundDownwardMessage {
    sent_at: 1,
    msg: body,
  };
  let head = chain.extend_downward(&msg).head();
  let mut stamped = head.encode();
  stamped.extend_from_slice(&msg.msg);
  MessageQueue::enqueue_message(
    stamped.as_slice().try_into().unwrap(),
    AggregateMessageOrigin::Parent,
  );
  head
}

fn assert_batch_page(links: &[H256], messages: &[InboundDownwardMessage]) {
  let bodies: Vec<_> = links
    .iter()
    .zip(messages)
    .map(|(link, msg)| [link.as_bytes(), msg.msg.as_slice()].concat())
    .collect();
  parent_dmp::assert_pending(0, &bodies.iter().map(Vec::as_slice).collect::<Vec<_>>());
}

#[test]
fn batched_splits_check_only_full_bodies_and_refuse_an_unsupported_reoffer() {
  with_batch(|| {
    let genesis = reference_genesis_storage(&[]);
    let parent = parent_header_for(genesis.clone(), &[], 0);
    let pair = [RELAY_SPLIT_PAYLOAD.to_vec(), parent_dmp::fee_only_payment()]
      .map(|msg| InboundDownwardMessage { sent_at: 1, msg });
    let mut relay = MessageQueueChain::default();
    let first = relay.extend_downward(&pair[0]).head();
    let end = relay.extend_downward(&pair[1]).head();
    let data = context(&parent, 1, pair.to_vec(), None, end);
    let cut = with_single_head(|| author(genesis, &parent, 1, data));
    let (sealed, mut regenerated) = replay_and_regenerate(&cut);
    assert_parent_link(&parent, &cut.pre_state, &sealed, &cut.block);
    assert_eq!(inbound(&mut regenerated).downward_messages, split(&pair, 1));
    reject(&cut, split(&pair, 2));
    TestExternalities::new(cut.post_state).execute_with(|| {
      assert_batch_page(&[first], &pair[..1]);
      assert_eq!(
        parachain_system::LastDmqMqcHead::<Runtime>::get().head(),
        first
      );
      let next = context(&sealed, 2, pair.to_vec(), None, end);
      let mut block = Block {
        header: context_header(&sealed, 2),
        extrinsics: <Runtime as BlockBuilder<Block>>::inherent_extrinsics(next.clone()),
      };
      assert_eq!(
        inbound(&mut block.extrinsics[0]).downward_messages,
        split(&pair[1..], 1)
      );
      assert_geometry_refusal(block, next);
      assert_eq!(
        parachain_system::LastDmqMqcHead::<Runtime>::get().head(),
        first
      );
    });
  });
}

#[test]
fn batched_splits_reoffer_only_the_last_link_across_mixed_heights() {
  use parachain_system::{LastDmqMqcHead, LastProcessedDownwardMessage, ProcessedDownwardMessages};
  with_batch(|| {
    let genesis = reference_genesis_storage(&[]);
    let ancestor = parent_header_for(genesis.clone(), &[], 0);
    let messages = [1, 2, 2].map(|sent_at| InboundDownwardMessage {
      sent_at,
      msg: RELAY_SPLIT_PAYLOAD.to_vec(),
    });
    let mut relay = MessageQueueChain::default();
    let links = messages.each_ref().map(|m| relay.extend_downward(m).head());
    TestExternalities::new(genesis).execute_with(|| {
      let mut parent = ancestor.clone();
      let mut delivered = Vec::new();
      let class = AssetRegistry::location_to_asset(Location::parent()).unwrap();
      let recipient = AccountId::new([9; 32]);
      let sink = <Runtime as pallet_deos_actors::Config>::FeeSink::get();
      for at in 1..=4 {
        let pre = current_top_storage();
        // Synthetic relay starts at height two. Genesis stays included through
        // the re-offer, then the relay acknowledges the complete intake.
        let (included, offer) = if at <= 2 {
          (&ancestor, messages.to_vec())
        } else {
          (&parent, Vec::new())
        };
        let mut data = context(included, at, offer, None, relay.head());
        let mut input = data
          .get_data::<ParachainInherentData>(&INHERENT_IDENTIFIER)
          .unwrap()
          .unwrap();
        input.validation_data.parent_head = HeadData(parent.encode());
        input.validation_data.relay_parent_number = at + 1;
        data.replace_data(INHERENT_IDENTIFIER, &input);
        let header = context_header(&parent, at);
        Executive::initialize_block(&header);
        let mut extrinsics = <Runtime as BlockBuilder<Block>>::inherent_extrinsics(data.clone());
        let actual = &mut inbound(&mut extrinsics[0]).downward_messages;
        if at == 1 {
          // The author fits all three. Supply a shorter valid cut explicitly.
          assert_eq!(*actual, split(&messages, 3));
          *actual = split(&messages, 2);
        } else if at == 2 {
          assert_eq!(*actual, split(&messages[2..], 1));
        } else {
          assert_eq!(*actual, split(&[], 0));
        }
        let mut block = Block { header, extrinsics };
        assert!(
          <Runtime as BlockBuilder<Block>>::check_inherents(block.clone().into(), data.clone())
            .ok()
        );
        for xt in &block.extrinsics {
          assert_ok!(Executive::apply_extrinsic(xt.clone()).unwrap());
        }
        block.header = Executive::finalize_block();
        // Check the actual shorter block separately from the constructor's
        // full offer, and keep the verified seal in the next parent.
        let sealed = import_with_aura(&pre, &current_top_storage(), &block, &data);
        assert_parent_link(&parent, &pre, &sealed, &block);
        parent = sealed;
        let cursor = LastProcessedDownwardMessage::<Runtime>::get().unwrap();
        assert_eq!(
          (cursor.sent_at, cursor.reverse_idx),
          (2, u32::from(at == 1))
        );
        assert_eq!(
          LastDmqMqcHead::<Runtime>::get().head(),
          if at == 1 { links[1] } else { links[2] }
        );
        assert_eq!(
          ProcessedDownwardMessages::<Runtime>::get(),
          3u32.saturating_sub(at)
        );
        if at == 1 {
          assert_batch_page(&links[..2], &messages[..2]);
          assert!(receipts().is_empty());
        }
        delivered.extend(receipts());
        // The trial admits one covered execution per block after intake.
        let paid = u128::from(at - 1);
        assert_eq!(delivered.len(), (at - 1) as usize);
        assert_eq!(
          AssetRegistry::location_to_asset(Location::parent()),
          Some(class)
        );
        assert_eq!(Assets::balance(class, &recipient), paid * PRINCIPAL);
        assert_eq!(Assets::balance(class, &sink), paid * SPLIT_FEE);
        assert_eq!(
          Assets::total_issuance(class),
          paid * (PRINCIPAL + SPLIT_FEE)
        );
        crate::tests::common::assert_parent_backing(class, 0);
        assert_eq!(crate::configs::retained_parent(), None);
        assert_eq!(count(AggregateMessageOrigin::Here), 0);
      }
      assert_eq!(
        delivered,
        links.map(|link| (AggregateMessageOrigin::Parent, link, true))
      );
      assert_eq!(count(AggregateMessageOrigin::Parent), 0);
    });
  });
}

#[test]
fn batched_splits_check_the_complete_chain_before_enqueue() {
  use crate::configs::MaxInboundDownwardMessagesPerContext;
  use polkadot_sdk::sp_io::storage;
  with_batch(|| {
    let genesis = reference_genesis_storage(&[]);
    let parent = parent_header_for(genesis.clone(), &[], 0);
    let n = MaxInboundDownwardMessagesPerContext::get() as usize;
    let mut messages = vec![
      InboundDownwardMessage {
        sent_at: 1,
        msg: RELAY_SPLIT_PAYLOAD.to_vec(),
      };
      n
    ];
    messages[n - 1].msg = for_recipient(&AccountId::new([10; 32]));
    let mut chain = MessageQueueChain::default();
    let links: Vec<_> = messages
      .iter()
      .map(|m| chain.extend_downward(m).head())
      .collect();
    let data = context(&parent, 1, messages.clone(), None, chain.head());
    let authored = author(genesis, &parent, 1, data);
    TestExternalities::new(authored.post_state.clone()).execute_with(|| {
      assert_batch_page(&links, &messages);
      assert_eq!(crate::configs::retained_parent(), None);
    });

    reject(&authored, split(&messages, 0));
    let excess = with_offer(SPLIT_FEE + 2);
    // A prepared unsupported envelope at the queue boundary must not fall through
    // or create a surplus trap, even with no earlier beneficiary waiting.
    TestExternalities::new(authored.pre_state.clone()).execute_with(|| {
      use polkadot_sdk::{frame_support::traits::AccountTouch, sp_keyring::Sr25519Keyring};
      let class = AssetRegistry::location_to_asset(Location::parent()).unwrap();
      let trap = crate::configs::fixture_trap_account();
      assert_ok!(<Assets as AccountTouch<_, _>>::touch(
        class,
        &trap,
        &Sr25519Keyring::Alice.to_account_id()
      ));
      assert_ok!(Assets::block(admin(), class, trap.into()));
      let head = queue(&mut MessageQueueChain::default(), excess.clone());
      service();
      crate::tests::common::assert_parent_backing(class, 0);
      assert_eq!(Assets::total_issuance(class), 0);
      let stamped = [head.as_bytes(), excess.as_slice()].concat();
      parent_dmp::assert_pending(0, &[&stamped]);
    });
    for msg in [
      excess,
      for_recipient(&<Runtime as pallet_deos_actors::Config>::FeeSink::get()),
      for_recipient(&crate::configs::fixture_trap_account()),
      parent_dmp::fee_only_payment(),
      vec![0; 257],
    ] {
      let unsupported = [
        messages[0].clone(),
        InboundDownwardMessage { sent_at: 1, msg },
      ];
      reject(&authored, split(&unsupported, 2));
    }
    let mut extra = messages.clone();
    extra.push(messages[0].clone());
    reject(&authored, split(&extra, n));
    reject(&authored, split(&extra, n + 1));

    // At the limit retain the entire supported prefix, then the newly
    // compressed entry and the SDK's original hash suffix in that order.
    let mut xt = authored.block.extrinsics[0].clone();
    let input = inbound(&mut xt);
    extra[n - 2].msg = parent_dmp::fee_only_payment();
    for (count, keep) in [(n, n - 2), (n + 1, n - 1)] {
      input.downward_messages = split(&extra[..count], n - 1);
      prepare(input);
      assert_eq!(input.downward_messages, split(&extra[..count], keep));
      assert_eq!(
        crate::apis::validate_inbound_messages_geometry(input).is_ok(),
        count == n
      );
    }

    // These are valid shapes. Only checking the actual relay commitment rejects them.
    TestExternalities::new(authored.pre_state.clone()).execute_with(|| {
      Executive::initialize_block(&authored.block.header);
      let root = storage::root(StateVersion::V1);
      let reject_call = |mut xt| {
        assert!(crate::apis::validate_inbound_messages_geometry(inbound(&mut xt)).is_ok());
        assert_eq!(
          apply_shared_candidate(xt),
          Err(InvalidTransaction::BadMandatory.into())
        );
        assert_eq!(storage::root(StateVersion::V1), root);
        parent_dmp::assert_pending(0, &[]);
      };
      let mut wrong_proof = authored.block.extrinsics[0].clone();
      let RuntimeCall::ParachainSystem(parachain_system::Call::set_validation_data {
        data, ..
      }) = &mut wrong_proof.function
      else {
        panic!("context first")
      };
      data.validation_data.relay_parent_storage_root = H256::zero();
      reject_call(wrong_proof);
      let refuse = |batch| {
        let mut xt = authored.block.extrinsics[0].clone();
        inbound(&mut xt).downward_messages = batch;
        reject_call(xt);
      };
      refuse(split(&[], 0));
      refuse(split(&messages[1..], n - 1));
      messages[0].sent_at = 0;
      refuse(split(&messages, n));
      messages[0].sent_at = 1;
      messages.swap(n - 1, n - 2);
      refuse(split(&messages, n));
      refuse(split(&messages, 1));
      messages.swap(n - 1, n - 2);
      rollback(|| {
        assert_ok!(apply_shared_candidate(authored.block.extrinsics[0].clone()).unwrap());
        assert_batch_page(&links, &messages);
      });
    });
  });
}

fn receipts() -> Vec<(AggregateMessageOrigin, H256, bool)> {
  System::events()
    .into_iter()
    .filter_map(|record| match record.event {
      RuntimeEvent::MessageQueue(MqEvent::Processed {
        origin,
        id,
        success,
        ..
      }) => Some((origin, id, success)),
      RuntimeEvent::MessageQueue(
        MqEvent::ProcessingFailed { .. } | MqEvent::OverweightEnqueued { .. },
      ) => panic!("split failed outside the retry contract"),
      _ => None,
    })
    .collect()
}

fn assert_retained(head: H256, class: u32, first: &AccountId) {
  assert_eq!(
    crate::configs::retained_parent(),
    Some((head, class, for_recipient(first)))
  );
  assert_eq!(count(AggregateMessageOrigin::Here), 1);
  assert_eq!(Assets::balance(class, first), 1);
}

// Compare transport observations with local custody in the same imported block.
// No new relay delivery does not imply an empty relay queue or settled obligations.
fn assert_idle_transport(block: &Block, expected: H256) {
  let RuntimeCall::ParachainSystem(parachain_system::Call::set_validation_data {
    data,
    inbound_messages_data,
  }) = &block.extrinsics[0].function
  else {
    panic!("expected validation data")
  };
  let (full, hashes) = inbound_messages_data.downward_messages.messages();
  assert!(full.is_empty() && hashes.is_empty());
  let proof = RelayChainStateProof::new(
    crate::PARACHAIN_ID.into(),
    data.validation_data.relay_parent_storage_root,
    data.relay_chain_state.clone(),
  )
  .unwrap();
  let host = proof.read_abridged_host_configuration().unwrap();
  let snapshot = proof.read_messaging_state_snapshot(&host).unwrap();
  assert_eq!(snapshot.dmq_mqc_head, expected);
  assert_eq!(
    parachain_system::ProcessedDownwardMessages::<Runtime>::get(),
    0
  );
  assert_eq!(
    parachain_system::LastDmqMqcHead::<Runtime>::get().head(),
    expected
  );
}

// Follow only ordinary automatic service across an idle or replenished Parent queue.
// Each newly offered body joins the FIFO *after* this block's service decisions.
fn follow_rotation(
  mut previous: Header,
  class: u32,
  [head, next]: [H256; 2],
  first: &AccountId,
  second: &AccountId,
  replenish: bool,
) {
  use std::collections::VecDeque;
  let sink = <Runtime as pallet_deos_actors::Config>::FeeSink::get();
  let same = first == second;
  let thaw = if replenish { 8 } else { 4 };
  let end = if replenish { 17 } else { 8 };
  let mut chain = MessageQueueChain::new(next);
  // Block three may already have retired the independent second occurrence.
  let mut delivered = receipts().len() as u128;
  let mut fifo = VecDeque::new();
  if delivered == 0 {
    fifo.push_back(next);
  }
  let mut state = current_top_storage();
  let mut released = false;
  for at in 4..=end {
    let offered = (replenish && at <= 10).then(|| InboundDownwardMessage {
      sent_at: at,
      msg: for_recipient(second),
    });
    let arrival = offered
      .as_ref()
      .map(|message| chain.extend_downward(message).head());
    let data = context(
      &previous,
      at,
      offered.into_iter().collect(),
      None,
      chain.head(),
    );
    let (block, sealed) = author_with_seal(state, &previous, at, data);
    assert_parent_link(&previous, &block.pre_state, &sealed, &block.block);
    previous = sealed;
    state = block.post_state;
    TestExternalities::new(state.clone()).execute_with(|| {
      for (origin, id, success) in receipts() {
        assert!(success);
        match origin {
          AggregateMessageOrigin::Here => {
            assert!(at > thaw && !released);
            assert_eq!(id, head);
            released = true;
          }
          AggregateMessageOrigin::Parent => {
            assert!(released || !same);
            assert_eq!(Some(id), fifo.pop_front());
            delivered += 1;
          }
          _ => panic!("unexpected source"),
        }
      }
      fifo.extend(arrival);
      assert_eq!(count(AggregateMessageOrigin::Parent), fifo.len() as u64);
      if released {
        assert_eq!(crate::configs::retained_parent(), None);
        assert_eq!(count(AggregateMessageOrigin::Here), 0);
      } else {
        assert_retained(head, class, first);
      }
      let total = delivered + u128::from(released);
      let to_first = if same { total } else { u128::from(released) };
      assert_eq!(Assets::balance(class, first), 1 + to_first * PRINCIPAL);
      if !same {
        assert_eq!(Assets::balance(class, second), delivered * PRINCIPAL);
      }
      assert_eq!(Assets::balance(class, &sink), total * SPLIT_FEE);
      assert_eq!(
        Assets::total_issuance(class),
        1 + total * (SPLIT_FEE + PRINCIPAL)
      );
      crate::tests::common::assert_parent_backing(class, 0);
      if !replenish {
        assert_idle_transport(&block.block, next);
        if at == thaw {
          // Before administrative repair: one retained wakeup even when Parent is empty.
          assert!(!released);
          if same {
            assert_eq!(count(AggregateMessageOrigin::Parent), 1);
            assert!(receipts().is_empty());
          } else {
            parent_dmp::assert_pending(0, &[]);
          }
        }
        if at == end {
          assert_eq!(total, 2);
          assert!(receipts().is_empty());
          assert_eq!(crate::configs::retained_parent(), None);
          for origin in [AggregateMessageOrigin::Parent, AggregateMessageOrigin::Here] {
            assert_eq!(MessageQueue::footprint(origin), Default::default());
          }
        }
      }
      if at == thaw {
        assert_eq!(delivered, if replenish { 3 } else { u128::from(!same) });
        // Only this boundary prepares administrative recovery and reanchors the parent.
        assert_ok!(Assets::thaw(admin(), class, first.clone().into()));
        rollback(|| {
          for _ in 0..fifo.len() + 3 {
            service();
          }
          assert_eq!(crate::configs::retained_parent(), None);
          assert_eq!(count(AggregateMessageOrigin::Parent), 0);
        });
        assert_retained(head, class, first);
        state = current_top_storage();
        // Start a new segment from the unsigned template. The verified seal
        // authenticates only the state before this prepared thaw.
        previous = block.block.header;
        previous.set_state_root(*parent_header_for(state.clone(), &[], at).state_root());
      }
      if at >= thaw + 2 {
        assert!(released, "wakeup delayed past block {at}");
      }
      if at >= end - 1 {
        assert!(fifo.is_empty());
      }
    });
  }
}

#[test]
fn batched_splits_bind_each_delivery_to_its_original_dmp_position() {
  let first = AccountId::new([9; 32]);
  let other = AccountId::new([10; 32]);
  let parent = AggregateMessageOrigin::Parent;
  with_batch(|| {
    for preset in crate::genesis_config_presets::preset_names() {
      let (state, class) = TestExternalities::new(preset_genesis_storage(&[], &preset))
        .execute_with(|| {
          let class = AssetRegistry::location_to_asset(Location::parent()).unwrap();
          block_credit(class, &first);
          (current_top_storage(), class)
        });
      for second in [&first, &other] {
        let pair = [&first, second].map(|who| InboundDownwardMessage {
          sent_at: 1,
          msg: for_recipient(who),
        });
        assert_eq!(pair[0].msg, RELAY_SPLIT_PAYLOAD);
        assert_eq!(pair[0] == pair[1], first == *second);
        let mut both_at_once = false;
        reoffer_pair(state.clone(), &pair, |header, _, links| {
          let at = *header.number();
          if at == 1 {
            both_at_once = links.len() == 2;
            assert_batch_page(links, &pair);
            assert_eq!(crate::configs::retained_parent(), None);
            assert_eq!(count(AggregateMessageOrigin::Here), 0);
            return;
          }
          let links: [H256; 2] = links.try_into().unwrap();
          assert_retained(links[0], class, &first);
          if at == 2 {
            assert_eq!(count(parent.clone()), 1);
            assert_eq!(Assets::total_issuance(class), 1);
            assert_eq!(receipts(), [(parent.clone(), links[0], false)]);
          } else {
            // Removing the first page before the re-offer changes ready-ring order.
            if both_at_once && second != &first {
              assert_eq!(receipts(), [(parent.clone(), links[1], true)]);
              assert_eq!(Assets::balance(class, second), PRINCIPAL);
              assert_eq!(count(parent.clone()), 0);
            } else {
              assert!(receipts().is_empty());
              assert_eq!(count(parent.clone()), 1);
              assert_eq!(Assets::total_issuance(class), 1);
            }
            follow_rotation(header.clone(), class, links, &first, second, false);
            if second != &first {
              follow_rotation(header.clone(), class, links, &first, second, true);
            }
          }
        });
      }
    }
  });
}

// A single ready origin has no rotation change to explain a different root.
fn assert_service_preserves_root() {
  use polkadot_sdk::sp_io::storage;
  let before = storage::root(crate::VERSION.state_version());
  let used = MessageQueue::service_queues(crate::configs::MessageQueueServiceWeight::get());
  assert!(used.all_gt(single_head_control()));
  assert_eq!(storage::root(crate::VERSION.state_version()), before);
}

#[test]
fn batched_splits_retain_wakeup_until_class_and_quote_match() {
  use polkadot_sdk::sp_io::storage;
  with_batch(|| {
    TestExternalities::new(reference_genesis_storage(&[])).execute_with(|| {
      System::set_block_number(1);
      let class = AssetRegistry::location_to_asset(Location::parent()).unwrap();
      let first = AccountId::new([9; 32]);
      let sink = <Runtime as pallet_deos_actors::Config>::FeeSink::get();
      block_credit(class, &first);
      let head = queue(
        &mut MessageQueueChain::default(),
        RELAY_SPLIT_PAYLOAD.to_vec(),
      );
      service();
      assert_retained(head, class, &first);
      let handoff = (AggregateMessageOrigin::Parent, head, false);
      assert_eq!(receipts(), [handoff.clone()]);
      assert_ok!(Assets::thaw(admin(), class, first.clone().into()));

      // Isolate each mismatch after the beneficiary is already creditable.
      let refuse = || {
        assert_service_preserves_root();
        assert_retained(head, class, &first);
        assert_eq!(count(AggregateMessageOrigin::Parent), 0);
        assert_eq!(Assets::total_issuance(class), 1);
        assert_eq!(Assets::balance(class, &sink), 0);
        assert_eq!(receipts(), [handoff.clone()]);
      };
      rollback(|| {
        let demo = 0xF000_0001;
        assert_ok!(crate::configs::assets_config::fixture_migrate(
          Location::parent(),
          Location::new(1, [Parachain(7001)])
        ));
        assert_ok!(AssetRegistry::link_existing_asset(
          RuntimeOrigin::root(),
          Location::parent(),
          demo
        ));
        assert_eq!(
          AssetRegistry::location_to_asset(Location::parent()),
          Some(demo)
        );
        refuse();
      });
      rollback(|| {
        // Model a prior quote against the fixed live trial. Check the entire
        // private record layout before changing only that field.
        let key = b":test:deferred-parent";
        let record = |quote: u128| (head, class, quote, RELAY_SPLIT_PAYLOAD).encode();
        assert_eq!(storage::get(key).unwrap().to_vec(), record(SPLIT_FEE + 1));
        storage::set(key, &record(SPLIT_FEE));
        refuse();
      });

      service();
      service();
      assert_eq!(
        receipts(),
        [handoff, (AggregateMessageOrigin::Here, head, true)]
      );
      assert_eq!(crate::configs::retained_parent(), None);
      assert_eq!(count(AggregateMessageOrigin::Here), 0);
      assert_eq!(Assets::balance(class, &first), 1 + PRINCIPAL);
      assert_eq!(Assets::balance(class, &sink), SPLIT_FEE);
      assert_eq!(Assets::total_issuance(class), 1 + PRINCIPAL + SPLIT_FEE);
      crate::tests::common::assert_parent_backing(class, 0);
    });
  });
}

#[test]
fn batched_splits_actor_head_preserves_both_stamped_deliveries() {
  use primitives::ecosystem::actor_ids::BURN_ACTOR_ID;
  with_batch(|| {
    let genesis = reference_genesis_storage(&[]);
    let parent = parent_header_for(genesis.clone(), &[], 0);
    let actor = crate::Actors::sovereign_account_id_system(BURN_ACTOR_ID);
    let next = AccountId::new([10; 32]);
    let pair = [&actor, &next].map(|who| InboundDownwardMessage {
      sent_at: 1,
      msg: for_recipient(who),
    });
    let mut relay = MessageQueueChain::default();
    let links = pair
      .each_ref()
      .map(|message| relay.extend_downward(message).head());
    let data = context(&parent, 1, pair.to_vec(), None, relay.head());
    let block = author(genesis, &parent, 1, data);
    TestExternalities::new(block.post_state).execute_with(|| {
      let class = AssetRegistry::location_to_asset(Location::parent()).unwrap();
      assert_eq!(crate::Actors::sovereign_index(&actor), Some(BURN_ACTOR_ID));
      assert!(crate::Actors::sovereign_index(&next).is_none());
      assert_batch_page(&links, &pair);
      // Neither immediate delivery nor a blocked-credit handoff may bypass this head.
      for blocked in [false, true] {
        if blocked {
          block_credit(class, &actor);
        }
        assert_service_preserves_root();
        assert_batch_page(&links, &pair);
        assert!(receipts().is_empty());
        assert_eq!(crate::configs::retained_parent(), None);
        assert_eq!(count(AggregateMessageOrigin::Here), 0);
        assert_eq!(Assets::total_issuance(class), u128::from(blocked));
        assert_eq!(Assets::balance(class, &next), 0);
        crate::tests::common::assert_parent_backing(class, 0);
      }
    });
  });
}

#[test]
fn blocked_exact_payment_can_handoff_after_the_shortfall_window_closes() {
  let blocked = AccountId::new([9; 32]);
  let other = AccountId::new([10; 32]);
  let parent = AggregateMessageOrigin::Parent;
  let sink = <Runtime as pallet_deos_actors::Config>::FeeSink::get();
  with_batch(|| {
    for offer in [SPLIT_FEE, SPLIT_FEE + 1] {
      TestExternalities::new(reference_genesis_storage(&[])).execute_with(|| {
        System::set_block_number(1);
        let class = AssetRegistry::location_to_asset(Location::parent()).unwrap();
        block_credit(class, &blocked);
        let mut chain = MessageQueueChain::default();
        let paid = queue(&mut chain, for_recipient(&other));
        let body = with_offer(offer);
        let head = queue(&mut chain, body.clone());
        service();
        if offer == SPLIT_FEE {
          assert_eq!(receipts(), [(parent.clone(), paid, true)]);
          assert_eq!(count(parent.clone()), 1);
          assert_eq!(crate::configs::retained_parent(), None);
          assert_eq!(count(AggregateMessageOrigin::Here), 0);
          service();
        }
        assert_eq!(
          receipts(),
          [(parent.clone(), paid, true), (parent.clone(), head, false)]
        );
        assert_eq!(count(parent.clone()), 0);
        assert_eq!(crate::configs::retained_parent(), Some((head, class, body)));
        assert_eq!(count(AggregateMessageOrigin::Here), 1);
        assert_eq!(Assets::balance(class, &other), PRINCIPAL);
        assert_eq!(Assets::balance(class, &sink), SPLIT_FEE);
        assert_eq!(Assets::total_issuance(class), 1 + PRINCIPAL + SPLIT_FEE);
        assert_ok!(Assets::thaw(admin(), class, blocked.clone().into()));
        service();
        assert_eq!(
          receipts().last(),
          Some(&(AggregateMessageOrigin::Here, head, true))
        );
        assert_eq!(count(AggregateMessageOrigin::Here), 0);
        assert_eq!(crate::configs::retained_parent(), None);
        assert_eq!(Assets::balance(class, &blocked), 1 + PRINCIPAL);
        assert_eq!(Assets::balance(class, &sink), SPLIT_FEE + offer);
        assert_eq!(
          Assets::total_issuance(class),
          1 + 2 * PRINCIPAL + SPLIT_FEE + offer
        );
      });
    }
  });
}

#[test]
fn full_slot_preserves_the_next_head_and_releases_without_parent_progress() {
  let first = AccountId::new([9; 32]);
  let second = AccountId::new([10; 32]);
  let last = AccountId::new([11; 32]);
  let sink = <Runtime as pallet_deos_actors::Config>::FeeSink::get();
  with_deferral(|| {
    TestExternalities::new(reference_genesis_storage(&[])).execute_with(|| {
      System::set_block_number(1);
      let class = AssetRegistry::location_to_asset(Location::parent()).unwrap();
      block_credit(class, &first);
      block_credit(class, &second);
      let mut chain = MessageQueueChain::default();
      let head = queue(&mut chain, RELAY_SPLIT_PAYLOAD.to_vec());
      let next = queue(&mut chain, for_recipient(&second));
      queue(&mut chain, for_recipient(&last));
      let parent = AggregateMessageOrigin::Parent;
      let page = || {
        polkadot_sdk::pallet_message_queue::Pages::<Runtime>::get(parent.clone(), 0)
          .unwrap()
          .encode()
      };
      let original = page();
      rollback(|| {
        service();
        assert_eq!(count(parent.clone()), 2);
        assert_eq!(count(AggregateMessageOrigin::Here), 1);
        assert_eq!(crate::configs::retained_parent().unwrap().0, head);
      });
      assert_eq!(page(), original);
      assert_eq!(crate::configs::retained_parent(), None);
      assert_eq!(count(AggregateMessageOrigin::Here), 0);
      service();
      let full = page();
      for _ in 0..3 {
        service();
        assert_eq!(page(), full);
        assert_eq!(count(parent.clone()), 2);
        assert_eq!(count(AggregateMessageOrigin::Here), 1);
        assert_eq!(
          crate::configs::retained_parent(),
          Some((head, class, RELAY_SPLIT_PAYLOAD.to_vec()))
        );
        assert_eq!(Assets::total_issuance(class), 2);
        assert_eq!(Assets::balance(class, &sink), 0);
        assert_eq!(Assets::balance(class, &last), 0);
      }
      assert_ok!(Assets::thaw(admin(), class, first.clone().into()));
      for _ in 0..6 {
        service();
      }
      assert_eq!(Assets::balance(class, &first), 1 + PRINCIPAL);
      assert_eq!(Assets::balance(class, &second), 1);
      assert_eq!(Assets::balance(class, &last), PRINCIPAL);
      assert_eq!(count(parent.clone()), 0);
      assert_eq!(
        crate::configs::retained_parent(),
        Some((next, class, for_recipient(&second)))
      );
      assert_ok!(Assets::thaw(admin(), class, second.clone().into()));
      service();
      service();
      assert_eq!(crate::configs::retained_parent(), None);
      assert_eq!(count(AggregateMessageOrigin::Here), 0);
      assert_eq!(Assets::balance(class, &second), 1 + PRINCIPAL);
      assert_eq!(Assets::balance(class, &sink), 3 * SPLIT_FEE);
      assert_eq!(
        Assets::total_issuance(class),
        2 + 3 * (PRINCIPAL + SPLIT_FEE)
      );
    });
  });
}

#[test]
fn equal_bodies_keep_order_and_late_wake_cannot_deliver_again() {
  with_deferral(|| check_same_beneficiary_order(RELAY_SPLIT_PAYLOAD.to_vec()));
}

#[test]
fn batched_splits_keep_beneficiary_order_across_distinct_topics() {
  let mut follower = relay_split();
  let SetTopic(topic) = &mut follower.0[5] else {
    panic!("expected final topic")
  };
  topic[0] ^= 1;
  let body = VersionedXcm::V5(follower).encode();
  assert_ne!(body, RELAY_SPLIT_PAYLOAD);
  with_batch(|| check_same_beneficiary_order(body));
}

fn force_first(origin: AggregateMessageOrigin) {
  use polkadot_sdk::{frame_support::weights::WeightMeter, pallet_message_queue::ForceSetHead};
  assert_eq!(
    MessageQueue::force_set_head(&mut WeightMeter::new(), &origin),
    Ok(true)
  );
}

// Prepared queue and forced first visit isolate order from automatic rotation.
fn check_same_beneficiary_order(follower: Vec<u8>) {
  TestExternalities::new(reference_genesis_storage(&[])).execute_with(|| {
    System::set_block_number(1);
    let class = AssetRegistry::location_to_asset(Location::parent()).unwrap();
    let who = AccountId::new([9; 32]);
    block_credit(class, &who);
    let mut chain = MessageQueueChain::default();
    let first = queue(&mut chain, RELAY_SPLIT_PAYLOAD.to_vec());
    let second = queue(&mut chain, follower);
    assert_ne!(first, second);
    service();
    assert_eq!(crate::configs::retained_parent().unwrap().0, first);
    assert_eq!(count(AggregateMessageOrigin::Parent), 1);
    assert_ok!(Assets::thaw(admin(), class, who.clone().into()));
    // Give Parent the first attempt after thaw. The same beneficiary must wait.
    force_first(AggregateMessageOrigin::Parent);
    service();
    assert_eq!(Assets::balance(class, &who), 1);
    assert_eq!(crate::configs::retained_parent().unwrap().0, first);
    let handoff = (AggregateMessageOrigin::Parent, first, false);
    assert_eq!(receipts(), [handoff.clone()]);
    service();
    assert_eq!(crate::configs::retained_parent(), None);
    assert_eq!(Assets::balance(class, &who), 1 + PRINCIPAL);
    assert_eq!(count(AggregateMessageOrigin::Parent), 1);
    service();
    assert_eq!(count(AggregateMessageOrigin::Parent), 0);
    assert_eq!(
      receipts(),
      [
        handoff,
        (AggregateMessageOrigin::Here, first, true),
        (AggregateMessageOrigin::Parent, second, true),
      ]
    );
    let stale = (*b"DMPRETRY", first).encode();
    MessageQueue::enqueue_message(
      stale.as_slice().try_into().unwrap(),
      AggregateMessageOrigin::Here,
    );
    service();
    assert_eq!(count(AggregateMessageOrigin::Here), 0);
    assert_eq!(Assets::balance(class, &who), 1 + 2 * PRINCIPAL);
    assert_eq!(
      Assets::total_issuance(class),
      1 + 2 * (SPLIT_FEE + PRINCIPAL)
    );
  });
}

#[test]
fn independent_delivery_must_leave_the_original_deposit_room() {
  use crate::tests::production_block_replay::parent_dmp::reserve_deposit;
  use polkadot_sdk::{
    frame_support::traits::tokens::{Fortitude, Precision, Preservation},
    staging_xcm::latest::{ExecuteXcm, Outcome},
  };
  with_deferral(|| {
    TestExternalities::new(reference_genesis_storage(&[])).execute_with(|| {
      System::set_block_number(1);
      let class = AssetRegistry::location_to_asset(Location::parent()).unwrap();
      let first = AccountId::new([9; 32]);
      let next = AccountId::new([10; 32]);
      let holder = AccountId::new([17; 32]);
      block_credit(class, &first);
      // After the opening credit to the blocked account the two transfers are one unit short.
      let remaining = SPLIT_FEE + PRINCIPAL;
      let funding = u128::MAX - 2 * remaining;
      assert_eq!(Assets::mint_into(class, &holder, funding), Ok(funding));
      let wire = VersionedXcm::V5(reserve_deposit(&holder, 1)).encode();
      rollback(|| {
        queue(&mut MessageQueueChain::default(), wire.clone());
        service();
        assert_eq!(count(AggregateMessageOrigin::Parent), 0);
        assert_eq!(Assets::balance(class, &holder), funding + 1);
        assert_eq!(Assets::total_issuance(class), funding + 2);
      });
      let mut chain = MessageQueueChain::default();
      let head = queue(&mut chain, RELAY_SPLIT_PAYLOAD.to_vec());
      let second = queue(&mut chain, for_recipient(&next));
      for _ in 0..3 {
        service();
      }
      assert_eq!(crate::configs::retained_parent().unwrap().0, head);
      assert_eq!(count(AggregateMessageOrigin::Parent), 1);
      assert_eq!(Assets::balance(class, &next), 0);
      let free_one = || {
        assert_eq!(
          Assets::burn_from(
            class,
            &holder,
            1,
            Preservation::Preserve,
            Precision::Exact,
            Fortitude::Polite
          ),
          Ok(1)
        );
      };
      free_one();
      for _ in 0..2 {
        service();
      }
      assert_eq!(Assets::balance(class, &next), PRINCIPAL);
      assert_eq!(count(AggregateMessageOrigin::Parent), 0);
      assert_retained(head, class, &first);
      assert_eq!(Assets::total_issuance(class), u128::MAX - remaining);
      let parent = AggregateMessageOrigin::Parent;
      let here = AggregateMessageOrigin::Here;
      let before = [
        (parent.clone(), head, false),
        (parent.clone(), second, true),
      ];
      assert_eq!(receipts(), before);
      let mut settled = before.to_vec();
      settled.push((here.clone(), head, true));
      let check_wakeup = || {
        assert_eq!(receipts(), settled);
        assert_eq!(count(here.clone()), 0);
        assert_eq!(crate::configs::retained_parent(), None);
        assert_eq!(Assets::balance(class, &first), 1 + PRINCIPAL);
        assert_eq!(Assets::balance(class, &next), PRINCIPAL);
        assert_eq!(Assets::balance(class, &holder), funding - 1);
        assert_eq!(Assets::total_issuance(class), u128::MAX);
      };
      // The stamped queue must not fall through to ordinary Parent execution
      // while the prior split owns the only deferred slot.
      rollback(|| {
        use polkadot_sdk::pallet_message_queue::Pages;
        let link = queue(&mut chain, wire.clone());
        let stamped = [link.as_bytes(), wire.as_slice()].concat();
        let page = Pages::<Runtime>::iter_key_prefix(&parent).next().unwrap();
        let pending = || parent_dmp::assert_pending(page, &[&stamped]);
        service();
        assert_retained(head, class, &first);
        pending();
        assert_eq!(Assets::total_issuance(class), u128::MAX - remaining);
        assert_eq!(receipts(), before);
        assert_ok!(Assets::thaw(admin(), class, first.clone().into()));
        for origin in [parent.clone(), here.clone()] {
          rollback(|| {
            force_first(origin.clone());
            service();
            if origin == parent {
              assert_retained(head, class, &first);
              pending();
              assert_eq!(receipts(), before);
              service();
            }
            check_wakeup();
            pending();
            assert_service_preserves_root();
            free_one();
            assert_eq!(Assets::total_issuance(class), u128::MAX - 1);
            service();
            service();
            let mut expected = settled.clone();
            expected.push((parent.clone(), BlakeTwo256::hash(&wire), true));
            assert_eq!(receipts(), expected);
            parent_dmp::assert_pending(page, &[]);
            assert_eq!(Assets::balance(class, &holder), funding - 1);
            assert_eq!(Assets::balance(class, &first), 1 + PRINCIPAL);
            assert_eq!(Assets::total_issuance(class), u128::MAX);
          });
        }
      });
      assert_ok!(Assets::thaw(admin(), class, first.clone().into()));
      for direct in [false, true] {
        rollback(|| {
          if direct {
            // Supply Parent explicitly, not a local issuer or a proven relay delivery.
            type Executor = <Runtime as polkadot_sdk::pallet_xcm::Config>::XcmExecutor;
            let outcome = Executor::prepare_and_execute(
              Location::parent(),
              reserve_deposit(&holder, 1),
              &mut [0; 32],
              Weight::MAX,
              Weight::zero(),
            );
            assert!(matches!(outcome, Outcome::Complete { .. }), "{outcome:?}");
          } else {
            // A prepared issuer origin is not evidence that the registry account can sign.
            assert_ok!(Assets::mint(admin(), class, holder.clone().into(), 1));
          }
          assert_eq!(Assets::balance(class, &holder), funding);
          assert_eq!(Assets::total_issuance(class), u128::MAX - remaining + 1);
          assert_service_preserves_root();
          assert_retained(head, class, &first);
          assert_eq!(receipts(), before);
        });
      }
      service();
      service();
      check_wakeup();
    });
  });
}

#[test]
fn blocked_parent_preserves_the_original_and_allows_independent_delivery() {
  let first = AccountId::new([9; 32]);
  let next = AccountId::new([10; 32]);
  let sink = <Runtime as pallet_deos_actors::Config>::FeeSink::get();
  with_deferral(|| {
    for preset in crate::genesis_config_presets::preset_names() {
      let (mut state, class) = TestExternalities::new(preset_genesis_storage(&[], &preset))
        .execute_with(|| {
          let class = AssetRegistry::location_to_asset(Location::parent()).unwrap();
          block_credit(class, &first);
          (current_top_storage(), class)
        });
      let mut parent = parent_header_for(state.clone(), &[], 0);
      let mut chain = MessageQueueChain::default();
      let mut first_head = H256::zero();
      for at in 1..=4 {
        let bodies = match at {
          1 => vec![RELAY_SPLIT_PAYLOAD.to_vec()],
          2 => vec![for_recipient(&next)],
          _ => vec![],
        };
        let messages: Vec<_> = bodies
          .into_iter()
          .map(|msg| InboundDownwardMessage { sent_at: at, msg })
          .collect();
        for msg in &messages {
          chain.extend_downward(msg);
        }
        if at == 1 {
          first_head = chain.head();
        }
        let data = context(&parent, at, messages, None, chain.head());
        let (authored, sealed) = author_with_seal(state, &parent, at, data);
        assert_parent_link(&parent, &authored.pre_state, &sealed, &authored.block);
        state = authored.post_state;
        parent = sealed;
        TestExternalities::new(state.clone()).execute_with(|| {
          assert_eq!(
            parachain_system::LastDmqMqcHead::<Runtime>::get().head(),
            chain.head()
          );
          let slot = crate::configs::retained_parent();
          if at == 1 {
            assert!(slot.is_none());
          } else {
            assert_eq!(
              slot,
              Some((first_head, class, RELAY_SPLIT_PAYLOAD.to_vec()))
            );
          }
          if at == 2 {
            assert_eq!(Assets::total_issuance(class), 1);
            assert_eq!(Assets::balance(class, &sink), 0);
            assert_eq!(count(AggregateMessageOrigin::Here), 1);
            assert_eq!(count(AggregateMessageOrigin::Parent), 1);
            assert!(System::events().iter().any(|e| matches!(
              &e.event,
              RuntimeEvent::MessageQueue(MqEvent::Processed {
                id, origin: AggregateMessageOrigin::Parent, success: false, ..
              }) if *id == first_head
            )));
          }
        });
      }
      TestExternalities::new(state).execute_with(|| {
        assert_eq!(Assets::balance(class, &next), PRINCIPAL);
        assert_eq!(Assets::balance(class, &first), 1);
        assert_eq!(Assets::balance(class, &sink), SPLIT_FEE);
        assert_eq!(count(AggregateMessageOrigin::Parent), 0);
        assert_eq!(count(AggregateMessageOrigin::Here), 1);
        assert_ok!(Assets::thaw(admin(), class, first.clone().into()));
        rollback(|| {
          service();
          assert_eq!(crate::configs::retained_parent(), None);
          assert_eq!(Assets::balance(class, &first), 1 + PRINCIPAL);
        });
        assert_eq!(
          crate::configs::retained_parent(),
          Some((first_head, class, RELAY_SPLIT_PAYLOAD.to_vec()))
        );
        assert_eq!(count(AggregateMessageOrigin::Here), 1);
        service();
        service();
        assert_eq!(count(AggregateMessageOrigin::Here), 0);
        assert_eq!(crate::configs::retained_parent(), None);
        assert_eq!(Assets::balance(class, &first), 1 + PRINCIPAL);
        assert_eq!(Assets::balance(class, &next), PRINCIPAL);
        assert_eq!(Assets::balance(class, &sink), 2 * SPLIT_FEE);
        assert_eq!(
          Assets::total_issuance(class),
          1 + 2 * (SPLIT_FEE + PRINCIPAL)
        );
      });
    }
  });
}
