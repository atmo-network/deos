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

mod relay_wire;
pub(crate) use relay_wire::{RELAY_SPLIT_PAYLOAD, ROOT_FEE_RETRY_PAYLOAD};

// The synthetic relay proof must retain the previous head on an empty suffix.
pub(super) fn inherent<'a>(
  parent: &Header,
  number: u32,
  dmq: &mut MessageQueueChain,
  payloads: impl IntoIterator<Item = &'a [u8]>,
) -> InherentData {
  let mut data = inherent_data_for(parent, number);
  let mut context = data
    .get_data::<ParachainInherentData>(&INHERENT_IDENTIFIER)
    .unwrap()
    .unwrap();
  for payload in payloads {
    let message = InboundDownwardMessage {
      sent_at: number,
      msg: payload.to_vec(),
    };
    dmq.extend_downward(&message);
    context.downward_messages.push(message);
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

fn reserve(amount: u128) -> polkadot_sdk::staging_xcm::latest::Assets {
  (Location::parent(), amount).into()
}

fn ticket(amount: u128) -> H256 {
  BlakeTwo256::hash_of(&(Location::parent(), VersionedAssets::from(reserve(amount))))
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
    check_custody_block(&authored, wasm, &parent, preset, "service");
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
    previous = next.map(|(msg, success)| (BlakeTwo256::hash(msg), *success));
    parent = authored.block.header;
    storage = authored.post_state;
  }
}

fn check_custody_block(
  authored: &AuthoredBlock,
  wasm: &[u8],
  parent: &Header,
  preset: &str,
  case: &str,
) {
  assert_complete_block_replays_natively(authored, wasm);
  if wasm.is_empty() {
    return;
  }
  let replay = super::super::wasm_replay::replay_block(
    authored.pre_state.clone(),
    wasm,
    &authored.block.encode(),
    &authored.inherent_data,
  )
  .expect("Parent DMP block imports and replays from proof with the selected guest");
  assert_runtime_version_equivalent(&replay.runtime_version);
  let number = authored.block.header.number();
  assert_eq!(replay.pre_state_root, *parent.state_root());
  assert_eq!(replay.block_hash, authored.block.header.hash());
  assert_eq!(replay.post_state_root, *authored.block.header.state_root());
  println!(
    "parent_dmp preset={preset} number={number} parent={:?} root={:?} execution_proof={} verification_compact_proof={} case={case}",
    replay.pre_state_root,
    replay.post_state_root,
    replay.execution_proof.storage_proof_scale_bytes,
    replay.verification_proof.compact_proof_scale_bytes
  );
}

// Synthetic Parent indications exercise the destination, not a funded relay sender.
// The named presets start empty: no local mint, Root call or minimum override.
fn reserve_only_claim(preset: &str, mut storage: Storage, wasm: &[u8], amount: u128, exact: bool) {
  use super::super::asset_registry_integration_tests::{
    assert_demo_collateral, assert_preset_assets,
  };
  use crate::{AssetRegistry, Assets, PolkadotXcm};
  let relay = Location::parent();
  let who = crate::AccountId::new([77; 32]);
  let assets = polkadot_sdk::staging_xcm::latest::Assets::from((relay.clone(), amount));
  let ticket = BlakeTwo256::hash_of(&(relay.clone(), VersionedAssets::from(assets.clone())));
  let unpaid = UnpaidExecution {
    weight_limit: Unlimited,
    check_origin: Some(relay.clone()),
  };
  let incoming = VersionedXcm::from(Xcm::<RuntimeCall>(vec![
    unpaid.clone(),
    ReserveAssetDeposited(assets.clone()),
    Trap(0),
  ]))
  .encode();
  let claim = VersionedXcm::from(Xcm::<RuntimeCall>(vec![
    unpaid,
    ClaimAsset {
      assets,
      ticket: Location::here(),
    },
    DepositAsset {
      assets: AllCounted(1).into(),
      beneficiary: Location::new(
        0,
        [AccountId32 {
          network: None,
          id: who.clone().into(),
        }],
      ),
    },
  ]))
  .encode();
  let id =
    externalities_with_bound_code(storage.clone()).execute_with(|| assert_preset_assets(preset));
  let mut parent = parent_header_for(storage.clone(), wasm, 0);
  let signer = sr25519::Pair::from_seed(&[0; 32]);
  let mut dmq = MessageQueueChain::default();
  let headroom = u128::MAX - amount;
  let refused = exact && amount > headroom;
  let delivered = if refused { 0 } else { amount.min(headroom) };
  for (index, payload) in [Some(incoming.as_slice()), Some(claim.as_slice()), None]
    .into_iter()
    .enumerate()
  {
    let number = u32::try_from(index + 1).unwrap();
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
    check_custody_block(&authored, wasm, &parent, preset, "claim");
    externalities_with_bound_code(authored.post_state.clone()).execute_with(|| {
      assert_eq!(AssetRegistry::location_to_asset(relay.clone()), Some(id));
      assert_eq!(AssetRegistry::asset_to_location(id), Some(relay.clone()));
      assert_demo_collateral();
      assert_eq!(
        Assets::total_issuance(id),
        if number == 1 { 0 } else { amount }
      );
      assert_eq!(
        PolkadotXcm::asset_trap(&ticket),
        u32::from(number == 2 || number == 3 && refused)
      );
      assert_eq!(
        Assets::balance(id, &who),
        if number == 3 { delivered } else { 0 }
      );
      if number == 3 {
        assert_eq!(
          MessageQueue::footprint(AggregateMessageOrigin::Parent),
          Default::default()
        );
        let mut outcomes = Vec::new();
        let mut claimed = Vec::new();
        let mut errors = Vec::new();
        for record in System::events() {
          match record.event {
            RuntimeEvent::MessageQueue(QueueEvent::Processed {
              origin: AggregateMessageOrigin::Parent,
              success,
              ..
            }) => outcomes.push(success),
            RuntimeEvent::PolkadotXcm(XcmEvent::AssetsClaimed { hash, .. }) => claimed.push(hash),
            RuntimeEvent::PolkadotXcm(XcmEvent::AssetsTrapped { .. }) => {
              panic!("unexpected replacement trap")
            }
            RuntimeEvent::PolkadotXcm(XcmEvent::ProcessXcmError { error, .. }) => {
              errors.push(error)
            }
            _ => (),
          }
        }
        assert_eq!(outcomes, [!refused]);
        assert_eq!(claimed.as_slice(), (!refused).then_some(ticket).as_slice());
        assert_eq!(
          errors.as_slice(),
          refused.then_some(XcmError::UnknownClaim).as_slice()
        );
        let accounted =
          Assets::balance(id, &who) + amount * u128::from(PolkadotXcm::asset_trap(&ticket));
        if exact || amount <= headroom {
          assert_eq!(accounted, amount);
        } else {
          assert_eq!(amount - accounted, amount - headroom);
        }
      }
    });
    parent = authored.block.header;
    storage = authored.post_state;
  }
}

#[test]
fn reserve_only_claim_preserves_value_or_ticket_at_the_issuance_boundary() {
  for preset in crate::genesis_config_presets::preset_names() {
    for amount in [100, u128::MAX / 2, u128::MAX / 2 + 1, u128::MAX] {
      let storage = preset_genesis_storage(&[], &preset);
      reserve_only_claim(&preset, storage.clone(), &[], amount, false);
      <Runtime as polkadot_sdk::pallet_xcm::Config>::XcmExecutor::with_exact_claim(|| {
        reserve_only_claim(&preset, storage, &[], amount, true);
      });
    }
  }
}

fn holder_calls(
  id: u32,
  demo: u32,
  moved: &Location,
  alice: &crate::AccountId,
  bob: &crate::AccountId,
) -> [(RuntimeCall, polkadot_sdk::sp_runtime::DispatchResult); 10] {
  use pallet_asset_registry::Call as RegistryCall;
  use polkadot_sdk::{
    pallet_assets::{Call, Error},
    sp_runtime::DispatchError,
  };
  let relay = Location::parent();
  let metadata = primitives::assets::CurrencyMetadata {
    name: b"Replacement".to_vec(),
    symbol: b"NEW".to_vec(),
    decimals: 12,
  };
  let bad_origin = Err(DispatchError::BadOrigin);
  let denied = Err(Error::<Runtime>::NoPermission.into());
  [
    (
      RuntimeCall::AssetRegistry(RegistryCall::migrate_location_key {
        old_location: relay.clone(),
        new_location: moved.clone(),
      }),
      bad_origin,
    ),
    (
      RuntimeCall::AssetRegistry(RegistryCall::register_foreign_asset {
        location: relay.clone(),
        metadata: metadata.clone(),
        min_balance: 1,
        is_sufficient: true,
      }),
      bad_origin,
    ),
    (
      RuntimeCall::AssetRegistry(RegistryCall::register_foreign_asset_with_id {
        location: relay.clone(),
        asset_id: id ^ 1,
        metadata,
        min_balance: 1,
        is_sufficient: true,
      }),
      bad_origin,
    ),
    (
      RuntimeCall::AssetRegistry(RegistryCall::link_existing_asset {
        location: relay.clone(),
        asset_id: demo,
      }),
      bad_origin,
    ),
    (
      RuntimeCall::Assets(Call::transfer_ownership {
        id,
        owner: MultiAddress::Id(alice.clone()),
      }),
      denied,
    ),
    (
      RuntimeCall::Assets(Call::force_asset_status {
        id,
        owner: alice.clone().into(),
        issuer: alice.clone().into(),
        admin: alice.clone().into(),
        freezer: alice.clone().into(),
        min_balance: 1,
        is_sufficient: true,
        is_frozen: false,
      }),
      bad_origin,
    ),
    (RuntimeCall::Assets(Call::start_destroy { id }), denied),
    (
      RuntimeCall::Assets(Call::start_destroy { id: demo }),
      Err(Error::<Runtime>::CallbackFailed.into()),
    ),
    (
      RuntimeCall::Assets(Call::finish_destroy { id }),
      Err(Error::<Runtime>::IncorrectStatus.into()),
    ),
    (
      RuntimeCall::Assets(Call::transfer {
        id,
        target: bob.clone().into(),
        amount: 1,
      }),
      Ok(()),
    ),
  ]
}

// Alice owns the demo collateral, not Parent. Give her real Parent units through
// the queue and leave a separate outstanding claim before exercising either authority.
#[test]
fn signed_parent_holder_cannot_remap_rebind_or_destroy() {
  check_signed_parent_holder(&[]);
}

fn check_signed_parent_holder(wasm: &[u8]) {
  use super::super::asset_registry_integration_tests::{
    assert_demo_collateral, assert_preset_assets,
  };
  use crate::{AssetRegistry, Assets};
  use polkadot_sdk::{
    pallet_assets, pallet_transaction_payment::Event as PaymentEvent, sp_keyring::Sr25519Keyring,
  };
  let signer = Sr25519Keyring::Alice.pair();
  let alice = crate::AccountId::from(signer.public());
  let bob = Sr25519Keyring::Bob.to_account_id();
  let relay = Location::parent();
  let moved = Location::new(1, [Parachain(7001)]);
  let demo = 0xF000_0001;
  let reserve = |n: u128| polkadot_sdk::staging_xcm::latest::Assets::from((relay.clone(), n));
  let ticket = BlakeTwo256::hash_of(&(relay.clone(), VersionedAssets::from(reserve(100))));
  let payload = VersionedXcm::from(Xcm::<RuntimeCall>(vec![
    UnpaidExecution {
      weight_limit: Unlimited,
      check_origin: Some(relay.clone()),
    },
    ReserveAssetDeposited(reserve(102)),
    DepositAsset {
      assets: Definite(reserve(2)),
      beneficiary: Location::new(
        0,
        [AccountId32 {
          network: None,
          id: alice.clone().into(),
        }],
      ),
    },
  ]))
  .encode();

  for preset in crate::genesis_config_presets::preset_names() {
    let mut storage = preset_genesis_storage(wasm, &preset);
    let id =
      externalities_with_bound_code(storage.clone()).execute_with(|| assert_preset_assets(&preset));
    let mut parent = parent_header_for(storage.clone(), wasm, 0);
    let mut dmq = MessageQueueChain::default();
    for number in 1..=2 {
      let data = inherent(
        &parent,
        number,
        &mut dmq,
        (number == 1).then_some(payload.as_slice()),
      );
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
      check_custody_block(&authored, wasm, &parent, &preset, "funding");
      storage = authored.post_state;
      parent = authored.block.header;
    }
    let check = |sent: u128| {
      assert_eq!(AssetRegistry::location_to_asset(relay.clone()), Some(id));
      assert_eq!(AssetRegistry::asset_to_location(id), Some(relay.clone()));
      assert_eq!(AssetRegistry::location_to_asset(moved.clone()), None);
      let class = pallet_assets::Asset::<Runtime>::get(id).unwrap();
      assert_eq!(class.status, pallet_assets::AssetStatus::Live);
      assert_eq!(
        class.owner,
        crate::configs::assets_config::AssetRegistryAccount::get()
      );
      assert_ne!(class.owner, alice);
      assert_eq!(class.supply, 102);
      assert_eq!(Assets::balance(id, &alice), 2 - sent);
      assert_eq!(Assets::balance(id, &bob), sent);
      assert_eq!(crate::PolkadotXcm::asset_trap(&ticket), 1);
      assert_eq!(
        pallet_assets::Asset::<Runtime>::get(demo).unwrap().status,
        pallet_assets::AssetStatus::Live
      );
      assert_demo_collateral();
    };
    let before = externalities_with_bound_code(storage.clone()).execute_with(|| {
      check(0);
      assert_eq!(System::account_nonce(&alice), 0);
      assert_eq!(
        pallet_assets::Asset::<Runtime>::get(demo).unwrap().owner,
        alice
      );
      Balances::free_balance(&alice)
    });
    let cases = holder_calls(id, demo, &moved, &alice, &bob);
    let signed = cases
      .iter()
      .enumerate()
      .map(|(i, (call, _))| (&signer, u32::try_from(i).unwrap(), call))
      .collect::<Vec<_>>();
    let results = cases.each_ref().map(|(_, result)| *result);
    let authored = author_complete_block_after_with_expected_dispatch(
      storage,
      wasm,
      &parent,
      3,
      UserDemand::ActorOnly,
      &signer,
      0,
      &BTreeMap::new(),
      &signed,
      inherent(&parent, 3, &mut dmq, None),
      Some(&results),
    );
    check_custody_block(&authored, wasm, &parent, &preset, "holder");
    externalities_with_bound_code(authored.post_state.clone()).execute_with(|| {
      check(1);
      assert_eq!(
        System::account_nonce(&alice),
        u32::try_from(cases.len()).unwrap()
      );
      let fees = System::events()
        .into_iter()
        .filter_map(|record| match record.event {
          RuntimeEvent::TransactionPayment(PaymentEvent::TransactionFeePaid {
            who,
            actual_fee,
            ..
          }) => {
            assert_eq!(who, alice);
            assert!(actual_fee > 0);
            Some(actual_fee)
          }
          RuntimeEvent::AssetRegistry(_) => panic!("signed call mutated registry"),
          _ => None,
        })
        .collect::<Vec<_>>();
      assert_eq!(fees.len(), cases.len());
      assert_eq!(
        Balances::free_balance(&alice),
        before - fees.iter().sum::<u128>()
      );
    });

    // Fork the same funded state. These origins are supplied directly, not extrinsics.
    externalities_with_bound_code(authored.post_state.clone()).execute_with(|| {
      assert_ok!(crate::configs::assets_config::fixture_migrate(
        relay.clone(),
        moved.clone()
      ));
      assert_ok!(AssetRegistry::link_existing_asset(
        RuntimeOrigin::root(),
        relay.clone(),
        demo
      ));
      assert_eq!(AssetRegistry::location_to_asset(relay.clone()), Some(demo));
      assert_eq!(AssetRegistry::asset_to_location(demo), Some(relay.clone()));
      assert_eq!(AssetRegistry::location_to_asset(moved.clone()), Some(id));
      assert_eq!(AssetRegistry::asset_to_location(id), Some(moved.clone()));
      assert_eq!(crate::PolkadotXcm::asset_trap(&ticket), 1);
      assert_eq!(Assets::total_issuance(id), 102);
    });
    externalities_with_bound_code(authored.post_state).execute_with(|| {
      polkadot_sdk::frame_support::assert_noop!(
        Assets::start_destroy(RuntimeOrigin::root(), id),
        pallet_assets::Error::<Runtime>::CallbackFailed
      );
      assert_eq!(Assets::total_issuance(id), 102);
      assert_eq!(AssetRegistry::asset_to_location(id), Some(relay.clone()));
      assert_eq!(AssetRegistry::location_to_asset(relay.clone()), Some(id));
      assert_eq!(crate::PolkadotXcm::asset_trap(&ticket), 1);
    });
  }
}

// Each small batch fits one fresh Parent page and drains before the next enqueue.
fn assert_fee_transport(block: &Block, previous_head: H256, queued: &[&[u8]]) {
  use polkadot_sdk::{
    cumulus_pallet_parachain_system::{
      Call, LastProcessedDownwardMessage, ProcessedDownwardMessages,
    },
    pallet_message_queue::Pages,
  };
  let number = *block.header.number();
  let RuntimeCall::ParachainSystem(Call::set_validation_data {
    inbound_messages_data,
    ..
  }) = &block.extrinsics[0].function
  else {
    panic!("expected context first")
  };
  let (full, suffix) = inbound_messages_data.downward_messages.messages();
  assert!(suffix.is_empty());
  assert_eq!(full.len(), queued.len());
  let count = u32::try_from(full.len()).unwrap();
  assert_eq!(ProcessedDownwardMessages::<Runtime>::get(), count);
  let mut prefix = MessageQueueChain::new(previous_head);
  let mut heap = Vec::new();
  let mut size = 0u32;
  let mut last = 0u32;
  for (message, &body) in full.iter().zip(queued) {
    assert_eq!((message.sent_at, message.msg.as_slice()), (number, body));
    let before = prefix.head();
    prefix.extend_downward(message);
    assert_ne!(prefix.head(), before);
    last = u32::try_from(heap.len()).unwrap();
    let len = u32::try_from(body.len()).unwrap();
    (len, false).encode_to(&mut heap);
    heap.extend_from_slice(body);
    size += len;
  }
  assert_eq!(LastDmqMqcHead::<Runtime>::get().head(), prefix.head());
  let cursor = LastProcessedDownwardMessage::<Runtime>::get().unwrap();
  let page_index = (number - 1) / 2;
  assert_eq!(
    (cursor.sent_at, cursor.reverse_idx),
    (2 * page_index + 1, 0)
  );
  let origin = AggregateMessageOrigin::Parent;
  let queue = MessageQueue::footprint(origin.clone());
  let page = Pages::<Runtime>::get(origin, page_index);
  if queued.is_empty() {
    assert_eq!(queue, Default::default());
    assert!(page.is_none());
  } else {
    assert_eq!(queue.storage.count, u64::from(count));
    assert_eq!(queue.storage.size, u64::from(size));
    // The full beneficiary instruction survives, but neither sent_at nor a link is stamped.
    assert_eq!(
      page.unwrap().encode(),
      (count, size, 0u32, 0u32, last, heap).encode()
    );
  }
}

enum FeeService {
  SplitRefused(u8),
  RetryPaid,
  RetryExhausted,
}
use FeeService::{RetryExhausted, RetryPaid, SplitRefused};

pub(crate) const SPLIT_FEE: u128 = 10_000_000_000;

pub(crate) fn assert_split_custody(id: u32, fees_in: u32, credited: u32) {
  use crate::AssetRegistry;
  let relay = Location::parent();
  assert_eq!(AssetRegistry::location_to_asset(relay.clone()), Some(id));
  assert_eq!(AssetRegistry::asset_to_location(id), Some(relay));
  let recipient = crate::AccountId::new([9; 32]);
  let delivered = credited != 0;
  let count = crate::PolkadotXcm::asset_trap(&ticket(SPLIT_FEE));
  let balance = crate::Assets::balance(id, &recipient);
  let supply = crate::Assets::total_issuance(id);
  assert_eq!(count, fees_in - credited);
  assert_eq!(balance, SPLIT_FEE * u128::from(credited));
  assert_eq!(supply, SPLIT_FEE * u128::from(fees_in));
  assert_eq!(balance + SPLIT_FEE * u128::from(count), supply);
  let principal = 3_000_000_000_000;
  assert_eq!(crate::PolkadotXcm::asset_trap(&ticket(principal)), 0);
  assert_eq!(System::account_exists(&recipient), delivered);
  assert_eq!(
    System::account(&recipient).sufficients,
    u32::from(delivered)
  );
}

#[test]
fn covered_parent_splits_drain_one_per_block_without_resubmission() {
  // One configuration across both presets, all blocks and both authoring and import.
  crate::configs::with_split_cover(replay_covered_splits);
}

fn replay_covered_splits() {
  use crate::{AssetRegistry, Assets};
  let signer = sr25519::Pair::from_seed(&[0; 32]);
  let fee_sink = <Runtime as pallet_deos_actors::Config>::FeeSink::get();
  let recipient = crate::AccountId::new([9; 32]);
  let principal = 3_000_000_000_000u128;
  for preset in crate::genesis_config_presets::preset_names() {
    let mut storage = preset_genesis_storage(&[], &preset);
    let mut parent = parent_header_for(storage.clone(), &[], 0);
    let mut dmq = MessageQueueChain::default();
    for number in 1..=4 {
      let batch = [RELAY_SPLIT_PAYLOAD; 2];
      let bodies = if number == 1 { &batch[..] } else { &[] };
      let data = inherent(&parent, number, &mut dmq, bodies.iter().copied());
      let authored = author_complete_block_after_with_context(
        storage,
        &[],
        &parent,
        number,
        UserDemand::ActorOnly,
        &signer,
        0,
        &BTreeMap::new(),
        &[],
        data,
      );
      assert_complete_block_replays_natively(&authored, &[]);
      storage = authored.post_state;
      parent = authored.block.header;
      externalities_with_bound_code(storage.clone()).execute_with(|| {
        let id = AssetRegistry::location_to_asset(Location::parent()).unwrap();
        let paid = u128::from((number - 1).min(2));
        let queue = MessageQueue::footprint(AggregateMessageOrigin::Parent);
        assert_eq!(u128::from(queue.storage.count), 2 - paid);
        assert_eq!(Assets::balance(id, &recipient), paid * principal);
        assert_eq!(Assets::balance(id, &fee_sink), paid * SPLIT_FEE);
        assert_eq!(Assets::total_issuance(id), paid * (principal + SPLIT_FEE));
        assert_eq!(crate::PolkadotXcm::asset_trap(&ticket(SPLIT_FEE)), 0);
        assert_eq!(crate::PolkadotXcm::asset_trap(&ticket(principal)), 0);
        let mut results = Vec::new();
        for record in System::events() {
          match record.event {
            RuntimeEvent::MessageQueue(QueueEvent::Processed { success, .. }) => {
              results.push(success)
            }
            RuntimeEvent::MessageQueue(QueueEvent::ProcessingFailed { error, .. }) => {
              panic!("{error:?}")
            }
            _ => (),
          }
        }
        assert_eq!(
          results,
          (number == 2 || number == 3).then_some(true).as_slice()
        );
      });
    }
  }
}

fn replay_split_fees(preset: &polkadot_sdk::sp_genesis_builder::PresetId, steps: &[FeeService]) {
  use super::super::asset_registry_integration_tests::{
    assert_demo_collateral, assert_preset_assets,
  };
  let wasm = &[];
  let mut storage = preset_genesis_storage(wasm, preset);
  let relay = Location::parent();
  let (id, native) = externalities_with_bound_code(storage.clone()).execute_with(|| {
    let id = assert_preset_assets(preset);
    assert_split_custody(id, 0, 0);
    (id, Balances::total_issuance())
  });
  let signer = sr25519::Pair::from_seed(&[0; 32]);
  let mut parent = parent_header_for(storage.clone(), wasm, 0);
  let mut dmq = MessageQueueChain::default();
  let fee_ticket = ticket(SPLIT_FEE);
  let split_id = H256::from_slice(&RELAY_SPLIT_PAYLOAD[RELAY_SPLIT_PAYLOAD.len() - 32..]);
  let retry_id = H256::from([42; 32]);
  // Copies in one batch share sent_at as well as the entire pinned body.
  let blocks = steps.iter().flat_map(|step| {
    let (body, copies) = match step {
      SplitRefused(n) => (RELAY_SPLIT_PAYLOAD, usize::from(*n)),
      RetryPaid | RetryExhausted => (ROOT_FEE_RETRY_PAYLOAD, 1),
    };
    [(Some(body), None, copies), (None, Some(step), copies)]
  });
  let mut fees_in = 0u32;
  let mut credited = 0u32;
  for (index, (payload, service, copies)) in blocks.enumerate() {
    let number = u32::try_from(index + 1).unwrap();
    let previous_head = dmq.head();
    let queued = payload.as_slice().repeat(copies);
    let data = inherent(&parent, number, &mut dmq, queued.iter().copied());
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
      assert_fee_transport(&authored.block, previous_head, &queued);
      let mut processed = Vec::new();
      let mut errors = Vec::new();
      let mut traps = Vec::new();
      let mut claims = Vec::new();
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
          RuntimeEvent::PolkadotXcm(XcmEvent::ProcessXcmError {
            origin,
            error,
            message_id,
          }) => {
            assert_eq!(origin, relay);
            errors.push((H256::from(message_id), error));
          }
          RuntimeEvent::PolkadotXcm(XcmEvent::AssetsTrapped {
            hash,
            origin,
            assets,
          }) => {
            assert_eq!(origin, relay);
            assert_eq!(assets, VersionedAssets::from(reserve(SPLIT_FEE)));
            traps.push(hash);
          }
          RuntimeEvent::PolkadotXcm(XcmEvent::AssetsClaimed {
            hash,
            origin,
            assets,
          }) => {
            assert_eq!(origin, relay);
            assert_eq!(assets, VersionedAssets::from(reserve(SPLIT_FEE)));
            claims.push(hash);
          }
          _ => (),
        }
      }
      let (outcome, error) = match service {
        Some(SplitRefused(n)) => {
          fees_in += u32::from(*n);
          (
            Some((split_id, false)),
            Some((split_id, XcmError::TooExpensive)),
          )
        }
        Some(RetryPaid) => {
          credited += 1;
          (Some((retry_id, true)), None)
        }
        Some(RetryExhausted) => (
          Some((retry_id, false)),
          Some((retry_id, XcmError::UnknownClaim)),
        ),
        None => (None, None),
      };
      assert_eq!(
        processed,
        outcome.as_slice().repeat(copies),
        "{preset} block {number}"
      );
      assert_eq!(errors, error.as_slice().repeat(copies));
      let trapped = matches!(service, Some(SplitRefused(_))).then_some(fee_ticket);
      let claimed = matches!(service, Some(RetryPaid)).then_some(fee_ticket);
      assert_eq!(traps, trapped.as_slice().repeat(copies));
      assert_eq!(claims.as_slice(), claimed.as_slice());

      assert_split_custody(id, fees_in, credited);
      assert_eq!(Balances::total_issuance(), native);
      assert_demo_collateral();
    });
    parent = authored.block.header;
    storage = authored.post_state;
  }
}

fn check_split_fees(steps: &[FeeService]) {
  for preset in crate::genesis_config_presets::preset_names() {
    <Runtime as polkadot_sdk::pallet_xcm::Config>::XcmExecutor::with_exact_claim(|| {
      replay_split_fees(&preset, steps);
    });
  }
}

#[test]
fn relay_split_payload_skips_principal_on_both_named_presets() {
  check_split_fees(&[SplitRefused(1), RetryPaid, RetryExhausted]);
}

#[test]
fn equal_parent_fees_share_a_count_across_identical_retries() {
  // The repeated topic does not select an occurrence. Two credits conserve the
  // aggregate, but the fixture beneficiary is not evidence of entitlement to either.
  check_split_fees(&[
    SplitRefused(1),
    SplitRefused(1),
    RetryPaid,
    RetryPaid,
    RetryExhausted,
  ]);
  check_split_fees(&[SplitRefused(2), RetryPaid, RetryPaid, RetryExhausted]);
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

#[cfg(not(feature = "benchmark-authority-scaffolding"))]
#[test]
#[ignore = "requires DEOS_DIAGNOSTIC_WASM and DEOS_DIAGNOSTIC_WASM_SHA256"]
fn parent_custody_refusals_wasm() {
  let wasm = hash_bound_diagnostic_wasm();
  check_wasm_presets(&wasm, |preset, guest| {
    // Only the native oracle needs the opt-in. The selected guest must enforce
    // exact reconstruction itself, on both sides of the issuance boundary.
    for amount in [u128::MAX / 2, u128::MAX / 2 + 1] {
      <Runtime as polkadot_sdk::pallet_xcm::Config>::XcmExecutor::with_exact_claim(|| {
        reserve_only_claim(preset, guest.clone(), &wasm, amount, true);
      });
      let retained = amount > u128::MAX / 2;
      println!("parent_claim preset={preset} amount={amount} retained={retained}");
    }
  });
  // Both native genesis states above were byte-checked against the guest.
  check_signed_parent_holder(&wasm);
}
