//! Queue service runs before the next proof refresh. Exercise both orders of replacement.
use super::*;
use crate::configs::close_binding::{DeferHead, ExecuteNotices};
use polkadot_sdk::pallet_message_queue::Event as MqEvent;

#[path = "deferred_parent.rs"]
mod deferred_parent;

fn with_execution(f: impl FnOnce()) {
  struct Reset;
  impl Drop for Reset {
    fn drop(&mut self) {
      DeferHead::reset();
      ExecuteNotices::reset();
    }
  }
  assert!(!ExecuteNotices::get() && DeferHead::get().is_none());
  let _reset = Reset;
  ExecuteNotices::set(true);
  with_single_head(f);
}

fn notice(at: u32) -> InboundDownwardMessage {
  InboundDownwardMessage {
    sent_at: at,
    msg: VersionedXcm::from(Xcm::<()>(vec![HrmpChannelClosing {
      initiator: 1000,
      sender: 2000,
      recipient: 1000,
    }]))
    .encode(),
  }
}

fn assert_service(msg: &InboundDownwardMessage, processed: bool, queued: u64) {
  let mut successes = Vec::new();
  for record in System::events() {
    if let RuntimeEvent::MessageQueue(event) = record.event {
      match event {
        MqEvent::Processed {
          origin: AggregateMessageOrigin::Parent,
          id,
          success,
          ..
        } => {
          assert!(success);
          successes.push(id.0);
        }
        MqEvent::ProcessingFailed { .. } | MqEvent::OverweightEnqueued { .. } => {
          panic!("unexpected MQ rejection")
        }
        _ => {}
      }
    }
  }
  assert_eq!(successes, if processed { vec![id(msg)] } else { vec![] });
  let fp = crate::MessageQueue::footprint(AggregateMessageOrigin::Parent);
  assert_eq!(
    (fp.storage.count, fp.storage.size),
    (queued, queued * (32 + msg.msg.len() as u64))
  );
}

fn assert_peer(head: H256, executed: bool, admitted: bool) {
  assert_eq!(
    peers().as_slice(),
    &[Peer {
      recipient: 1000.into(),
      pending: Some(head),
      ingested: true,
      executed,
      admitted,
    }]
  );
}

fn after(
  state: &AuthoredBlock,
  msg: &InboundDownwardMessage,
  head: H256,
  processed: bool,
  queued: u64,
) {
  TestExternalities::new(state.post_state.clone()).execute_with(|| {
    assert_peer(head, false, false);
    assert_ack(state, None, None);
    assert_service(msg, processed, queued);
    assert_eq!(
      parachain_system::LastDmqMqcHead::<Runtime>::get().head(),
      head
    );
  });
}

fn assert_ack(state: &AuthoredBlock, pending: Option<H256>, emitted: Option<H256>) {
  let info = crate::ParachainSystem::collect_collation_info(&state.block.header);
  assert_eq!(
    parachain_system::PendingUpwardMessages::<Runtime>::get(),
    pending.into_iter().map(expected_ack).collect::<Vec<_>>()
  );
  assert_eq!(
    info.upward_messages,
    emitted.into_iter().map(expected_ack).collect::<Vec<_>>()
  );
  assert!(info.horizontal_messages.is_empty());
}

fn finish_replacement(
  mut previous: AuthoredBlock,
  at: u32,
  msg: &InboundDownwardMessage,
  head: H256,
) {
  for offset in 0..3 {
    let block = next(&previous, at + offset, None, head);
    TestExternalities::new(block.post_state.clone()).execute_with(|| {
      assert_peer(head, true, true);
      assert_service(msg, offset == 0, 0);
      assert_eq!(
        parachain_system::LastDmqMqcHead::<Runtime>::get().head(),
        head
      );
      assert_ack(
        &block,
        (offset == 0).then_some(head),
        (offset == 1).then_some(head),
      );
    });
    previous = block;
  }
}

fn next(
  previous: &AuthoredBlock,
  at: u32,
  body: Option<InboundDownwardMessage>,
  head: H256,
) -> AuthoredBlock {
  let parent = &previous.block.header;
  author(
    previous.post_state.clone(),
    parent,
    at,
    context(
      parent,
      at,
      body.into_iter().collect(),
      Some((1000, Some(head))),
      head,
    ),
  )
}

fn with_drain(f: impl FnOnce()) {
  use crate::configs::close_binding::TrialDrain;
  struct Reset;
  impl Drop for Reset {
    fn drop(&mut self) {
      TrialDrain::reset();
    }
  }
  with_execution(|| {
    let _reset = Reset;
    TrialDrain::set(true);
    f();
  });
}

fn expected_ack(head: H256) -> Vec<u8> {
  let mut ack = b"DEOSHACK".to_vec();
  ack.extend_from_slice(&1000u32.to_le_bytes());
  ack.extend_from_slice(head.as_bytes());
  ack
}

#[test]
fn local_ump_limits_preserve_fifo_and_retry_once() {
  use parachain_system::PendingUpwardMessages;
  with_drain(|| {
    let msg = notice(1);
    let head = MessageQueueChain::default().extend_downward(&msg).head();
    let ack = expected_ack(head);
    let small = |n: u8| (1..=n).map(|i| vec![i; 3]).collect::<Vec<_>>();
    for (prefix, projected, fits) in [
      (small(7), 74, true),
      (small(8), 78, false),
      (vec![vec![9u8; 4048]], 4096, true),
      (vec![vec![9u8; 4049]], 4097, false),
    ] {
      let mut expected = prefix.clone();
      expected.push(ack.clone());
      assert_eq!(expected.encoded_size(), projected);
      // Only ordinary backlog is preloaded, before computing the parent header.
      let mut state = reference_genesis_storage(&[]);
      state.top.insert(
        PendingUpwardMessages::<Runtime>::hashed_key().to_vec(),
        prefix.encode(),
      );
      let mut parent = parent_header_for(state.clone(), &[], 0);
      let mut emitted = Vec::new();
      for at in 1..=7 {
        let slots = match at {
          1..=3 => 0,
          4 => 1,
          _ => 8,
        };
        let bodies = if at == 1 { vec![msg.clone()] } else { vec![] };
        let data = context_capacity(
          &parent,
          at,
          bodies,
          Some((1000, Some(head))),
          head,
          (slots, 1024 * 1024),
        );
        let block = author(state, &parent, at, data);
        let admitted = at >= 4 || (fits && at >= 2);
        let end = match at {
          1..=3 => 0,
          4 => 1,
          5 => expected.len().min(6),
          _ => expected.len(),
        };
        TestExternalities::new(block.post_state.clone()).execute_with(|| {
          let info = crate::ParachainSystem::collect_collation_info(&block.block.header);
          assert!(info.horizontal_messages.is_empty());
          assert_eq!(info.upward_messages, expected[emitted.len()..end]);
          emitted.extend(info.upward_messages);
          let pending = PendingUpwardMessages::<Runtime>::get();
          assert_eq!(pending, expected[end..prefix.len() + usize::from(admitted)]);
          assert!(pending.len() <= 8 && pending.encoded_size() <= 4096);
          let rows = peers();
          assert_eq!(rows.len(), 1);
          assert_eq!(rows[0].pending, Some(head));
          assert_eq!((rows[0].executed, rows[0].admitted), (at >= 2, admitted));
        });
        parent = block.block.header;
        state = block.post_state;
      }
      assert_eq!(emitted, expected);
    }
  });
}

#[test]
fn drained_notice_enters_pending_after_ump_selection() {
  with_drain(|| {
    let genesis = reference_genesis_storage(&[]);
    let parent = parent_header_for(genesis.clone(), &[], 0);
    let msg = notice(1);
    let mut chain = MessageQueueChain::default();
    let head = chain.extend_downward(&msg).head();
    let tail = InboundDownwardMessage {
      sent_at: 1,
      msg: VersionedXcm::from(Xcm::<()>(vec![SetTopic([7; 32])])).encode(),
    };
    let end = chain.extend_downward(&tail).head();
    let binding = Some((1000, Some(head)));
    let one = author(
      genesis,
      &parent,
      1,
      context(&parent, 1, vec![msg.clone(), tail.clone()], binding, end),
    );
    after(&one, &msg, head, false, 1);
    let ack = expected_ack(head);
    for (capacity, emit_at) in [((0, 44), 4), ((1, 43), 4), ((1, 44), 3)] {
      let mut previous = &one;
      let mut blocks = Vec::new();
      for at in 2..=emit_at + 1 {
        let parent = &previous.block.header;
        let bodies = if at == 2 { vec![tail.clone()] } else { vec![] };
        let block = author(
          previous.post_state.clone(),
          parent,
          at,
          context_capacity(
            parent,
            at,
            bodies,
            binding,
            end,
            if at == 3 { capacity } else { (8, 1024 * 1024) },
          ),
        );
        TestExternalities::new(block.post_state.clone()).execute_with(|| {
          let info = crate::ParachainSystem::collect_collation_info(&block.block.header);
          assert!(info.horizontal_messages.is_empty());
          assert_eq!(
            info.upward_messages,
            if at == emit_at {
              vec![ack.clone()]
            } else {
              vec![]
            }
          );
          assert_eq!(
            parachain_system::PendingUpwardMessages::<Runtime>::get(),
            if at < emit_at {
              vec![ack.clone()]
            } else {
              vec![]
            }
          );
          let rows = peers();
          assert_eq!(rows.len(), 1);
          assert_eq!(rows[0].pending, Some(head));
          assert!(rows[0].executed && rows[0].admitted);
          assert_eq!(
            parachain_system::LastDmqMqcHead::<Runtime>::get().head(),
            end
          );
        });
        blocks.push(block);
        previous = blocks.last().unwrap();
      }
    }
  });
}

#[test]
fn queued_ack_is_retired_when_binding_is_replaced() {
  with_drain(|| {
    let genesis = reference_genesis_storage(&[]);
    let parent = parent_header_for(genesis.clone(), &[], 0);
    let first = notice(1);
    let replacement = notice(2);
    let mut chain = MessageQueueChain::default();
    let old = chain.extend_downward(&first).head();
    let current = chain.extend_downward(&replacement).head();
    let one = author(
      genesis,
      &parent,
      1,
      context(
        &parent,
        1,
        vec![first.clone()],
        Some((1000, Some(old))),
        old,
      ),
    );
    after(&one, &first, old, false, 1);
    let parent = &one.block.header;
    let two = author(
      one.post_state.clone(),
      parent,
      2,
      context_capacity(parent, 2, vec![], Some((1000, Some(old))), old, (0, 0)),
    );
    TestExternalities::new(two.post_state.clone()).execute_with(|| {
      assert_peer(old, true, true);
      assert_ack(&two, Some(old), None);
    });
    let parent = &two.block.header;
    let three = author(
      two.post_state.clone(),
      parent,
      3,
      context_capacity(
        parent,
        3,
        vec![replacement.clone()],
        Some((1000, Some(current))),
        current,
        (0, 0),
      ),
    );
    TestExternalities::new(three.post_state.clone()).execute_with(|| {
      assert_peer(current, false, false);
      assert_ack(&three, None, None);
    });
    finish_replacement(three, 4, &replacement, current);
  });
}

#[test]
fn parent_execution_precedes_refresh_but_cannot_survive_replacement() {
  with_drain(|| {
    let genesis = reference_genesis_storage(&[]);
    let parent = parent_header_for(genesis.clone(), &[], 0);
    let first = notice(1);
    let replacement = notice(2);
    assert_eq!(first.msg, replacement.msg);
    let mut chain = MessageQueueChain::default();
    let old = chain.extend_downward(&first).head();
    let current = chain.extend_downward(&replacement).head();
    assert_ne!(old, current);
    let one = author(
      genesis,
      &parent,
      1,
      context(
        &parent,
        1,
        vec![first.clone()],
        Some((1000, Some(old))),
        old,
      ),
    );
    after(&one, &first, old, false, 1);
    // Fork from the same custody: a removed channel or withdrawn request
    // must lose execution even though the old callback ran at initialization.
    for egress in [None, Some((1000, None))] {
      let parent = &one.block.header;
      let cleared = author(
        one.post_state.clone(),
        parent,
        2,
        context(parent, 2, vec![], egress, old),
      );
      TestExternalities::new(cleared.post_state.clone()).execute_with(|| {
        assert_service(&first, true, 0);
        let rows = peers();
        assert_eq!(rows.len(), usize::from(egress.is_some()));
        if let Some(row) = rows.first() {
          assert_eq!(row.recipient, ParaId::from(1000u32));
          assert!(row.pending.is_none() && !row.ingested && !row.executed && !row.admitted);
        }
        assert_ack(&cleared, None, None);
      });
      if egress.is_none() {
        let fresh = notice(3);
        let reopened_head = MessageQueueChain::default()
          .extend_downward(&first)
          .extend_downward(&fresh)
          .head();
        assert_ne!(reopened_head, old);
        let reopened = next(&cleared, 3, Some(fresh.clone()), reopened_head);
        after(&reopened, &fresh, reopened_head, false, 1);
        finish_replacement(reopened, 4, &fresh, reopened_head);
      }
    }
    let two = next(&one, 2, Some(replacement.clone()), current);
    // Inspect an independent prefix, not the measured or authored state.
    TestExternalities::new(two.pre_state.clone()).execute_with(|| {
      Executive::initialize_block(&two.block.header);
      assert_peer(old, true, false);
      assert_service(&first, true, 0);
      assert!(!parachain_system::ValidationData::<Runtime>::exists());
      apply_shared_candidate(two.block.extrinsics[0].clone())
        .unwrap()
        .unwrap();
      assert_peer(current, false, false);
      assert_service(&first, true, 1);
    });
    after(&two, &replacement, current, true, 1);
    finish_replacement(two, 3, &replacement, current);
  });
}

#[test]
fn delayed_identical_parent_notices_cannot_credit_the_wrong_head() {
  with_drain(|| {
    let genesis = reference_genesis_storage(&[]);
    let parent = parent_header_for(genesis.clone(), &[], 0);
    let first = notice(1);
    let replacement = notice(2);
    assert_eq!(id(&first), id(&replacement));
    let mut chain = MessageQueueChain::default();
    let old = chain.extend_downward(&first).head();
    let current = chain.extend_downward(&replacement).head();
    assert_ne!(old, current);
    let one = author(
      genesis,
      &parent,
      1,
      context(
        &parent,
        1,
        vec![first.clone()],
        Some((1000, Some(old))),
        old,
      ),
    );
    after(&one, &first, old, false, 1);
    // Test-only Yield leaves both authentic arrivals in FIFO custody.
    DeferHead::set(Some(old));
    let two = next(&one, 2, Some(replacement.clone()), current);
    after(&two, &replacement, current, false, 2);
    DeferHead::set(Some(current));
    let three = next(&two, 3, None, current);
    // Successful old callback, same sender/recipient/initiator and body hash.
    // Recipient-only matching would incorrectly mark the replacement here.
    after(&three, &replacement, current, true, 1);
    DeferHead::reset();
    finish_replacement(three, 4, &replacement, current);
  });
}
