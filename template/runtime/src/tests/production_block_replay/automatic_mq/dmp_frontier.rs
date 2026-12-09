//! Conditional wire/link frontier, not a physical Weight or an all-relay-proof bound.
use super::*;

#[path = "dmp_admission.rs"]
mod dmp_admission;

// rococo-local's unchanged 1 MiB DMP setting. can_queue_downward_message tests old length
// with `>` (not `>=`), so ordinary sequential enqueues from empty can reach threshold + 1.
const RELAY_BODY: usize = 1 << 20;
const COUNT: usize = polkadot_sdk::sp_core::MAX_POSSIBLE_ALLOCATION as usize / RELAY_BODY + 1;

fn wire_bound(full: usize, hashes: usize, limit: usize, max_body: usize) -> usize {
  // Counts are below 64. Each full entry: u32 height + <=4-byte SCALE length + body.
  // A hash entry: u32 height + H256. Includes both SCALE vector counts, not Basic or HRMP.
  2 + (full * max_body).min(limit) + 8 * full + 36 * hashes
}

#[test]
fn wide_predecessor_and_current_snapshot_replay_the_two_wire_link_corners() {
  let signer = polkadot_sdk::sp_keyring::Sr25519Keyring::Alice.pair();
  let para = ParaId::from(1000u32);
  let amount = 10_000 * crate::EXISTENTIAL_DEPOSIT;
  let bob = polkadot_sdk::sp_keyring::Sr25519Keyring::Bob.to_account_id();
  let side = VersionedXcm::from(paid_transfer(amount, &bob).1).encode();
  let (genesis, _) = funded_genesis(&signer, para, amount, &side);
  let ancestor = parent_header_for(genesis.clone(), &[], 0);
  let wide = &[1001, 1002, 1003];
  let mut queues = RelayQueues::default();
  let author = |s, p: &Header, n, data| {
    author_complete_block_after_with_context(
      s,
      &[],
      p,
      n,
      UserDemand::ActorOnly,
      &signer,
      0,
      &BTreeMap::new(),
      &[],
      data,
    )
  };
  let old = author(
    genesis,
    &ancestor,
    1,
    context_with_messages(&ancestor, 1, vec![dmp(1)], None, &mut queues, wide),
  );
  TestExternalities::new(old.post_state.clone()).execute_with(|| {
    let old = parachain_system::RelevantMessagingState::<Runtime>::get().unwrap();
    assert_eq!(
      (old.ingress_channels.len(), old.egress_channels.len()),
      (4, 4)
    );
  });
  let limit = crate::MAXIMUM_BLOCK_WEIGHT.proof_size() as usize / 6;
  let max_body = polkadot_sdk::pallet_message_queue::MaxMessageLenOf::<Runtime>::get() as usize;
  assert_eq!((COUNT, limit, max_body), (33, 1_747_626, 105_467));
  let short = limit / max_body;
  let long = short + 1;
  // No count pair (including no suffix) may escape both corners of this TWO-metric projection.
  // A stock-author split needs a first deferred body larger than the unspent allowance.
  for f in 0..=COUNT {
    for h in 0..=COUNT - f {
      if h != 0 && (f + 1) * max_body <= limit {
        continue;
      }
      let w = wire_bound(f, h, limit, max_body);
      assert!(
        [short, long]
          .into_iter()
          .any(|k| h <= COUNT - k && w <= wire_bound(k, COUNT - k, limit, max_body))
      );
    }
  }
  let mut framing = None;
  for f in [short, long] {
    let h = COUNT - f;
    let bytes = (f * max_body).min(limit);
    let full: Vec<_> = (0..f)
      .map(|i| sized_message(i as u8, bytes / f + usize::from(i < bytes % f)))
      .collect();
    let suffix: Vec<_> = (f..COUNT)
      .map(|i| sized_message(i as u8, max_body))
      .collect();
    let mut messages = full.clone();
    messages.extend_from_slice(&suffix);
    let mut q = queues.clone();
    let data = context_with_messages(&old.block.header, 2, messages, Some(&side), &mut q, wide);
    let authored = author(old.post_state.clone(), &old.block.header, 2, data);
    assert_complete_block_replays_with_aura(&authored);
    TestExternalities::new(authored.pre_state.clone()).execute_with(|| {
      assert!(
        <Runtime as BlockBuilder<Block>>::check_inherents(
          authored.block.clone().into(),
          authored.inherent_data.clone()
        )
        .ok()
      )
    });
    let xt = &authored.block.extrinsics[0];
    let RuntimeCall::ParachainSystem(parachain_system::Call::set_validation_data {
      data,
      inbound_messages_data,
    }) = &xt.function
    else {
      panic!("expected context first")
    };
    let down = &inbound_messages_data.downward_messages;
    let (got, hashes) = down.messages();
    assert_eq!(got, &full[..]);
    assert_eq!(hashes.len(), h);
    let wire = wire_bound(f, h, limit, max_body);
    assert_eq!(down.encoded_size(), wire);
    // Both lengths lie in the same outer SCALE framing class. Sibling bytes, proof length,
    // other Basic fields' widths and every wrapper must actually match, not just channel count.
    let call = xt.function.encoded_size();
    let extra = xt.encoded_size() - wire;
    let deficit = (xt.encoded_size() as u64).checked_sub(dmp_admission::residue().proof_size());
    assert_eq!(deficit, Some(if f == short { 619_117 } else { 679_243 }));
    assert_eq!(
      (call - wire, extra, data.relay_chain_state.encoded_size()),
      (2_239, 2_244, 1_928)
    );
    let common = (
      extra,
      inbound_messages_data.horizontal_messages.encode(),
      data.relay_chain_state.encoded_size(),
    );
    assert_eq!(framing.get_or_insert_with(|| common.clone()), &common);
    let mut prefix = TestExternalities::new(authored.pre_state.clone());
    prefix.execute_with(|| {
      Executive::initialize_block(&authored.block.header);
      assert!(System::remaining_block_weight().remaining().proof_size() >= limit as u64);
      assert_eq!(
        <Runtime as BlockBuilder<Block>>::inherent_extrinsics(authored.inherent_data.clone())[0]
          .encode(),
        xt.encode()
      );
    });
    TestExternalities::new(authored.post_state.clone()).execute_with(|| {
      let now = parachain_system::RelevantMessagingState::<Runtime>::get().unwrap();
      assert_eq!(
        (now.ingress_channels.len(), now.egress_channels.len()),
        (4, 4)
      );
      assert_eq!(now.dmq_mqc_head, q.downward.head());
      let parent = crate::MessageQueue::footprint(AggregateMessageOrigin::Parent);
      assert_eq!(
        (parent.storage.count, parent.storage.size),
        (f as u64, bytes as u64)
      );
      assert_eq!(
        crate::MessageQueue::footprint(AggregateMessageOrigin::Sibling(para))
          .storage
          .count,
        1
      );
    });
    // This is ONLY the author's to_compressed leaf on already decoded bodies. Exclude setup,
    // validation, execution, root and commit. Never add this to the extrinsic's RefTime.
    let mut samples = Vec::new();
    for i in 0..5 {
      let start = std::time::Instant::now();
      let prepared: Vec<_> = suffix.iter().map(HashedMessage::from).collect();
      let ns = start.elapsed().as_nanos();
      assert_eq!(&prepared[..], hashes);
      if i != 0 {
        samples.push(ns);
      }
    }
    println!(
      "DMP_FRONTIER full={f} hashes={h} body={bytes} dmp_wire={wire} call={call} xt={} relay={} old_current_each=4 author_hash_body_bytes={} author_hash_native_ns={samples:?}",
      xt.encoded_size(),
      data.relay_chain_state.encoded_size(),
      h * max_body
    );
  }
}

#[test]
fn two_max_bounded_dmp_bodies_accepted_by_stock_author_and_validator_exceed_205405_pre_exec_room() {
  // Reachable on exact deos-bounded-dmp (BOUNDED_DMP_BODY_BYTES = 105_467, BOUNDED_DMP_DEPTH = 33).
  // Measures exact stock author inclusion & stock validator acceptance on the same parent against the
  // 205_405 B pre-execution ProofSize headroom of frozen candidate 1f703f2a (stock old MQ untouched),
  // without double-counting relay_proof (already inside set_validation_data call/xt).
  let max_body = polkadot_sdk::pallet_message_queue::MaxMessageLenOf::<Runtime>::get() as usize;
  assert_eq!(max_body, 105_467);
  let stock_author_limit = crate::MAXIMUM_BLOCK_WEIGHT.proof_size() as usize / 6;
  assert_eq!(stock_author_limit, 1_747_626);
  let pre_exec_room = 205_405usize;

  let signer = polkadot_sdk::sp_keyring::Sr25519Keyring::Alice.pair();
  let para = ParaId::from(1000u32);
  let amount = 10_000 * crate::EXISTENTIAL_DEPOSIT;
  let bob = polkadot_sdk::sp_keyring::Sr25519Keyring::Bob.to_account_id();
  let side = VersionedXcm::from(paid_transfer(amount, &bob).1).encode();
  let (genesis, _) = funded_genesis(&signer, para, amount, &side);
  let ancestor = parent_header_for(genesis.clone(), &[], 0);
  let mut queues = RelayQueues::default();

  let author = |s, p: &Header, n, data| {
    author_complete_block_after_with_context(
      s,
      &[],
      p,
      n,
      UserDemand::ActorOnly,
      &signer,
      0,
      &BTreeMap::new(),
      &[],
      data,
    )
  };
  let parent = author(
    genesis,
    &ancestor,
    1,
    context_with_messages(&ancestor, 1, vec![dmp(1)], None, &mut queues, &[]),
  );

  let measure = |k: usize| {
    let msgs: Vec<InboundDownwardMessage> =
      (0..k).map(|i| sized_message(i as u8, max_body)).collect();
    let mut q = queues.clone();
    let data = context_with_messages(&parent.block.header, 2, msgs.clone(), None, &mut q, &[]);
    let authored = author(parent.post_state.clone(), &parent.block.header, 2, data);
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
      data: pvd_data,
      inbound_messages_data,
    }) = &xt.function
    else {
      panic!("expected ParachainSystem::set_validation_data first");
    };
    let down = &inbound_messages_data.downward_messages;
    let (full, hashed) = down.messages();
    assert_eq!((full.len(), hashed.len()), (k, 0));
    let all_inh: usize = authored
      .block
      .extrinsics
      .iter()
      .map(|e| e.encoded_size())
      .sum();
    (
      down.encoded_size(),
      pvd_data.relay_chain_state.encoded_size(),
      xt.function.encoded_size(),
      xt.encoded_size(),
      all_inh,
    )
  };

  let (wire1, relay1, call1, xt1, inh1) = measure(1);
  let (wire2, relay2, call2, xt2, inh2) = measure(2);
  assert_eq!(
    (wire1, relay1, call1, xt1, inh1),
    (105_477, 1_429, 107_105, 107_110, 107_120)
  );
  assert_eq!(
    (wire2, relay2, call2, xt2, inh2),
    (210_952, 1_429, 212_580, 212_585, 212_595)
  );
  // 2x 105,467 B exceeds 205,405 B by PURE ENCODED LENGTH ALONE (no relay_proof double-count!):
  assert_eq!(wire2 - pre_exec_room, 5_547);
  assert_eq!(call2 - pre_exec_room, 7_175);
  assert_eq!(xt2 - pre_exec_room, 7_180);
  assert_eq!(inh2 - pre_exec_room, 7_190);
  // Adding 136,966 B non-wire ParachainSystem bounded proof exceeds 205,405 B even for 1x 105,467 B:
  let nonwire_para_proof = 136_966usize;
  assert_eq!(inh1 + nonwire_para_proof - pre_exec_room, 38_681);
  assert_eq!(inh2 + nonwire_para_proof - pre_exec_room, 144_156);
}
