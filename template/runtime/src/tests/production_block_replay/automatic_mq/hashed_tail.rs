//! Compare DMP page occupancy and the work of checking deferred message commitments.
use super::*;
use cumulus_primitives_parachain_inherent::HashedMessage;

#[path = "dmp_frontier.rs"]
mod dmp_frontier;
#[cfg(not(feature = "benchmark-authority-scaffolding"))]
#[path = "joint_dmp.rs"]
mod joint_dmp;
#[path = "single_head.rs"]
mod single_head;

fn check_downward_registration(count: u32) -> Weight {
  let declared = Weight::from_parts(501_735_000 + 25_300_108 * u64::from(count), 8_013);
  let charges: Vec<_> = System::events()
    .into_iter()
    .filter_map(|record| match record.event {
      RuntimeEvent::ParachainSystem(parachain_system::Event::DownwardMessagesProcessed {
        weight_used,
        ..
      }) => Some(weight_used),
      _ => None,
    })
    .collect();
  assert_eq!(charges, [declared]);
  assert_eq!(
    parachain_system::ProcessedDownwardMessages::<Runtime>::get(),
    count
  );
  declared
}

fn alternating_bodies(count: u32) -> Vec<InboundDownwardMessage> {
  let max = polkadot_sdk::pallet_message_queue::MaxMessageLenOf::<Runtime>::get() as usize;
  (0..count)
    .map(|i| sized_message(i as u8, if i % 2 == 0 { 256 } else { max }))
    .collect()
}

#[test]
fn alternating_dmp_bodies_fill_33_authored_or_99_supplied_parent_pages() {
  use parachain_system::parachain_inherent::InboundDownwardMessages;
  use polkadot_sdk::{
    frame_support::traits::Get,
    pallet_message_queue::{Config, MaxMessageLenOf},
  };
  let heap = <Runtime as Config>::HeapSize::get();
  let max = MaxMessageLenOf::<Runtime>::get();
  assert_eq!((heap, max, heap - max), (105_472, 105_467, 5));
  let limit = crate::MAXIMUM_BLOCK_WEIGHT.proof_size() as usize / 6;
  assert_eq!(limit, 1_747_626);
  let genesis = reference_genesis_storage(&[]);
  let parent = parent_header_for(genesis.clone(), &[], 0);
  // Consensus read, empty segment pruning and the no-HRMP branch.
  let caller = <Runtime as polkadot_sdk::frame_system::Config>::DbWeight::get().reads_writes(4, 3);
  for (offered, count) in [(33u32, 33u32), (99, 33), (99, 99)] {
    // Both sizes are typed, individually tagged XCM. Each large item fills its heap.
    let messages = alternating_bodies(offered);
    let bodies = &messages[..count as usize];
    let bytes = bodies.iter().map(|m| m.msg.len()).sum::<usize>();
    assert_eq!(bytes, if count == 33 { 1_691_824 } else { 5_180_683 });
    let mut prefix = MessageQueueChain::default();
    for msg in bodies {
      prefix.extend_downward(msg);
    }
    let mut relay = RelayQueues::default();
    let data = context_with_hrmp_packets(
      &parent,
      (1, 2),
      messages.clone(),
      Vec::new(),
      &mut relay,
      &[],
    );
    TestExternalities::new(genesis.clone()).execute_with(|| {
      let header = context_header(&parent, 1);
      Executive::initialize_block(&header);
      let origin = AggregateMessageOrigin::Parent;
      assert_eq!(
        crate::MessageQueue::footprint(origin.clone()),
        Default::default()
      );
      let mut extrinsics = <Runtime as BlockBuilder<Block>>::inherent_extrinsics(data.clone());
      let RuntimeCall::ParachainSystem(parachain_system::Call::set_validation_data {
        inbound_messages_data,
        ..
      }) = &mut extrinsics[0].function
      else {
        panic!("expected context first")
      };
      let down = &mut inbound_messages_data.downward_messages;
      let (full, hashes) = down.messages();
      assert_eq!(full, &messages[..33]);
      assert_eq!(
        hashes,
        messages[33..]
          .iter()
          .map(HashedMessage::from)
          .collect::<Vec<_>>()
      );
      if count == 99 {
        // Supplied full vector only. The stock constructor deferred 66 bodies
        // from this same synthetic offer. No relay formation claim.
        assert!(bytes > limit);
        let mut budget = bytes;
        *down = InboundDownwardMessages::new(messages.clone()).into_abridged(&mut budget);
        assert_eq!(budget, 0);
      } else {
        assert!(bytes < limit);
      }
      let block = Block { header, extrinsics };
      let xt = &block.extrinsics[0];
      let class = xt.get_dispatch_info().class;
      let cap = *crate::configs::RuntimeBlockLength::get().max.get(class);
      assert_eq!(cap, 5_242_880);
      let len = xt.encoded_size();
      assert!(System::block_size() as usize + len <= cap as usize);
      assert!(<Runtime as BlockBuilder<Block>>::check_inherents(block.clone().into(), data).ok());
      let before = System::block_weight().total();
      apply_context(xt.clone());
      let charged = System::block_weight().total().checked_sub(&before).unwrap();
      let downward = check_downward_registration(count);
      let overhead = frame_overhead(class, len);
      let other = charged.checked_sub(&downward).unwrap().checked_sub(&overhead).unwrap();
      assert_eq!(other, caller);
      let max = crate::MAXIMUM_BLOCK_WEIGHT;
      assert_eq!(charged.ref_time() > max.ref_time() / 4, count == 99);
      assert_eq!(charged.proof_size() > max.proof_size() / 4, count == 99);
      println!("DMP_PAGE_LEDGER offered={offered} full={count} wire={len} charge={charged:?} dmp={downward:?} overhead={overhead:?} other={other:?}");
      let queue = crate::MessageQueue::footprint(origin.clone());
      assert_eq!((queue.pages, queue.ready_pages), (count, count));
      assert_eq!(
        (queue.storage.count, queue.storage.size),
        (u64::from(count), bytes as u64)
      );
      for (i, body) in bodies.iter().enumerate() {
        parent_dmp::assert_parent_page(i as u32, &[&body.msg], 0);
      }
      let cursor = parachain_system::LastProcessedDownwardMessage::<Runtime>::get().unwrap();
      assert_eq!((cursor.sent_at, cursor.reverse_idx), (2, offered - count));
      assert_eq!(parachain_system::LastDmqMqcHead::<Runtime>::get().head(), prefix.head());
      assert_eq!(prefix.head() == relay.downward.head(), offered == count);
    });
  }
}

#[test]
fn deferred_dmp_links_do_not_change_delivered_messages() {
  let signer = polkadot_sdk::sp_keyring::Sr25519Keyring::Alice.pair();
  let para = ParaId::from(1000u32);
  let bob = polkadot_sdk::sp_keyring::Sr25519Keyring::Bob.to_account_id();
  let amount = 10_000 * crate::EXISTENTIAL_DEPOSIT;
  let body = VersionedXcm::from(paid_transfer(amount, &bob).1).encode();
  let (genesis, _) = funded_genesis(&signer, para, amount, &body);
  let ancestor = parent_header_for(genesis.clone(), &[], 0);
  let author = |s, p: &Header, n, i| {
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
      i,
    )
  };
  let mut baseline = RelayQueues::default();
  let old = author(
    genesis,
    &ancestor,
    1,
    context_with_messages(&ancestor, 1, vec![dmp(1)], None, &mut baseline, &[]),
  );
  let full: Vec<_> = (0..26).map(|i| sized_message(i, 65536)).collect();
  let mut delivered = baseline.downward.clone();
  for m in &full {
    delivered.extend_downward(m);
  }
  let mut matched = None;
  let mut rows = Vec::new();
  let mut measurements = Vec::new();
  for parts in [1usize, 4] {
    let mut suffix = vec![sized_message(26, 65536)];
    suffix.extend((0..parts).map(|i| sized_message(27 + i as u8, 4096 / parts)));
    assert_eq!(suffix.iter().map(|m| m.msg.len()).sum::<usize>(), 69632);
    let mut msgs = full.clone();
    msgs.extend_from_slice(&suffix);
    // rococo-local: 1 MiB maximum individual DMP and a 32 MiB / 1 MiB queue count threshold.
    assert!(msgs.len() <= 32 && msgs.iter().all(|m| m.encoded_size() <= 1024 * 1024));
    let mut q = baseline.clone();
    let data = context_with_messages(&old.block.header, 2, msgs, Some(&body), &mut q, &[]);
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
    let (actual, hashes) = inbound_messages_data.downward_messages.messages();
    assert_eq!(actual, &full[..]);
    assert_eq!(
      hashes,
      suffix.iter().map(HashedMessage::from).collect::<Vec<_>>()
    );
    let (side, sh) = inbound_messages_data.horizontal_messages.messages();
    assert_eq!((side.len(), sh.len()), (1, 0));
    let mut head = delivered.clone();
    for h in hashes {
      head.extend_with_hashed_msg(h);
    }
    assert_eq!(head.head(), q.downward.head());
    let mut ext = TestExternalities::new(authored.pre_state.clone());
    ext.execute_with(|| {
      Executive::initialize_block(&authored.block.header);
      let collection_limit = (crate::MAXIMUM_BLOCK_WEIGHT.proof_size() / 6)
        .min(System::remaining_block_weight().remaining().proof_size());
      assert_eq!(collection_limit, 1_747_626);
      // With this prefix even four ordinary rococo-local HRMP queues fit before abridging;
      // HRMP has at least one collection allowance of its own, independent of DMP use.
      assert!(4 * 8192 < collection_limit);
      assert!(System::events().iter().any(|r|matches!(&r.event,RuntimeEvent::MessageQueue(polkadot_sdk::pallet_message_queue::Event::Processed {id: key, origin:AggregateMessageOrigin::Parent, success:true,..}) if key.0==id(&dmp(1)))));
      assert_eq!(crate::MessageQueue::footprint(AggregateMessageOrigin::Parent).storage.count,0);
    });
    ext.commit_all().unwrap();
    let (snapshot, root) = ext.into_raw_snapshot();
    let fresh = || TestExternalities::from_raw_snapshot(snapshot.clone(), root, StateVersion::V1);
    fresh().execute_with(|| {
      assert_eq!(
        <Runtime as BlockBuilder<Block>>::inherent_extrinsics(authored.inherent_data.clone())[0]
          .encode(),
        xt.encode()
      )
    });
    let mut ext = fresh();
    let (end, proof) = ext.execute_and_prove(|| apply_context(xt.clone()));
    let compact = proof.to_compact_proof::<BlakeTwo256>(root).unwrap();
    ext.commit_all().unwrap();
    ext.execute_with(|| {
      let parent = crate::MessageQueue::footprint(AggregateMessageOrigin::Parent);
      let sibling = crate::MessageQueue::footprint(AggregateMessageOrigin::Sibling(para));
      assert_eq!(
        (parent.storage.count, parent.storage.size),
        (26, 26 * 65536)
      );
      assert_eq!(sibling.storage.count, 1);
      let stored = parachain_system::RelevantMessagingState::<Runtime>::get().unwrap();
      assert_eq!(stored.dmq_mqc_head, head.head());
      assert_eq!(
        parachain_system::LastDmqMqcHead::<Runtime>::get().head(),
        delivered.head()
      );
      let charge = check_downward_registration(26);
      let cursor = parachain_system::LastProcessedDownwardMessage::<Runtime>::get().unwrap();
      assert_eq!(
        (cursor.sent_at, cursor.reverse_idx),
        (2, hashes.len() as u32)
      );
      let common = (
        root,
        parent,
        sibling,
        charge,
        side.encode(),
        stored.ingress_channels.encode(),
        stored.egress_channels.encode(),
        data.relay_chain_state.encoded_size(),
      );
      assert_eq!(matched.get_or_insert_with(|| common.clone()), &common);
    });
    rows.push((xt.encoded_size(), hashes.encode().len()));
    println!(
      "DMP_TAIL hashes={} full={} deferred_body_bytes=69632 xt={} relay={} local_raw={} local_compact={}",
      hashes.len(),
      actual.len(),
      xt.encoded_size(),
      data.relay_chain_state.encoded_size(),
      proof.encoded_size(),
      compact.encoded_size()
    );
    measurements.push((snapshot, root, xt.clone(), end, hashes.len()));
  }
  assert_eq!(rows[1].0 - rows[0].0, rows[1].1 - rows[0].1); // No second relay proof or full payload charge.
  for (i, arm) in [0, 1, 0, 1, 1, 0, 1, 0, 0, 1].into_iter().enumerate() {
    let (s, root, xt, end, n) = &measurements[arm];
    let mut ext = TestExternalities::from_raw_snapshot(s.clone(), *root, StateVersion::V1);
    let call = xt.clone();
    let start = std::time::Instant::now();
    let actual = ext.execute_with(|| apply_context(call));
    ext.commit_all().unwrap();
    let ns = start.elapsed().as_nanos();
    if &actual != end {
      let to_hex = |b: &[u8]| {
        format!(
          "{}",
          polkadot_sdk::sp_core::hexdisplay::HexDisplay::from(&b)
        )
      };
      let mut ext_ref = TestExternalities::from_raw_snapshot(s.clone(), *root, StateVersion::V1);
      let ref_root = ext_ref.execute_with(|| apply_context(xt.clone()));
      ext_ref.commit_all().unwrap();
      let top_actual = ext.execute_with(current_top_storage).top;
      let top_ref = ext_ref.execute_with(current_top_storage).top;
      let mut diff_keys = Vec::new();
      for (k, v) in &top_actual {
        if top_ref.get(k) != Some(v) {
          let rv = top_ref.get(k);
          let byte_diffs = rv.map(|r| r.iter().zip(v.iter()).filter(|(a, b)| a != b).count());
          diff_keys.push((to_hex(k), v.len(), rv.map(|r| r.len()), byte_diffs));
        }
      }
      for k in top_ref.keys() {
        if !top_actual.contains_key(k) {
          diff_keys.push((to_hex(k), 0, Some(top_ref[k].len()), None));
        }
      }
      panic!(
        "hashed_tail replay root mismatch: i={i} arm={arm} actual={} end={} ref_retry={} ref_eq_end={} ref_eq_actual={} diff_keys={diff_keys:?}",
        to_hex(&actual),
        to_hex(end),
        to_hex(&ref_root),
        &ref_root == end,
        ref_root == actual,
      );
    }
    if i >= 2 {
      println!("DMP_NATIVE hashes={n} apply_root_memory_commit_ns={ns}");
    }
  }
}

fn apply_context(call: crate::UncheckedExtrinsic) -> Vec<u8> {
  Executive::apply_extrinsic(call).unwrap().unwrap();
  polkadot_sdk::sp_io::storage::root(StateVersion::V1)
}
