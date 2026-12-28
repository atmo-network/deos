//! Real rococo-runtime 40.0.0 + polkadot-runtime-parachains 30.0.0 verification of the explicit
//! bound close-drain acknowledgment (`hrmp_close_drain_guard.patch`):
//! 1) Silent sibling / missing ack across multiple sessions -> DEFERRED (never converts to forced).
//! 2) Valid bound ack (`H1`) with non-empty relay `HrmpChannelContents` -> DEFERRED (in-flight preserved).
//! 3) Valid bound ack (`H1`) + empty `HrmpChannelContents` -> CLOSED cleanly on next session.
//! 4) Reopen channel -> close #2 (`H2 != H1`) -> replaying stale `ack1` (`H1`) REJECTED; only `H2` closes.
//! 5) Forced `force_process_hrmp_close` stays separate and closes immediately without ack.
use codec::{Decode, Encode};
use frame_support::{
  assert_ok,
  traits::{BuildGenesisConfig, Hooks},
};
use polkadot_primitives::{
  well_known_keys as wk, Hash, HeadData, HrmpChannelId, Id as ParaId, InboundHrmpMessage,
  ValidationCode,
};
use polkadot_runtime_parachains::{configuration, hrmp, initializer};
use rococo_runtime::{Babe, Dmp, Hrmp, Runtime, RuntimeOrigin, Session, System};
use sp_genesis_builder::{runtime_decl_for_genesis_builder::GenesisBuilder, PresetId};
use sp_runtime::StateVersion;

fn read_dmq_head(para: ParaId) -> Hash {
  let raw = sp_io::storage::get(&wk::dmq_mqc_head(para)).expect("dmq_mqc_head must exist");
  Hash::decode(&mut &raw[..]).unwrap()
}

fn advance_session() {
  let n = System::block_number() + 1;
  System::set_block_number(n);
  Babe::on_initialize(n);
  Session::rotate_session();
  Babe::on_finalize(n);
  let n2 = n + 1;
  System::set_block_number(n2);
  initializer::Pallet::<Runtime>::on_initialize(n2);
  initializer::Pallet::<Runtime>::on_finalize(n2);
}

fn encode_ack(recipient: ParaId, head: [u8; 32]) -> Vec<u8> {
  let mut out = Vec::with_capacity(44);
  out.extend_from_slice(&hrmp::Pallet::<Runtime>::CLOSE_DRAIN_ACK_PREFIX);
  out.extend_from_slice(&recipient.encode());
  out.extend_from_slice(&head);
  out
}

fn build_ext() -> sp_io::TestExternalities {
  fn merge_json(base: &mut serde_json::Value, patch: serde_json::Value) {
    match (base, patch) {
      (serde_json::Value::Object(b), serde_json::Value::Object(p)) => {
        for (k, v) in p {
          merge_json(b.entry(k).or_insert(serde_json::Value::Null), v);
        }
      }
      (b, p) => *b = p,
    }
  }
  let mut base: serde_json::Value = serde_json::from_slice(
    &<Runtime as GenesisBuilder<rococo_runtime::Block>>::get_preset(&None).unwrap(),
  )
  .unwrap();
  let patch: serde_json::Value = serde_json::from_slice(
    &<Runtime as GenesisBuilder<rococo_runtime::Block>>::get_preset(&Some(PresetId::from(
      "local_testnet",
    )))
    .unwrap(),
  )
  .unwrap();
  merge_json(&mut base, patch);
  if let Some(cfg) = base.get_mut("configuration").and_then(|c| c.get_mut("config")) {
    cfg["max_head_data_size"] = serde_json::json!(512);
    cfg["hrmp_max_parachain_inbound_channels"] = serde_json::json!(4);
    cfg["hrmp_max_parachain_outbound_channels"] = serde_json::json!(4);
    cfg["hrmp_channel_max_capacity"] = serde_json::json!(8);
    cfg["hrmp_channel_max_total_size"] = serde_json::json!(4096);
    cfg["hrmp_channel_max_message_size"] = serde_json::json!(4096);
  }
  let full_json = serde_json::to_vec(&base).unwrap();
  let mut ext = sp_io::TestExternalities::new_with_code_and_state(
    &[],
    Default::default(),
    StateVersion::V1,
  );
  ext.execute_with(|| {
    <Runtime as GenesisBuilder<rococo_runtime::Block>>::build_state(full_json).unwrap();
    System::set_block_number(1);
    let entries: Vec<_> = [1000u32, 2000u32]
      .iter()
      .map(|&id| {
        (
          ParaId::from(id),
          polkadot_runtime_parachains::paras::ParaGenesisArgs {
            genesis_head: HeadData(vec![id as u8; 32]),
            validation_code: ValidationCode(vec![0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00]),
            para_kind: polkadot_runtime_parachains::paras::ParaKind::Parachain,
          },
        )
      })
      .collect();
    polkadot_runtime_parachains::paras::GenesisConfig::<Runtime> {
      paras: entries,
      ..Default::default()
    }
    .build();
    assert_ok!(Hrmp::force_open_hrmp_channel(
      RuntimeOrigin::root(),
      ParaId::from(2000),
      ParaId::from(1000),
      8,
      4096,
    ));
    assert_ok!(Hrmp::force_process_hrmp_open(RuntimeOrigin::root(), 1));
  });
  ext
}

#[test]
fn real_rococo_bound_close_ack_rejects_unacked_inflight_and_reopen_replay() {
  let mut ext = build_ext();
  let para_2000 = ParaId::from(2000);
  let para_1000 = ParaId::from(1000);
  let ch = HrmpChannelId { sender: para_2000, recipient: para_1000 };

  ext.execute_with(|| {
    assert_eq!(
      hrmp::HrmpChannels::<Runtime>::get(&ch).unwrap().pending_close_dmq_head,
      None,
      "freshly opened channel MUST have pending_close_dmq_head = None"
    );

    // 1) Seed 1 relay-accepted in-flight HRMP message (not yet consumed by sibling 1000):
    hrmp::HrmpChannels::<Runtime>::mutate(&ch, |c| {
      if let Some(ch_meta) = c {
        ch_meta.msg_count = 1;
        ch_meta.total_size = 64;
      }
    });
    hrmp::HrmpChannelContents::<Runtime>::insert(
      &ch,
      vec![InboundHrmpMessage { sent_at: 1, data: vec![0xAA; 64] }],
    );

    // 2) Sibling 1000 initiates normal close #1 -> relay binds exact `h1 = DownwardMessageQueueHeads[2000]`:
    assert_ok!(Hrmp::hrmp_close_channel(
      polkadot_runtime_parachains::Origin::Parachain(para_1000).into(),
      ch.clone(),
    ));
    let h1 = read_dmq_head(para_2000);
    assert_eq!(hrmp::HrmpCloseDrainState::<Runtime>::get(&ch), Some((h1, false)));
    assert_eq!(
      hrmp::HrmpChannels::<Runtime>::get(&ch).unwrap().pending_close_dmq_head,
      Some(h1),
      "active normal close #1 MUST publish authenticated pending_close_dmq_head = Some(H1) in HrmpChannels"
    );

    // 3) Silent sibling / missing ack across 3 sessions -> MUST STAY DEFERRED (never converts to forced!):
    for _ in 0..3 {
      advance_session();
      assert!(hrmp::HrmpChannels::<Runtime>::get(&ch).is_some(), "missing ack must defer normal close");
      assert_eq!(hrmp::HrmpChannelContents::<Runtime>::get(&ch).len(), 1);
    }

    // 4) Wrong/spoofed ack head rejected; non-para-2000 sender ignored:
    let bad_ack = encode_ack(para_1000, [0x99u8; 32]);
    assert!(hrmp::Pallet::<Runtime>::try_handle_close_drain_ack(para_2000, &bad_ack));
    assert_eq!(hrmp::HrmpCloseDrainState::<Runtime>::get(&ch), Some((h1, false)));
    assert!(!hrmp::Pallet::<Runtime>::try_handle_close_drain_ack(para_1000, &encode_ack(para_1000, h1.0)));

    // 5) Valid bound ack1 (`H1`) arrives while relay `HrmpChannelContents` STILL has 1 unconsumed message:
    let ack1 = encode_ack(para_1000, h1.0);
    assert!(hrmp::Pallet::<Runtime>::try_handle_close_drain_ack(para_2000, &ack1));
    assert_eq!(hrmp::HrmpCloseDrainState::<Runtime>::get(&ch), Some((h1, true)));
    advance_session();
    assert!(
      hrmp::HrmpChannels::<Runtime>::get(&ch).is_some(),
      "acked sender + non-empty relay HrmpChannelContents must STILL defer (sibling has not consumed!)"
    );
    assert_eq!(hrmp::HrmpChannelContents::<Runtime>::get(&ch).len(), 1);

    // 6) Sibling 1000 consumes `HrmpChannelContents` (`msg_count=0, total_size=0`) -> closes cleanly!
    hrmp::HrmpChannels::<Runtime>::mutate(&ch, |c| {
      if let Some(ch_meta) = c {
        ch_meta.msg_count = 0;
        ch_meta.total_size = 0;
      }
    });
    hrmp::HrmpChannelContents::<Runtime>::remove(&ch);
    advance_session();
    assert!(hrmp::HrmpChannels::<Runtime>::get(&ch).is_none(), "acked + empty relay closes cleanly");
    assert!(hrmp::HrmpCloseDrainState::<Runtime>::get(&ch).is_none());

    // 7) Reopen channel #2 -> close #2 produces strictly distinct `H2 != H1` ->
    //    REPLAYING OLD `ack1` (`H1`) MUST BE REJECTED!
    assert_ok!(Hrmp::force_open_hrmp_channel(
      RuntimeOrigin::root(),
      para_2000,
      para_1000,
      8,
      4096,
    ));
    assert_ok!(Hrmp::force_process_hrmp_open(RuntimeOrigin::root(), 1));
    assert_eq!(
      hrmp::HrmpChannels::<Runtime>::get(&ch).unwrap().pending_close_dmq_head,
      None,
      "reopened channel MUST reset pending_close_dmq_head = None"
    );
    assert_ok!(Hrmp::hrmp_close_channel(
      polkadot_runtime_parachains::Origin::Parachain(para_1000).into(),
      ch.clone(),
    ));
    let h2 = read_dmq_head(para_2000);
    assert_ne!(h2, h1, "reopened channel close MUST bind a distinct close_dmq_head");
    assert_eq!(
      hrmp::HrmpChannels::<Runtime>::get(&ch).unwrap().pending_close_dmq_head,
      Some(h2),
      "new close #2 MUST authenticate distinct pending_close_dmq_head = Some(H2)"
    );
    // Replay stale ack1:
    assert!(hrmp::Pallet::<Runtime>::try_handle_close_drain_ack(para_2000, &ack1));
    assert_eq!(
      hrmp::HrmpCloseDrainState::<Runtime>::get(&ch),
      Some((h2, false)),
      "stale ack1 from prior channel instance MUST NOT satisfy reopened close #2!"
    );
    advance_session();
    assert!(hrmp::HrmpChannels::<Runtime>::get(&ch).is_some(), "replayed ack1 must NOT close channel #2");

    // Fresh ack2 closes channel #2 cleanly:
    let ack2 = encode_ack(para_1000, h2.0);
    assert!(hrmp::Pallet::<Runtime>::try_handle_close_drain_ack(para_2000, &ack2));
    assert_eq!(hrmp::HrmpCloseDrainState::<Runtime>::get(&ch), Some((h2, true)));
    advance_session();
    assert!(hrmp::HrmpChannels::<Runtime>::get(&ch).is_none(), "fresh ack2 + empty relay closes #2");

    // 8) Separate forced path (`force_process_hrmp_close`) closes immediately without ack:
    assert_ok!(Hrmp::force_open_hrmp_channel(
      RuntimeOrigin::root(),
      para_2000,
      para_1000,
      8,
      4096,
    ));
    assert_ok!(Hrmp::force_process_hrmp_open(RuntimeOrigin::root(), 1));
    let active_cfg = configuration::ActiveConfig::<Runtime>::get();
    let _ = Dmp::queue_downward_message(&active_cfg, para_2000, vec![0x55; 8]);
    assert_ok!(Hrmp::hrmp_close_channel(
      polkadot_runtime_parachains::Origin::Parachain(para_2000).into(),
      ch.clone(),
    ));
    advance_session();
    assert!(hrmp::HrmpChannels::<Runtime>::get(&ch).is_some(), "unacked self-close defers normally");
    assert_ok!(Hrmp::force_process_hrmp_close(RuntimeOrigin::root(), 1));
    assert!(hrmp::HrmpChannels::<Runtime>::get(&ch).is_none(), "forced close remains separate & immediate");
    // Reopen immediately after forced close while stale HrmpChannelClosing is still in DMQ:
    assert_ok!(Hrmp::force_open_hrmp_channel(
      RuntimeOrigin::root(),
      para_2000,
      para_1000,
      8,
      4096,
    ));
    assert_ok!(Hrmp::force_process_hrmp_open(RuntimeOrigin::root(), 1));
    assert_eq!(
      hrmp::HrmpChannels::<Runtime>::get(&ch).unwrap().pending_close_dmq_head,
      None,
      "reopened channel after force-close MUST expose pending_close_dmq_head = None"
    );

    println!(
      "ROCOCO_BOUND_CLOSE_ACK silentSiblingDefers=true inFlightDefers=true drainedCloses=true \
       reopenReplayRejected=true freshAck2Closes=true forcedSeparate=true"
    );
  });
}
