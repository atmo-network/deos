//! Parent reserve delivery and fee refusal through consecutive complete blocks.

use super::*;
use crate::MessageQueue;
use cumulus_primitives_parachain_inherent::MessageQueueChain;
use polkadot_sdk::{
  cumulus_pallet_parachain_system::LastDmqMqcHead,
  cumulus_primitives_core::{AggregateMessageOrigin, InboundDownwardMessage},
  frame_support::traits::{QueueFootprintQuery, fungibles::Inspect},
  pallet_message_queue::Event as QueueEvent,
  pallet_xcm::Event as XcmEvent,
  staging_xcm::{VersionedAssets, VersionedXcm, latest::prelude::*},
};

// The synthetic relay proof must retain the previous head on an empty suffix.
pub(super) fn inherent(
  parent: &Header,
  number: u32,
  dmq: &mut MessageQueueChain,
  payload: Option<&[u8]>,
) -> InherentData {
  let mut data = inherent_data_for(parent, number);
  let mut context = data
    .get_data::<ParachainInherentData>(&INHERENT_IDENTIFIER)
    .unwrap()
    .unwrap();
  if let Some(payload) = payload {
    let message = InboundDownwardMessage {
      sent_at: number,
      msg: payload.to_vec(),
    };
    dmq.extend_downward(&message);
    context.downward_messages = vec![message];
  }
  let (root, proof) = RelayStateSproofBuilder {
    para_id: crate::PARACHAIN_ID.into(),
    current_slot: u64::from(number).into(),
    included_para_head: Some(context.validation_data.parent_head.clone()),
    dmq_mqc_head: Some(dmq.head()),
    ..Default::default()
  }
  .into_state_root_and_proof();
  context.validation_data.relay_parent_storage_root = root;
  context.relay_chain_state = proof;
  data.replace_data(INHERENT_IDENTIFIER, &context);
  data
}

fn first_service(preset: &str, mut storage: Storage, wasm: &[u8]) {
  use super::super::asset_registry_integration_tests::{
    assert_demo_collateral, assert_preset_assets,
  };
  let relay = Location::parent();
  let recipient = crate::AccountId::new([77; 32]);
  let (id, native) = externalities_with_bound_code(storage.clone()).execute_with(|| {
    assert!(!System::account_exists(&recipient));
    (assert_preset_assets(preset), Balances::total_issuance())
  });
  let reserve = |n: u128| polkadot_sdk::staging_xcm::latest::Assets::from((relay.clone(), n));
  let ticket = |n| BlakeTwo256::hash_of(&(relay.clone(), VersionedAssets::from(reserve(n))));
  let deposit = DepositAsset {
    assets: AllCounted(1).into(),
    beneficiary: Location::new(
      0,
      [AccountId32 {
        network: None,
        id: recipient.clone().into(),
      }],
    ),
  };
  let delivery = VersionedXcm::from(Xcm::<RuntimeCall>(vec![
    UnpaidExecution {
      weight_limit: Unlimited,
      check_origin: Some(relay.clone()),
    },
    ReserveAssetDeposited(reserve(1)),
    deposit.clone(),
  ]))
  .encode();
  let paid = VersionedXcm::from(Xcm::<RuntimeCall>(vec![
    ReserveAssetDeposited(reserve(crate::UNIT)),
    ClearOrigin,
    BuyExecution {
      fees: (relay.clone(), crate::UNIT).into(),
      weight_limit: Unlimited,
    },
    deposit.clone(),
  ]))
  .encode();
  // Same fee and claimer as BuyExecution, distinct principal: it must not be
  // mistaken for either the second fee occurrence or the first delivery.
  let principal = 3 * crate::UNIT;
  let split = VersionedXcm::from(Xcm::<RuntimeCall>(vec![
    ReserveAssetDeposited(reserve(crate::UNIT)),
    PayFees {
      asset: (relay.clone(), crate::UNIT).into(),
    },
    ReserveAssetDeposited(reserve(principal)),
    ClearOrigin,
    deposit,
  ]))
  .encode();
  let signer = sr25519::Pair::from_seed(&[0; 32]);
  let mut parent = parent_header_for(storage.clone(), wasm, 0);
  let mut dmq = MessageQueueChain::default();
  let messages = [(delivery, true), (paid, false), (split, false)];
  // Initialization services the previous item before this block's inherent enqueues the next.
  let mut previous = None;
  for number in 1..=4 {
    let next = messages.get(number as usize - 1);
    let payload = next.map(|(msg, _)| msg.as_slice());
    let data = inherent(&parent, number, &mut dmq, payload);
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
    assert_complete_block_replays_natively(&authored, wasm);
    let mut post = externalities_with_bound_code(authored.post_state.clone());
    assert_eq!(post.backend.root(), authored.block.header.state_root());
    post.execute_with(|| {
      assert_eq!(LastDmqMqcHead::<Runtime>::get().head(), dmq.head());
      let queue = MessageQueue::footprint(AggregateMessageOrigin::Parent);
      assert_eq!(queue.storage.count, u64::from(payload.is_some()));
      assert_eq!(queue.storage.size, payload.map_or(0, |p| p.len() as u64));
      if payload.is_none() {
        assert_eq!(queue, Default::default());
      }
      let mut processed = Vec::new();
      let mut errors = Vec::new();
      let mut traps = Vec::new();
      for record in System::events() {
        match record.event {
          RuntimeEvent::MessageQueue(QueueEvent::Processed {
            origin,
            success,
            id,
            ..
          }) => {
            assert_eq!(origin, AggregateMessageOrigin::Parent);
            processed.push((id, success));
          }
          RuntimeEvent::MessageQueue(QueueEvent::ProcessingFailed { error, .. }) => {
            panic!("{error:?}")
          }
          RuntimeEvent::PolkadotXcm(XcmEvent::ProcessXcmError { origin, error, .. }) => {
            assert_eq!(origin, relay);
            errors.push(error);
          }
          RuntimeEvent::PolkadotXcm(XcmEvent::AssetsTrapped {
            hash,
            origin,
            assets,
          }) => {
            assert_eq!(origin, relay);
            assert_eq!(assets, VersionedAssets::from(reserve(crate::UNIT)));
            traps.push(hash);
          }
          _ => (),
        }
      }
      let credited = u128::from(number >= 2);
      let refusals = number.saturating_sub(2);
      let refused = refusals != 0;
      assert_eq!(processed.as_slice(), previous.as_slice());
      assert_eq!(
        errors.as_slice(),
        refused.then_some(XcmError::TooExpensive).as_slice()
      );
      assert_eq!(
        traps.as_slice(),
        refused.then(|| ticket(crate::UNIT)).as_slice()
      );
      assert_eq!(crate::PolkadotXcm::asset_trap(&ticket(principal)), 0);
      assert_eq!(crate::PolkadotXcm::asset_trap(&ticket(1)), 0);
      assert_eq!(
        crate::PolkadotXcm::asset_trap(&ticket(crate::UNIT)),
        refusals
      );
      assert_eq!(
        crate::Assets::total_issuance(id),
        credited + u128::from(refusals) * crate::UNIT
      );
      assert_eq!(crate::Assets::balance(id, &recipient), credited);
      assert_eq!(
        System::account(&recipient).sufficients,
        u32::from(number >= 2)
      );
      assert_eq!(Balances::total_issuance(), native);
      assert_demo_collateral();
    });
    if !wasm.is_empty() {
      let replay = super::super::wasm_replay::replay_block(
        authored.pre_state,
        wasm,
        &authored.block.encode(),
        &authored.inherent_data,
      )
      .expect("Parent DMP block imports and replays from proof with the selected guest");
      assert_eq!(replay.pre_state_root, *parent.state_root());
      assert_eq!(replay.block_hash, authored.block.header.hash());
      assert_eq!(replay.post_state_root, *authored.block.header.state_root());
      println!(
        "parent_dmp preset={preset} number={number} parent={:?} root={:?} execution_proof={} verification_compact_proof={}",
        replay.pre_state_root,
        replay.post_state_root,
        replay.execution_proof.storage_proof_scale_bytes,
        replay.verification_proof.compact_proof_scale_bytes
      );
    }
    previous = next.map(|(msg, success)| (BlakeTwo256::hash(msg), *success));
    parent = authored.block.header;
    storage = authored.post_state;
  }
}

#[test]
fn first_parent_delivery_and_fee_refusal() {
  for preset in crate::genesis_config_presets::preset_names() {
    first_service(&preset, preset_genesis_storage(&[], &preset), &[]);
  }
}

#[cfg(not(feature = "benchmark-authority-scaffolding"))]
#[test]
#[ignore = "requires DEOS_DIAGNOSTIC_WASM and DEOS_DIAGNOSTIC_WASM_SHA256"]
fn first_parent_delivery_and_fee_refusal_wasm() {
  let wasm = hash_bound_diagnostic_wasm();
  check_wasm_presets(&wasm, |id, guest| first_service(id, guest, &wasm));
}
