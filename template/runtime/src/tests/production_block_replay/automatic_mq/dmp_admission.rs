//! Pre-work screen, then a FIFO handoff model. No alternate production block validator.
use super::*;
use parachain_system::parachain_inherent::{
  AbridgedInboundDownwardMessages, InboundDownwardMessages,
};

pub(super) fn residue() -> Weight {
  use crate::configs::{
    DmpFixedWeight, FixedBlockWeight, XcmpRegisteredFixedWeight,
    governance_config::GovernanceFixedWeight,
  };
  // Remove only the owners to be requalified. Leave the entire old MQ service reservation in K+MQ.
  let retained = FixedBlockWeight::get()
    .checked_sub(&GovernanceFixedWeight::get())
    .unwrap()
    .checked_sub(&DmpFixedWeight::get())
    .unwrap()
    .checked_sub(&XcmpRegisteredFixedWeight::get())
    .unwrap();
  (crate::MAXIMUM_BLOCK_WEIGHT / 4)
    .checked_sub(&retained)
    .unwrap()
}

// The wrapper, Basic and fixed paid sibling from the two wide frontier fixtures, not a global bound.
const OTHER: usize = 2244;
fn envelope(k: usize, max_body: usize) -> usize {
  OTHER + wire_bound(k, COUNT - k, usize::MAX, max_body)
}

#[test]
fn screen_one_funded_fifo_head_before_pricing_or_replay() {
  use crate::configs::{
    DmpFixedWeight, XcmpRegisteredFixedWeight,
    governance_config::MaxGovernancePendingEnactmentsPerBlock,
  };
  use pallet_governance::WeightInfo as _;
  type G = crate::weights::pallet_governance::SubstrateWeight<Runtime>;
  let room = residue();
  assert_eq!(room, Weight::from_parts(135_611_466_000, 1_071_341));
  let context = DmpFixedWeight::get() + XcmpRegisteredFixedWeight::get();
  assert_eq!(
    context.ref_time().checked_sub(room.ref_time()),
    Some(67_904_842_000)
  );
  let m = polkadot_sdk::pallet_message_queue::MaxMessageLenOf::<Runtime>::get() as usize;
  let control = G::service_pending_enactments(MaxGovernancePendingEnactmentsPerBlock::get())
    + G::service_epoch_catch_up();
  let after = room.checked_sub(&control).unwrap();
  let kmax = |available: u64| {
    (1..=COUNT)
      .rev()
      .find(|&k| envelope(k, m) as u64 <= available)
  };
  assert_eq!(kmax(room.proof_size()), Some(10));
  assert_eq!(kmax(after.proof_size()), Some(9));
  assert_eq!(kmax(envelope(1, m) as u64 - 1), None);
  assert_eq!(envelope(1, m), 108_873);
  assert_eq!(envelope(9, m), 952_385);
  assert_eq!(envelope(10, m), 1_057_824);
  let edge = after
    .checked_sub(&Weight::from_parts(0, envelope(1, m) as u64))
    .unwrap();
  let rule = TrialRule {
    slots: 1,
    max_body: m,
    formation: Some(FormationDomain::fixture(m)),
    room: after,
    nonwire: Some(edge),
  };
  assert_eq!(rule.count_for(COUNT), Some(1));
  for unqualified in [
    None,
    Some(context),
    Some(edge + Weight::from_parts(1, 0)),
    Some(edge + Weight::from_parts(0, 1)),
  ] {
    assert!(
      TrialRule {
        nonwire: unqualified,
        ..rule
      }
      .count_for(COUNT)
      .is_none()
    );
  }
  // For an ordinary larger relay head, even the first turn cannot blindly promise MQ handoff.
  assert!(RELAY_BODY > m && envelope(1, RELAY_BODY) as u64 > after.proof_size());
  println!(
    "NARROW_SCREEN room={room:?} control={control:?} after_control={after:?} one_bytes={} one_head_nonwire_room={} unchanged_context_time_deficit={}",
    envelope(1, m),
    after.proof_size() - envelope(1, m) as u64,
    context.ref_time() - room.ref_time()
  );
}

// A shared fixed count is checkable from the compressed call. A maximal byte-greedy prefix
// depending on the length of the next opaque hash is not. k=1 is a progress probe, not a limit.
// Test premises about ALL queued bodies, not fields supplied by the block author. A lower
// current cap alone does not establish these for bodies retained from an earlier configuration.
#[derive(Clone, Copy)]
struct FormationDomain {
  body_bytes: usize,
  entries: usize,
}
impl FormationDomain {
  fn unchanged_ordinary_relay(body_bytes: usize) -> Self {
    Self {
      body_bytes,
      entries: polkadot_sdk::sp_core::MAX_POSSIBLE_ALLOCATION as usize / body_bytes + 1,
    }
  }
  // Prospective relay formation rule for the empty-genesis model only. A refusal returns
  // the original body before changing either queue or head; this is not stock relay code.
  fn try_append(
    self,
    queue: &mut std::collections::VecDeque<InboundDownwardMessage>,
    head: &mut MessageQueueChain,
    body: InboundDownwardMessage,
  ) -> Result<(), InboundDownwardMessage> {
    if queue.len() >= self.entries || !(1..=self.body_bytes).contains(&body.msg.len()) {
      return Err(body);
    }
    head.extend_downward(&body);
    queue.push_back(body);
    Ok(())
  }
  // Only the synthetic FIFO generator jointly constrains sizes and queued count this way.
  fn fixture(body_bytes: usize) -> Self {
    Self {
      body_bytes,
      entries: COUNT,
    }
  }
}

#[derive(Clone, Copy)]
struct TrialRule {
  slots: usize,
  max_body: usize,
  formation: Option<FormationDomain>,
  room: Weight,
  // Complete assumed parent-bound non-wire cost for this slot count, not a measured price.
  nonwire: Option<Weight>,
}
impl TrialRule {
  fn count_for(self, n: usize) -> Option<usize> {
    let formed = self.formation?;
    if formed.body_bytes > self.max_body
      || formed.entries > COUNT
      || n > formed.entries
      || !(1..=COUNT).contains(&self.slots)
    {
      return None;
    }
    let quote = self.nonwire?.checked_add(&Weight::from_parts(
      0,
      envelope(self.slots, self.max_body) as u64,
    ))?;
    quote.all_lte(self.room).then(|| n.min(self.slots))
  }
}
fn split(
  queue: &[InboundDownwardMessage],
  rule: TrialRule,
) -> Option<AbridgedInboundDownwardMessages> {
  let f = rule.count_for(queue.len())?;
  if queue
    .iter()
    .any(|v| v.msg.is_empty() || v.msg.len() > rule.max_body)
  {
    return None;
  }
  let mut full_bytes = queue[..f].iter().map(|m| m.msg.len()).sum();
  Some(InboundDownwardMessages::new(queue.to_vec()).into_abridged(&mut full_bytes))
}
fn check(
  call: &AbridgedInboundDownwardMessages,
  rule: TrialRule,
  prior: &MessageQueueChain,
  relay_head: H256,
) -> Option<MessageQueueChain> {
  let (full, hashes) = call.messages();
  if full.len() != rule.count_for(full.len().checked_add(hashes.len())?)?
    || full
      .iter()
      .any(|v| v.msg.is_empty() || v.msg.len() > rule.max_body)
  {
    return None;
  }
  if OTHER + call.encoded_size() > envelope(rule.slots, rule.max_body) {
    return None;
  }
  let mut prefix = prior.clone();
  for v in full {
    prefix.extend_downward(v);
  }
  let mut head = prefix.clone();
  for v in hashes {
    head.extend_with_hashed_msg(v);
  }
  (head.head() == relay_head).then_some(prefix)
}

#[test]
fn stock_relay_formation_does_not_authorize_the_narrow_fifo_promise() {
  let m = polkadot_sdk::pallet_message_queue::MaxMessageLenOf::<Runtime>::get() as usize;
  let stock = FormationDomain::unchanged_ordinary_relay(RELAY_BODY);
  let lowered = FormationDomain::unchanged_ordinary_relay(m);
  assert_eq!((stock.body_bytes, stock.entries), (1_048_576, 33));
  assert_eq!((lowered.body_bytes, lowered.entries), (105_467, 319));
  // floor(A/B)+1 <= COUNT iff B > A/COUNT for positive integral body cap B.
  let least_body_for_depth = polkadot_sdk::sp_core::MAX_POSSIBLE_ALLOCATION as usize / COUNT + 1;
  assert_eq!(least_body_for_depth, 1_016_801);
  assert!(m < least_body_for_depth);
  assert_eq!(
    FormationDomain::unchanged_ordinary_relay(least_body_for_depth - 1).entries,
    COUNT + 1
  );
  assert_eq!(
    FormationDomain::unchanged_ordinary_relay(least_body_for_depth).entries,
    COUNT
  );
  // Even free non-wire work would not repair the missing formation invariant. No receipt,
  // mutation, oversized input or stock block execution is needed for the negative result.
  let rule = TrialRule {
    slots: 1,
    max_body: m,
    formation: None,
    room: residue(),
    nonwire: Some(Weight::zero()),
  };
  for formation in [None, Some(stock), Some(lowered)] {
    assert_eq!(TrialRule { formation, ..rule }.count_for(2), None);
  }
  assert_eq!(
    TrialRule {
      formation: Some(FormationDomain::fixture(m)),
      ..rule
    }
    .count_for(2),
    Some(1)
  );
}

#[test]
fn narrowed_count_hands_off_each_due_head_while_new_bodies_arrive() {
  let m = polkadot_sdk::pallet_message_queue::MaxMessageLenOf::<Runtime>::get() as usize;
  // Exact synthetic edge for the custody exercise only. No physical cost is inferred from it.
  let room = residue();
  let wire = Weight::from_parts(0, envelope(1, m) as u64);
  let domain = FormationDomain::fixture(m);
  let rule = TrialRule {
    slots: 1,
    max_body: m,
    formation: Some(domain),
    room,
    nonwire: room.checked_sub(&wire),
  };
  let message = |i: usize| {
    let mut packet = sized_message(i as u8, if i == 0 { m } else { 256 });
    packet.sent_at = 2 + i.saturating_sub(COUNT - 1) as u32;
    packet
  };
  let mut queue = std::collections::VecDeque::new();
  let mut relay = MessageQueueChain::default();
  let mut over = message(0);
  over.msg.push(0); // opaque formation check only; never dispatched
  let refused = domain
    .try_append(&mut queue, &mut relay, over.clone())
    .unwrap_err();
  assert_eq!(refused, over);
  assert!(queue.is_empty());
  assert_eq!(relay.head(), MessageQueueChain::default().head());
  for v in (0..COUNT).map(message) {
    domain.try_append(&mut queue, &mut relay, v).unwrap();
  }
  let mut delivered = MessageQueueChain::default();
  TestExternalities::new(reference_genesis_storage(&[])).execute_with(|| {
    for turn in 0..=COUNT {
      assert_eq!(queue.len(), COUNT);
      let old_head = relay.head();
      let fresh = message(COUNT + turn);
      let retry = domain
        .try_append(&mut queue, &mut relay, fresh.clone())
        .unwrap_err();
      assert_eq!(retry, fresh);
      assert_eq!(queue.len(), COUNT);
      assert_eq!(relay.head(), old_head);
      let call = split(queue.make_contiguous(), rule).unwrap();
      if turn == 0 {
        assert_eq!(OTHER + call.encoded_size(), envelope(1, m));
      }
      // Independent receiver has the call and an expected relay head, not the source bodies.
      let next = check(&call, rule, &delivered, relay.head())
        .expect("agreed one-head quote and authentic suffix");
      let (full, hashes) = call.messages();
      assert_eq!(hashes.len(), COUNT - 1);
      assert_eq!(full, &[message(turn)]);
      assert!(
        check(
          &call,
          TrialRule {
            slots: 2,
            nonwire: Some(Weight::zero()),
            ..rule
          },
          &delivered,
          relay.head()
        )
        .is_none()
      );
      let origin = AggregateMessageOrigin::Parent;
      let before = crate::MessageQueue::footprint(origin.clone()).storage;
      crate::MessageQueue::enqueue_message(
        full[0].msg.as_slice().try_into().unwrap(),
        origin.clone(),
      );
      let after = crate::MessageQueue::footprint(origin).storage;
      assert_eq!(
        (after.count, after.size),
        (before.count + 1, before.size + full[0].msg.len() as u64)
      );
      // Only a successful handoff releases relay ownership. All suffix bodies remain relay-owned.
      delivered = next;
      assert_eq!(queue.pop_front().unwrap(), full[0]);
      domain.try_append(&mut queue, &mut relay, retry).unwrap();
    }
  });
  assert_eq!(queue.front(), Some(&message(COUNT + 1)));
}
