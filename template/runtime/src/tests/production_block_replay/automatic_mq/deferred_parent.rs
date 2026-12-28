//! Native single-full Parent queue, with a prepared blocked beneficiary.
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

fn admin() -> RuntimeOrigin {
  RuntimeOrigin::signed(AssetRegistryAccount::get())
}

fn block_credit(class: u32, who: &AccountId) {
  assert_eq!(Assets::mint_into(class, who, 1), Ok(1));
  assert_ok!(Assets::block(admin(), class, who.clone().into()));
}

fn for_recipient(who: &AccountId) -> Vec<u8> {
  let VersionedXcm::V5(mut msg) =
    VersionedXcm::<()>::decode_all_with_mem_and_depth_limit(&mut &RELAY_SPLIT_PAYLOAD[..]).unwrap()
  else {
    panic!("expected V5")
  };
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
  with_deferral(|| {
    TestExternalities::new(reference_genesis_storage(&[])).execute_with(|| {
      System::set_block_number(1);
      let class = AssetRegistry::location_to_asset(Location::parent()).unwrap();
      let who = AccountId::new([9; 32]);
      block_credit(class, &who);
      let mut chain = MessageQueueChain::default();
      let first = queue(&mut chain, RELAY_SPLIT_PAYLOAD.to_vec());
      let second = queue(&mut chain, RELAY_SPLIT_PAYLOAD.to_vec());
      assert_ne!(first, second);
      service();
      assert_eq!(crate::configs::retained_parent().unwrap().0, first);
      assert_eq!(count(AggregateMessageOrigin::Parent), 1);
      assert_ok!(Assets::thaw(admin(), class, who.clone().into()));
      // Give Parent the first attempt after thaw. Its identical successor must wait.
      use polkadot_sdk::{frame_support::weights::WeightMeter, pallet_message_queue::ForceSetHead};
      assert_eq!(
        MessageQueue::force_set_head(&mut WeightMeter::new(), &AggregateMessageOrigin::Parent),
        Ok(true)
      );
      service();
      assert_eq!(Assets::balance(class, &who), 1);
      assert_eq!(crate::configs::retained_parent().unwrap().0, first);
      service();
      assert_eq!(crate::configs::retained_parent(), None);
      assert_eq!(Assets::balance(class, &who), 1 + PRINCIPAL);
      assert_eq!(count(AggregateMessageOrigin::Parent), 1);
      service();
      assert_eq!(count(AggregateMessageOrigin::Parent), 0);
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
  });
}

#[test]
fn independent_delivery_must_leave_the_original_deposit_room() {
  use polkadot_sdk::frame_support::traits::tokens::{Fortitude, Precision, Preservation};
  with_deferral(|| {
    TestExternalities::new(reference_genesis_storage(&[])).execute_with(|| {
      System::set_block_number(1);
      let class = AssetRegistry::location_to_asset(Location::parent()).unwrap();
      let first = AccountId::new([9; 32]);
      let next = AccountId::new([10; 32]);
      let holder = AccountId::new([17; 32]);
      block_credit(class, &first);
      // After the second transfer the first would be one unit short of its deposit check.
      let funding = u128::MAX - (2 * SPLIT_FEE + 3 * PRINCIPAL);
      assert_eq!(Assets::mint_into(class, &holder, funding), Ok(funding));
      let mut chain = MessageQueueChain::default();
      let head = queue(&mut chain, RELAY_SPLIT_PAYLOAD.to_vec());
      queue(&mut chain, for_recipient(&next));
      for _ in 0..3 {
        service();
      }
      assert_eq!(crate::configs::retained_parent().unwrap().0, head);
      assert_eq!(count(AggregateMessageOrigin::Parent), 1);
      assert_eq!(Assets::balance(class, &next), 0);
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
      for _ in 0..2 {
        service();
      }
      assert_eq!(Assets::balance(class, &next), PRINCIPAL);
      assert_eq!(count(AggregateMessageOrigin::Parent), 0);
      assert_eq!(crate::configs::retained_parent().unwrap().0, head);
      assert_ok!(Assets::thaw(admin(), class, first.clone().into()));
      service();
      assert_eq!(crate::configs::retained_parent(), None);
      assert_eq!(Assets::balance(class, &first), 1 + PRINCIPAL);
      assert_eq!(Assets::total_issuance(class), u128::MAX - PRINCIPAL);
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
        let authored = author(state, &parent, at, data);
        state = authored.post_state;
        parent = authored.block.header;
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
