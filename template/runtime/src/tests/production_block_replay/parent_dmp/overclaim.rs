//! Separate queue rollback from the committed return of the same due Actor.
use super::*;
use crate::tests::{common::policy_recipient_contract, h1_storage_trace};
use pallet_deos_actors::{
  DeadlineHandles, DeadlineHeaders, DeadlineIndexPages, DeadlineIndexPositions, DeadlinePages,
  ProcessResidence, ServiceNodes, ServiceResidenceKind, WakeupClock, WakeupKey,
};
use polkadot_sdk::{
  cumulus_primitives_core::ParaId,
  frame_support::traits::{EnqueueMessage, ProcessMessage},
  frame_system::Phase,
  pallet_message_queue::{self, ServiceHead},
  polkadot_parachain_primitives::primitives::Sibling,
  sp_keyring::Sr25519Keyring,
  sp_runtime::traits::AccountIdConversion,
  sp_weights::WeightMeter,
};

#[test]
fn parent_first_yield_restores_deadline_before_prepass_return() {
  for preset in crate::genesis_config_presets::preset_names() {
    check_return(&preset);
  }
}

#[test]
#[ignore = "isolated SDK state-event observation; run without concurrent subscribers"]
fn parent_first_yield_initialization_page_attempts_and_live_unlinks() {
  h1_storage_trace::recorded(parent_first_yield_restores_deadline_before_prepass_return);
}

fn check_return(preset: &polkadot_sdk::sp_genesis_builder::PresetId) {
  let end = <Runtime as pallet_deos_actors::Config>::MinWindowLength::get();
  let now = end + 1;
  let due = WakeupKey::Block(now);
  let mut original = (0..34).collect::<Vec<_>>();
  original.swap(31, 32);
  let mut repaired = original[..33].to_vec();
  for (slot, replacement) in [(0, 1), (1, 3), (3, 7), (7, 15), (15, 31), (32, 33)] {
    repaired[slot] = replacement;
  }
  let parent = AggregateMessageOrigin::Parent;
  let peer = ParaId::from(1000u32);
  let sibling = AggregateMessageOrigin::Sibling(peer);
  let alice = Sr25519Keyring::Alice.to_account_id();
  let bob = Sr25519Keyring::Bob.to_account_id();
  let amount = 10_000 * crate::EXISTENTIAL_DEPOSIT;
  let (topic, paid) = paid_sibling_transfer(amount, &bob);
  let paid = VersionedXcm::from(paid).encode();
  // Prepared ready queues, not relay transport or reconstructed history.
  let mut source = externalities_with_bound_code(preset_genesis_storage(&[], preset));
  let (storage, class, actor, identity, handle, wire, balance) = source.execute_with(|| {
    let class = assert_preset_assets(preset);
    System::set_block_number(end);
    prepare_canonical_system_hash_window(end);
    let actor = Actors::next_actor_id();
    for offset in &original {
      assert_ok!(Actors::create_system_actor(
        RuntimeOrigin::root(),
        alice.clone(),
        Mutability::Mutable,
        Some(policy_recipient_contract(end + offset)),
      ));
    }
    let identity = Actors::actor_identity(actor).unwrap();
    let handle = DeadlineHandles::<Runtime>::get(actor).unwrap();
    assert_eq!(handle.key, due);
    assert_eq!(handle.actor.actor_id, actor);
    independent_trap(&trap_wire(100, false));
    assert_parent_backing(class, 100);
    let wire = overclaim_wire(&identity.sovereign_account);
    let sovereign: crate::AccountId = Sibling::from(peer).into_account_truncating();
    assert_ok!(Balances::transfer_keep_alive(
      RuntimeOrigin::signed(alice),
      sovereign.into(),
      2 * amount
    ));
    MessageQueue::enqueue_message(wire.as_slice().try_into().unwrap(), parent.clone());
    MessageQueue::enqueue_message(paid.as_slice().try_into().unwrap(), sibling.clone());
    assert_eq!(ServiceHead::<Runtime>::get(), Some(parent.clone()));
    assert_pending(0, &[&wire]);
    assert_block_index(end, &original);
    (
      current_top_storage(),
      class,
      actor,
      identity,
      handle,
      wire,
      Balances::free_balance(&bob),
    )
  });
  let header = parent_header_for(storage.clone(), &[], end);
  assert_construction_parent_matches_state(&mut source, &header);
  let author = |state, parent: &Header| {
    let block = author_complete_block_after(
      state,
      &[],
      parent,
      *parent.number() + 1,
      UserDemand::ActorOnly,
      &Sr25519Keyring::Alice.pair(),
      0,
      &BTreeMap::new(),
    );
    assert_complete_block_replays_natively(&block, &[]);
    block
  };
  let authored = author(storage, &header);
  let live_key = ServiceNodes::<Runtime>::hashed_key_for(actor);
  let process_key = pallet_deos_actors::ActorProcesses::<Runtime>::hashed_key_for(actor);
  let recipient_key = polkadot_sdk::pallet_assets::Account::<Runtime>::hashed_key_for(
    class,
    &identity.sovereign_account,
  );
  let check = |block, after_prepass| {
    let second = block == now + 1;
    let expires = second && after_prepass;
    let closed = expires || block == now + 2;
    assert_pending(0, &[&wire]);
    assert_eq!(ServiceHead::<Runtime>::get(), Some(parent.clone()));
    assert_eq!(MessageQueue::footprint(sibling.clone()), Default::default());
    assert!(Balances::free_balance(&bob) > balance);
    assert_parent_backing(class, 100);
    assert_eq!(Assets::total_issuance(class), 100);
    assert_eq!(Assets::balance(class, &identity.sovereign_account), 0);
    assert_eq!(
      Actors::actor_identity(actor).as_ref(),
      (!closed).then_some(&identity)
    );
    assert_eq!(
      Actors::sovereign_index(&identity.sovereign_account),
      (!closed).then_some(actor)
    );
    let mut receipts = 0;
    let mut closes = 0;
    for record in System::events() {
      match record.event {
        RuntimeEvent::MessageQueue(QueueEvent::Processed {
          origin,
          id,
          success,
          ..
        }) => {
          assert_eq!(record.phase, Phase::Initialization);
          assert_eq!(origin, sibling);
          assert_eq!(id.0, topic);
          assert!(success);
          receipts += 1;
        }
        RuntimeEvent::MessageQueue(
          QueueEvent::ProcessingFailed { .. } | QueueEvent::OverweightEnqueued { .. },
        ) => panic!("unexpected queue refusal"),
        RuntimeEvent::Actors(pallet_deos_actors::Event::ActorClosed { actor_id, reason })
          if actor_id == actor =>
        {
          assert_eq!(reason, pallet_deos_actors::CloseReason::WindowExpired);
          assert_eq!(record.phase, Phase::ApplyExtrinsic(2));
          closes += 1;
        }
        _ => (),
      }
    }
    assert_eq!(receipts, u32::from(block == now));
    assert_eq!(closes, u32::from(expires));
    assert!(polkadot_sdk::sp_io::storage::get(&recipient_key).is_none());
    if closed {
      // Other members are due at 102 and 103. Their repairs do not belong to this target.
      assert!(!DeadlineHandles::<Runtime>::contains_key(actor));
      assert!(!ServiceNodes::<Runtime>::contains_key(actor));
      assert!(Actors::actor_processes(actor).is_none());
      return;
    }
    if second {
      for key in [&live_key, &process_key] {
        let restored = polkadot_sdk::sp_io::storage::get(key).unwrap();
        assert_eq!(&restored[..], authored.post_state.top[key].as_slice());
      }
    }
    let process = Actors::actor_processes(actor).unwrap();
    assert_eq!(process.generation, handle.actor.generation);
    if second || after_prepass {
      assert_block_index(end, &repaired);
      assert!(!DeadlineHandles::<Runtime>::contains_key(actor));
      assert!(!DeadlineHeaders::<Runtime>::contains_key(due));
      assert!(!DeadlinePages::<Runtime>::contains_key(due, handle.page));
      assert!(!DeadlineIndexPositions::<Runtime>::contains_key(due));
      assert_eq!(
        process.residence,
        Some(ProcessResidence::Service(ServiceResidenceKind::Live))
      );
      let node = ServiceNodes::<Runtime>::get(actor).unwrap();
      assert_eq!(node.generation, handle.actor.generation);
      assert_eq!(node.kind, ServiceResidenceKind::Live);
      assert_eq!(node.eligible_from, now + 1);
    } else {
      assert_block_index(end, &original);
      assert_eq!(DeadlineHeaders::<Runtime>::get(due).unwrap().count, 1);
      let page = DeadlinePages::<Runtime>::get(due, handle.page).unwrap();
      assert_eq!(page.entries[usize::from(handle.slot)], Some(handle.actor));
      assert_eq!(
        DeadlineHandles::<Runtime>::get(actor).as_ref(),
        Some(&handle)
      );
      assert_eq!(
        process.residence,
        Some(ProcessResidence::Deadline {
          key: due,
          page: handle.page,
          slot: handle.slot
        })
      );
      assert!(!ServiceNodes::<Runtime>::contains_key(actor));
    }
  };

  let page = DeadlineIndexPages::<Runtime>::hashed_key_for(WakeupClock::Block, 1);
  replay_return(&authored, &check, &page, 3, |attempt| {
    assert_eq!(attempt.len(), 9);
    for (i, (method, bytes, missing)) in attempt.iter().enumerate() {
      assert_eq!(method, if matches!(i, 2 | 7) { "Put" } else { "Get" });
      assert_eq!(*bytes, if i < 2 { 11 } else { 6 });
      assert!(!missing);
    }
  });
  let next = author(authored.post_state.clone(), &authored.block.header);
  replay_return(&next, &check, &live_key, 2, |attempt| {
    // Both singleton visits delete this node. The second reads the restored value.
    assert_eq!(attempt.len(), 10);
    for (method, bytes, missing) in &attempt[..9] {
      assert_eq!((method.as_str(), *bytes, *missing), ("Get", 49, false));
    }
    assert_eq!(attempt[9], ("Put".into(), 0, true));
  });
  let expired = author(next.post_state, &next.block.header);
  let miss = ("Get".to_owned(), 0, true);
  replay_return(&expired, &check, &recipient_key, 2, |attempt| {
    assert_eq!(
      attempt,
      &[miss.clone(), miss.clone(), ("Put".into(), 18, false)]
    );
  });
  check_recovery(&expired, class, &identity.sovereign_account, &wire);
  if h1_storage_trace::enabled() {
    // Independent replays of the same block, not additional queue visits.
    let index =
      pallet_deos_actors::SovereignIndex::<Runtime>::hashed_key_for(&identity.sovereign_account);
    replay_return(&expired, &check, &index, 2, |attempt| {
      assert_eq!(attempt, &[miss.clone(), miss.clone()]);
    });
    let handle_key = DeadlineHandles::<Runtime>::hashed_key_for(actor);
    for key in [&live_key, &process_key, &handle_key] {
      replay_return(&expired, &check, key, 1, |operations| {
        assert!(operations.is_empty())
      });
    }
  }
}

fn overclaim_wire(recipient: &crate::AccountId) -> Vec<u8> {
  VersionedXcm::from(Xcm::<RuntimeCall>(vec![
    unpaid(),
    ReserveAssetDeposited(reserve(100)),
    deposit(recipient),
    ClaimAsset {
      assets: reserve(101),
      ticket: Location::here(),
    },
    ReserveAssetDeposited(reserve(100)),
  ]))
  .encode()
}

fn one_unit_claim(destination: Option<&crate::AccountId>, topic: Option<[u8; 32]>) -> Vec<u8> {
  let mut steps = vec![
    unpaid(),
    ClaimAsset {
      assets: reserve(1),
      ticket: Location::here(),
    },
  ];
  if let Some(who) = destination {
    steps.push(deposit(who));
  }
  if let Some(id) = topic {
    steps.push(SetTopic(id));
  }
  VersionedXcm::from(Xcm::<RuntimeCall>(steps)).encode()
}

// Prepared native parent: no attribution of this initial entitlement to relay traffic.
pub(in crate::tests::production_block_replay) fn prepare_claim_pair(
  class: u32,
  destinations: &[crate::AccountId; 2],
  topic: [u8; 32],
) -> Vec<InboundDownwardMessage> {
  use crate::configs::assets_config::AssetRegistryAccount;
  use polkadot_sdk::frame_support::traits::AccountTouch;
  let blocked = &destinations[0];
  assert_ok!(<Assets as AccountTouch<_, _>>::touch(
    class, blocked, blocked
  ));
  assert_ok!(Assets::block(
    RuntimeOrigin::signed(AssetRegistryAccount::get()),
    class,
    blocked.clone().into()
  ));
  independent_trap(&trap_wire(1, false));
  assert_parent_backing(class, 1);
  destinations
    .iter()
    .map(|who| InboundDownwardMessage {
      sent_at: 1,
      msg: one_unit_claim(Some(who), Some(topic)),
    })
    .collect()
}

#[test]
fn retired_parent_claim_distinguishes_blocked_destinations_only_in_receipts() {
  use crate::{configs::assets_config::AssetRegistryAccount, tests::common::held};
  use polkadot_sdk::{
    frame_support::{
      storage::storage_prefix,
      traits::{AccountTouch, ServiceQueues},
    },
    sp_io::hashing::blake2_256,
  };

  let destinations = [Sr25519Keyring::Bob, Sr25519Keyring::Charlie].map(|key| key.to_account_id());
  let relay = Location::parent();
  let events_key = storage_prefix(b"System", b"Events").to_vec();
  for preset in crate::genesis_config_presets::preset_names() {
    let mut ext = externalities_with_bound_code(preset_genesis_storage(&[], &preset));
    let (state, class) = ext.execute_with(|| {
      let class = assert_preset_assets(&preset);
      System::set_block_number(1);
      for who in &destinations {
        assert_ok!(<Assets as AccountTouch<_, _>>::touch(class, who, who));
        assert_ok!(Assets::block(
          RuntimeOrigin::signed(AssetRegistryAccount::get()),
          class,
          who.clone().into()
        ));
      }
      independent_trap(&trap_wire(1, false));
      assert_parent_backing(class, 1);
      System::reset_events();
      (current_top_storage(), class)
    });

    let shared = [42; 32];
    let mut hashes = BTreeSet::new();
    let cases = [None, Some(shared)].map(|topic| {
      destinations.each_ref().map(|who| {
        let mut fork = externalities_with_bound_code(state.clone());
        fork.execute_with(|| {
          let wire = one_unit_claim(Some(who), topic);
          let hash = blake2_256(&wire);
          assert!(hashes.insert(hash));
          assert_ne!(hash, shared);
          MessageQueue::enqueue_message(
            wire.as_slice().try_into().unwrap(),
            AggregateMessageOrigin::Parent,
          );
          assert_pending(0, &[&wire]);
          MessageQueue::service_queues(crate::configs::MessageQueueServiceWeight::get());
          assert_pending(0, &[]);
          assert_eq!(ServiceHead::<Runtime>::get(), None);
          assert_eq!(Assets::total_issuance(class), 1);
          assert_parent_backing(class, 1);
          for account in &destinations {
            assert_eq!(Assets::balance(class, account), 0);
            let local = Location::new(
              0,
              [AccountId32 {
                network: None,
                id: account.clone().into(),
              }],
            );
            assert_eq!(held(&local, relay.clone()), 0);
          }
          (
            topic.unwrap_or(hash),
            current_top_storage().top,
            System::events(),
          )
        })
      })
    });
    // Compare the entire union first, including absent keys and raw event storage.
    let changed = |a: &BTreeMap<Vec<u8>, Vec<u8>>, b: &BTreeMap<Vec<u8>, Vec<u8>>| {
      a.keys()
        .chain(b.keys())
        .filter(|k| a.get(*k) != b.get(*k))
        .cloned()
        .collect::<BTreeSet<_>>()
    };
    let [[(_, a, _), (_, b, _)], [(_, tagged_a, _), (_, tagged_b, _)]] = &cases;
    assert!(
      tagged_a == tagged_b,
      "tagged TOP must match before normalization"
    );
    for (left, right) in [(a, b), (a, tagged_a), (b, tagged_b)] {
      assert_eq!(changed(left, right), BTreeSet::from([events_key.clone()]));
    }
    let mut normalized = BTreeSet::new();
    for (id, top, mut records) in cases.into_iter().flatten() {
      assert_eq!(top[&events_key], records.encode());
      let mut order = Vec::new();
      for record in &mut records {
        match &mut record.event {
          RuntimeEvent::PolkadotXcm(XcmEvent::AssetsClaimed { origin, hash, .. }) => {
            assert_eq!(*origin, relay);
            assert_eq!(*hash, ticket(1));
            order.push("claim");
          }
          RuntimeEvent::PolkadotXcm(XcmEvent::ProcessXcmError {
            origin,
            message_id,
            error: XcmError::FailedToTransactAsset(_),
          }) => {
            assert_eq!(*origin, relay);
            assert_eq!(*message_id, id);
            *message_id = [0; 32];
            order.push("refused");
          }
          RuntimeEvent::PolkadotXcm(XcmEvent::AssetsTrapped { origin, hash, .. }) => {
            assert_eq!(*origin, relay);
            assert_eq!(*hash, ticket(1));
            order.push("restored");
          }
          RuntimeEvent::MessageQueue(QueueEvent::Processed {
            origin,
            id: receipt,
            success,
            ..
          }) => {
            assert_eq!(*origin, AggregateMessageOrigin::Parent);
            assert!(!*success);
            assert_eq!(receipt.0, id);
            *receipt = H256::zero();
            order.push("retired");
          }
          RuntimeEvent::MessageQueue(_) | RuntimeEvent::PolkadotXcm(_) => {
            panic!("unexpected queue or XCM event")
          }
          _ => (),
        }
      }
      assert_eq!(order, ["claim", "refused", "restored", "retired"]);
      normalized.insert(records.encode());
    }
    assert_eq!(normalized.len(), 1);
  }
}

#[test]
fn parent_claim_snapshot_does_not_reserve_the_following_entitlement() {
  use crate::configs::assets_config::AssetRegistryAccount;
  use polkadot_sdk::{
    frame_support::traits::{AccountTouch, ServiceQueues},
    pallet_message_queue::Pages,
    sp_io::{hashing::blake2_256, storage},
  };
  let parent = AggregateMessageOrigin::Parent;
  let first = Sr25519Keyring::Bob.to_account_id();
  for preset in crate::genesis_config_presets::preset_names() {
    // Same unreserved 101-unit snapshot, before either FIFO item has run.
    let mut ext = externalities_with_bound_code(preset_genesis_storage(&[], &preset));
    let (state, class, recipient) = ext.execute_with(|| {
      let class = assert_preset_assets(&preset);
      System::set_block_number(1);
      independent_trap(&trap_wire(101, false));
      let recipient = Actors::sovereign_account_id_system(Actors::next_actor_id());
      assert_eq!(Actors::sovereign_index(&recipient), None);
      (current_top_storage(), class, recipient)
    });
    let wire = overclaim_wire(&recipient);
    enum Prefix {
      Fresh,
      NoDeposit,
      Liquid,
      Blocked,
    }
    use Prefix::*;
    let mut liquid = None;
    for case in [Fresh, NoDeposit, Liquid, Blocked] {
      let blocked = matches!(case, Blocked);
      let deliver = matches!(case, Fresh | Liquid);
      let mut fork = externalities_with_bound_code(state.clone());
      fork.execute_with(|| {
        if matches!(case, Liquid | Blocked) {
          assert_ok!(<Assets as AccountTouch<_, _>>::touch(class, &first, &first));
          if blocked {
            assert_ok!(Assets::block(
              RuntimeOrigin::signed(AssetRegistryAccount::get()),
              class,
              first.clone().into()
            ));
          }
        }
        let prefix = one_unit_claim((!matches!(case, NoDeposit)).then_some(&first), None);
        for body in [&prefix, &wire] {
          MessageQueue::enqueue_message(body.as_slice().try_into().unwrap(), parent.clone());
        }
        System::reset_events();
        assert_pending(0, &[&prefix, &wire]);
        if matches!(case, Liquid | Blocked) {
          // Include both queue bodies and all custody state in the comparison.
          let mut top = current_top_storage().top;
          let key = polkadot_sdk::pallet_assets::Account::<Runtime>::hashed_key_for(class, &first);
          let account = top.remove(&key).unwrap();
          if blocked {
            let (original, rest) = liquid.take().unwrap();
            assert_ne!(original, account);
            assert!(rest == top, "only the recipient account may differ");
          } else {
            liquid = Some((account, top));
          }
        }
        assert_parent_backing(class, 101);
        assert_eq!(Assets::total_issuance(class), 101);
        assert_eq!(Assets::balance(class, &first), 0);
        assert_eq!(Assets::balance(class, &recipient), 0);
        let service =
          || MessageQueue::service_queues(crate::configs::MessageQueueServiceWeight::get());
        service();
        let mut events = Vec::new();
        for record in System::events() {
          match record.event {
            RuntimeEvent::PolkadotXcm(XcmEvent::AssetsClaimed { hash, .. }) => {
              events.push(("claim", hash))
            }
            RuntimeEvent::PolkadotXcm(XcmEvent::AssetsTrapped { hash, .. }) => {
              events.push(("trap", hash))
            }
            RuntimeEvent::MessageQueue(QueueEvent::Processed {
              origin,
              id,
              success,
              ..
            }) => {
              assert_eq!(origin, parent);
              events.push((if success { "processed" } else { "incomplete" }, id));
            }
            RuntimeEvent::PolkadotXcm(XcmEvent::ProcessXcmError {
              origin,
              error: XcmError::FailedToTransactAsset(_),
              message_id,
            }) => {
              assert_eq!(origin, Location::parent());
              events.push(("refused", H256::from(message_id)));
            }
            RuntimeEvent::MessageQueue(
              QueueEvent::ProcessingFailed { .. } | QueueEvent::OverweightEnqueued { .. },
            )
            | RuntimeEvent::PolkadotXcm(
              XcmEvent::AssetsTrapFailed { .. } | XcmEvent::ProcessXcmError { .. },
            ) => panic!("unexpected failure"),
            _ => (),
          }
        }
        let processed = |body: &[u8]| ("processed", H256::from(blake2_256(body)));
        if deliver {
          assert_eq!(events, [("claim", ticket(1)), processed(&prefix)]);
          // The committed prefix remains marked in the same page. Only the exact suffix is ready.
          let mut heap = (prefix.len() as u32, true).encode();
          heap.extend_from_slice(&prefix);
          let offset = heap.len() as u32;
          let size = wire.len() as u32;
          (size, false).encode_to(&mut heap);
          heap.extend_from_slice(&wire);
          let page = Pages::<Runtime>::get(parent.clone(), 0).unwrap();
          assert_eq!(
            page.encode(),
            (1u32, size, 1u32, offset, offset, heap).encode()
          );
          let footprint = MessageQueue::footprint(parent.clone()).storage;
          assert_eq!((footprint.count, footprint.size), (1, u64::from(size)));
          assert_eq!(ServiceHead::<Runtime>::get(), Some(parent.clone()));
        } else {
          let mut expected = vec![("claim", ticket(1))];
          let prefix_id = H256::from(blake2_256(&prefix));
          if blocked {
            expected.push(("refused", prefix_id));
          }
          expected.extend([
            ("trap", ticket(1)),
            (if blocked { "incomplete" } else { "processed" }, prefix_id),
            ("claim", ticket(101)),
            ("trap", ticket(201)),
            processed(&wire),
          ]);
          assert_eq!(events, expected);
          assert_pending(0, &[]);
          assert_eq!(ServiceHead::<Runtime>::get(), None);
        }
        assert_eq!(Assets::balance(class, &first), u128::from(deliver));
        assert_eq!(
          Assets::balance(class, &recipient),
          if deliver { 0 } else { 100 }
        );
        assert_parent_backing(class, if deliver { 100 } else { 201 });
        assert_eq!(
          Assets::total_issuance(class),
          if deliver { 101 } else { 301 }
        );
        let root = storage::root(crate::VERSION.state_version());
        let retry = service();
        if deliver {
          assert!(retry.ref_time() > 0 && retry.proof_size() > 0);
        }
        assert_eq!(storage::root(crate::VERSION.state_version()), root);
      });
    }
  }
}

fn trap_wire(amount: crate::Balance, descendant: bool) -> Vec<u8> {
  let mut program = vec![unpaid(), ReserveAssetDeposited(reserve(amount))];
  if descendant {
    program.push(DescendOrigin([PalletInstance(42)].into()));
  }
  program.push(Trap(0));
  VersionedXcm::from(Xcm::<RuntimeCall>(program)).encode()
}

// Direct processor setup, not a way for later Parent traffic to bypass a queued head.
fn independent_trap(backing: &[u8]) {
  assert_eq!(
    <Runtime as pallet_message_queue::Config>::MessageProcessor::process_message(
      backing,
      AggregateMessageOrigin::Parent,
      &mut WeightMeter::with_limit(crate::configs::MessageQueueServiceWeight::get()),
      &mut polkadot_sdk::sp_io::hashing::blake2_256(backing),
    ),
    Ok(false)
  );
}

fn check_recovery(expired: &AuthoredBlock, class: u32, recipient: &crate::AccountId, wire: &[u8]) {
  use crate::tests::common::held;
  use polkadot_sdk::{frame_support::traits::ServiceQueues, pallet_assets::Event as AssetEvent};

  let parent = AggregateMessageOrigin::Parent;
  let relay = Location::parent();
  let child = Location::new(1, [PalletInstance(42)]);
  let unit = trap_wire(1, false);
  check_fifo_dependency(expired, class, recipient, wire, &unit);
  let other = trap_wire(1, true);
  for (descendant, setup) in [(true, &other), (false, &unit)] {
    let mut ext = externalities_with_bound_code(expired.post_state.clone());
    assert_eq!(ext.backend.root(), expired.block.header.state_root());
    ext.execute_with(|| {
      assert_pending(0, &[wire]);
      assert_parent_backing(class, 100);
      independent_trap(setup);
      System::reset_events();
      let check = |settled: bool| {
        let other = u128::from(descendant);
        let backing = if settled { 201 } else { 101 };
        let delivered = if settled { 100 } else { 0 };
        assert_eq!(held(&relay, relay.clone()), backing - other);
        assert_eq!(held(&child, relay.clone()), other);
        assert_eq!(
          Assets::balance(class, &crate::configs::fixture_trap_account()),
          backing
        );
        assert_eq!(Assets::balance(class, recipient), delivered);
        assert_eq!(Assets::total_issuance(class), backing + delivered);
        assert_ok!(crate::PolkadotXcm::try_state_trap_account());
        assert_eq!(Actors::sovereign_index(recipient), None);
        assert_eq!(
          ServiceHead::<Runtime>::get(),
          (!settled).then_some(parent.clone())
        );
        if settled {
          assert_pending(0, &[]);
        } else {
          assert_pending(0, &[wire]);
        }
        let mut events = Vec::new();
        for record in System::events() {
          match record.event {
            RuntimeEvent::Assets(AssetEvent::IssuedCredit { asset_id, amount })
              if asset_id == class =>
            {
              assert_eq!(amount, 100);
              events.push("issue");
            }
            RuntimeEvent::Assets(AssetEvent::Deposited {
              asset_id,
              who,
              amount,
            }) if asset_id == class && &who == recipient => {
              assert_eq!(amount, 100);
              events.push("deliver");
            }
            RuntimeEvent::PolkadotXcm(XcmEvent::AssetsClaimed { hash, .. }) => {
              assert_eq!(hash, ticket(101));
              events.push("claim");
            }
            RuntimeEvent::PolkadotXcm(XcmEvent::AssetsTrapped { hash, .. }) => {
              assert_eq!(hash, ticket(201));
              events.push("trap");
            }
            RuntimeEvent::MessageQueue(QueueEvent::Processed {
              origin,
              id,
              success,
              ..
            }) => {
              assert_eq!(origin, parent);
              assert_eq!(id.0, polkadot_sdk::sp_io::hashing::blake2_256(wire));
              assert!(success);
              events.push("processed");
            }
            RuntimeEvent::MessageQueue(
              QueueEvent::ProcessingFailed { .. } | QueueEvent::OverweightEnqueued { .. },
            )
            | RuntimeEvent::PolkadotXcm(
              XcmEvent::AssetsTrapFailed { .. } | XcmEvent::ProcessXcmError { .. },
            ) => panic!("unexpected failure"),
            _ => (),
          }
        }
        if settled {
          assert_eq!(
            events,
            ["issue", "deliver", "claim", "issue", "trap", "processed"]
          );
        } else {
          assert!(events.is_empty());
        }
      };
      check(false);
      for _ in 0..2 {
        MessageQueue::service_queues(crate::configs::MessageQueueServiceWeight::get());
        check(!descendant);
      }
    });
  }
}

fn check_fifo_dependency(
  expired: &AuthoredBlock,
  class: u32,
  recipient: &crate::AccountId,
  wire: &[u8],
  unit: &[u8],
) {
  use polkadot_sdk::{
    frame_support::traits::ServiceQueues,
    sp_io::{hashing::blake2_256, storage},
  };

  let mut ext = externalities_with_bound_code(expired.post_state.clone());
  assert_eq!(ext.backend.root(), expired.block.header.state_root());
  ext.execute_with(|| {
    let parent = AggregateMessageOrigin::Parent;
    let service = || MessageQueue::service_queues(crate::configs::MessageQueueServiceWeight::get());
    let root = || storage::root(crate::VERSION.state_version());
    assert_pending(0, &[wire]);
    MessageQueue::enqueue_message(unit.try_into().unwrap(), parent.clone());
    System::reset_events();
    let blocked = root();
    for _ in 0..2 {
      assert_eq!(ServiceHead::<Runtime>::get(), Some(parent.clone()));
      assert_pending(0, &[wire, unit]);
      assert_parent_backing(class, 100);
      assert_eq!(Assets::total_issuance(class), 100);
      assert_eq!(Assets::balance(class, recipient), 0);
      assert!(service().ref_time() > 0);
      assert_eq!(root(), blocked);
    }

    // A distinct, independently executed occurrence supplies the missing unit.
    // The identical queued body is still owed and must run only after the head.
    independent_trap(unit);
    assert_pending(0, &[wire, unit]);
    assert_parent_backing(class, 101);
    assert_eq!(Assets::total_issuance(class), 101);
    System::reset_events();
    service();
    assert_pending(0, &[]);
    assert_eq!(ServiceHead::<Runtime>::get(), None);
    assert_parent_backing(class, 202);
    assert_eq!(Assets::total_issuance(class), 302);
    assert_eq!(Assets::balance(class, recipient), 100);
    assert_eq!(Actors::sovereign_index(recipient), None);
    let mut order = Vec::new();
    for record in System::events() {
      match record.event {
        RuntimeEvent::MessageQueue(QueueEvent::Processed {
          origin,
          id,
          success,
          ..
        }) => {
          assert_eq!(origin, parent);
          assert_eq!(id.0, blake2_256(if success { wire } else { unit }));
          order.push(if success { "head" } else { "follower" });
        }
        RuntimeEvent::PolkadotXcm(XcmEvent::AssetsClaimed { hash, .. }) => {
          assert_eq!(hash, ticket(101));
          order.push("claim");
        }
        RuntimeEvent::PolkadotXcm(XcmEvent::AssetsTrapped { hash, .. }) => {
          assert!(hash == ticket(201) || hash == ticket(1));
          order.push(if hash == ticket(201) {
            "re-trap"
          } else {
            "unit"
          });
        }
        RuntimeEvent::PolkadotXcm(XcmEvent::ProcessXcmError {
          error, message_id, ..
        }) => {
          assert_eq!(error, XcmError::Trap(0));
          assert_eq!(message_id, blake2_256(unit));
          order.push("explicit trap");
        }
        RuntimeEvent::MessageQueue(
          QueueEvent::ProcessingFailed { .. } | QueueEvent::OverweightEnqueued { .. },
        )
        | RuntimeEvent::PolkadotXcm(XcmEvent::AssetsTrapFailed { .. }) => {
          panic!("unexpected failure")
        }
        _ => (),
      }
    }
    assert_eq!(
      order,
      [
        "claim",
        "re-trap",
        "head",
        "explicit trap",
        "unit",
        "follower"
      ]
    );
    let drained = root();
    service();
    assert_eq!(root(), drained);
  });
}

fn replay_return(
  authored: &AuthoredBlock,
  check: &impl Fn(u32, bool),
  key: &[u8],
  repetitions: usize,
  verify: impl Fn(&[(String, usize, bool)]),
) {
  let [context, timestamp, prepass] = authored.block.extrinsics.as_slice() else {
    panic!("expected three inherents")
  };
  assert!(matches!(
    prepass.function,
    RuntimeCall::Actors(pallet_deos_actors::Call::actor_prepass {})
  ));
  let mut ext = externalities_with_bound_code(authored.pre_state.clone());
  let recorder = Recorder::<polkadot_sdk::sp_core::Blake2Hasher>::default();
  ext.register_extension(ProofSizeExt::new(RecordingProofSizeProvider::new(
    recorder.clone(),
  )));
  // Same overlay and Recorder throughout execution; diagnostic reads use the original backend.
  let inspect = |ext: &mut TestExternalities, after_prepass| {
    let before = recorder.estimate_encoded_size();
    ext.execute_with(|| check(*authored.block.header.number(), after_prepass));
    assert_eq!(recorder.estimate_encoded_size(), before);
  };
  ext.execute_with_recorder(recorder.clone(), || {
    let initialize = || Executive::initialize_block(&authored.block.header);
    if h1_storage_trace::enabled() {
      let (_, operations) = h1_storage_trace::key_operations("parent-initialize", key, initialize);
      let width = operations.len() / repetitions;
      assert_eq!(operations.len(), width * repetitions);
      for i in 0..repetitions {
        verify(&operations[i * width..(i + 1) * width]);
      }
    } else {
      initialize();
    }
  });
  inspect(&mut ext, false);
  ext.execute_with_recorder(recorder.clone(), || {
    for xt in [context, timestamp] {
      Executive::apply_extrinsic(xt.clone()).unwrap().unwrap();
    }
  });
  inspect(&mut ext, false);
  ext.execute_with_recorder(recorder.clone(), || {
    Executive::apply_extrinsic(prepass.clone())
      .unwrap()
      .unwrap()
  });
  inspect(&mut ext, true);
  let final_header = ext.execute_with_recorder(recorder.clone(), Executive::finalize_block);
  assert_eq!(final_header, authored.block.header);
  inspect(&mut ext, true);
}
