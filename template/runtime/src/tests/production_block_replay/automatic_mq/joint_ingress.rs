//! One sealed chain with independent DMP and HRMP progress under the installed limits.
use super::*;
use crate::{AssetRegistry, MessageQueue};
use polkadot_sdk::{
  cumulus_pallet_parachain_system::parachain_inherent::InboundHrmpMessageId,
  frame_support::storage::storage_prefix, sp_genesis_builder::PresetId,
};

fn replay(preset: &PresetId, mut storage: Storage, wasm: &[u8], opaque: bool, arrival: u32) {
  let guest = (!wasm.is_empty()).then(|| guest::Guest::new(wasm));
  let signer = sr25519::Pair::from_seed(&[0; 32]);
  let mut parent = parent_header_for(storage.clone(), wasm, 0);
  let mut queues = RelayQueues::default();
  let peer = ParaId::from(1000);
  let body = VersionedXcm::from(Xcm::<RuntimeCall>(vec![ClearOrigin])).encode();
  let packet = if opaque {
    opaque_hrmp_packet(arrival, [body.as_slice()])
  } else {
    let mut data = XcmpMessageFormat::ConcatenatedVersionedXcm.encode();
    data.extend_from_slice(&body);
    InboundHrmpMessage {
      sent_at: arrival,
      data,
    }
  };
  let split = parent_dmp::RELAY_SPLIT_PAYLOAD;
  let pair = vec![
    InboundDownwardMessage {
      sent_at: arrival,
      msg: split.to_vec()
    };
    2
  ];
  let expected_hrmp = MessageQueueChain::default().extend_hrmp(&packet).head();
  let mut expected_dmp = MessageQueueChain::default();
  for message in &pair {
    expected_dmp.extend_downward(message);
  }
  assert_eq!(crate::configs::ReservedXcmpWeight::get().proof_size(), 0);

  // An empty opening block establishes a previous watermark through the SDK.
  // The immediate-arrival control alone says nothing about relay acceptance of zero.
  let watermark = arrival - 1;
  for number in 1..=arrival + 2 {
    // Rebuild the same unprocessed horizontal chain. Only the processed DMP
    // head carries over and only its first offer contains the two bodies.
    queues.horizontal.clear();
    let active = number >= arrival;
    let inbound = if number == arrival {
      pair.clone()
    } else {
      Vec::new()
    };
    let packets = if active {
      vec![(1000, packet.clone())]
    } else {
      Vec::new()
    };
    let data = context_with_hrmp_packets(
      &parent,
      (number, number),
      inbound.clone(),
      packets,
      &mut queues,
      &[1000],
    );
    let dmp_head = if active {
      expected_dmp.head()
    } else {
      Default::default()
    };
    assert_eq!(
      queues.horizontal.get(&peer).map(MessageQueueChain::head),
      active.then_some(expected_hrmp)
    );
    assert_eq!(queues.downward.head(), dmp_head);
    let authored = author_complete_block_after_with_context(
      storage,
      wasm,
      &parent,
      number,
      UserDemand::ActorOnly,
      &signer,
      0,
      &BTreeMap::new(),
      &[],
      data,
    );
    let RuntimeCall::ParachainSystem(parachain_system::Call::set_validation_data {
      inbound_messages_data,
      ..
    }) = &authored.block.extrinsics[0].function
    else {
      panic!("expected context first");
    };
    let (full, tail) = inbound_messages_data.downward_messages.messages();
    assert!(tail.is_empty());
    assert_eq!(full, inbound.as_slice());
    let (horizontal, hashes) = inbound_messages_data.horizontal_messages.messages();
    assert!(hashes.is_empty());
    if active {
      assert_eq!(horizontal, &[(peer, packet.clone())]);
    } else {
      assert!(horizontal.is_empty());
    }

    let count = u32::try_from(inbound.len()).unwrap();
    externalities_with_bound_code(authored.post_state.clone()).execute_with(|| {
      use parachain_system::*;
      assert!(!ReservedXcmpWeightOverride::<Runtime>::exists());
      assert_eq!(ProcessedDownwardMessages::<Runtime>::get(), count);
      assert_eq!(LastDmqMqcHead::<Runtime>::get().head(), dmp_head);
      let cursor = LastProcessedDownwardMessage::<Runtime>::get();
      assert_eq!(
        cursor.map(|id| (id.sent_at, id.reverse_idx)),
        active.then_some((arrival, 0))
      );
      let pending = [split; 2];
      parent_dmp::assert_pending(0, if active { &pending } else { &[] });
      let id = AssetRegistry::location_to_asset(Location::parent()).unwrap();
      parent_dmp::assert_fee_custody(id, 0, 0);

      let heads = LastHrmpMqcHeads::<Runtime>::get();
      // Only a preceding empty block writes the checked zero head for this peer.
      assert_eq!(heads.len(), usize::from(watermark != 0));
      assert_eq!(
        heads.get(&peer).map(MessageQueueChain::head),
        (watermark != 0).then_some(Default::default())
      );
      assert_eq!(
        LastProcessedHrmpMessage::<Runtime>::get(),
        active.then_some(InboundHrmpMessageId::Specific {
          sent_at: 0,
          sender: 0.into(),
          reverse_idx: u32::MAX
        })
      );
      assert_eq!(HrmpWatermark::<Runtime>::get(), watermark);
      assert_eq!(
        MessageQueue::footprint(AggregateMessageOrigin::Sibling(peer)),
        Default::default()
      );
      // Outbound finalization always stores the vector, even when empty.
      // Only negotiation of the opaque format survives the page refusal.
      let key = storage_prefix(b"XcmpQueue", b"OutboundXcmpStatus");
      let actual = polkadot_sdk::sp_io::storage::get(&key).expect("finalized channel status");
      let expected = if active && opaque {
        vec![(peer, 0u8, false, 0u16, 0u16, 1u32, 0u32)]
      } else {
        Vec::new()
      };
      assert_eq!(
        &actual[..],
        expected.encode(),
        "{preset} block {number} opaque={opaque}"
      );
    });

    let header = assert_complete_block_replays_with_aura(&authored);
    if let Some(guest) = &guest {
      let (bytes, _) = guest.check_intake(preset, &parent, &authored, &header, count);
      println!(
        "joint_ingress preset={preset} block={number} opaque={opaque} arrival={arrival} processed_dmp={count} queued_dmp={} hrmp_watermark={watermark} validation_bytes={bytes}",
        if active { pair.len() } else { 0 }
      );
    }
    storage = authored.post_state;
    parent = header;
  }
}

fn check_reoffers(preset: &PresetId, storage: Storage, wasm: &[u8]) {
  for arrival in [1, 2] {
    for opaque in [false, true] {
      replay(preset, storage.clone(), wasm, opaque, arrival);
    }
  }
}

#[test]
fn stock_parent_and_sibling_reoffer() {
  for preset in crate::genesis_config_presets::preset_names() {
    check_reoffers(&preset, preset_genesis_storage(&[], &preset), &[]);
  }
}

#[test]
#[ignore = "requires DEOS_PRODUCTION_WASM"]
fn stock_parent_and_sibling_reoffer_wasm() {
  let wasm = production_wasm();
  check_wasm_presets(&wasm, |id, guest| {
    check_reoffers(&id.to_owned(), guest, &wasm);
  });
}
