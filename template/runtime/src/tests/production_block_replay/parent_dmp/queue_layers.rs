//! Distinguish item entry from XCM instruction transactions and executor recursion.
use super::*;
use codec::Decode;
use polkadot_sdk::{
  frame_support::{
    assert_noop,
    storage::{
      transactional::{TRANSACTION_LEVEL_KEY, TRANSACTIONAL_LIMIT},
      unhashed,
    },
    traits::{EnqueueMessage, Hooks, ProcessMessageError},
  },
  pallet_message_queue::{Call, Error},
  sp_genesis_builder::PresetId,
  sp_io::storage,
  sp_keyring::Sr25519Keyring,
};

thread_local! {
  static LAYERS: std::cell::RefCell<Option<Vec<u32>>> = const { std::cell::RefCell::new(None) };
}

pub(crate) fn observe_prepare() {
  LAYERS.with_borrow_mut(|layers| {
    if let Some(depths) = layers {
      depths.push(unhashed::get_or_default(TRANSACTION_LEVEL_KEY));
    }
  });
}

#[test]
fn parent_queue_layers_in_automatic_and_signed_manual_service() {
  for preset in crate::genesis_config_presets::preset_names() {
    check_service(
      &preset,
      preset_genesis_storage(&[], &preset),
      &[],
      &mut Vec::new(),
    );
  }
}

#[cfg(not(feature = "benchmark-authority-scaffolding"))]
#[test]
#[ignore = "requires DEOS_PRODUCTION_WASM"]
fn parent_queue_layers_in_automatic_and_signed_manual_service_wasm() {
  let wasm = production_wasm();
  let output = std::env::var_os("DEOS_PARENT_PVF_OUTPUT").map(std::path::PathBuf::from);
  if let Some(path) = &output {
    assert!(
      path.is_absolute() && !path.try_exists().unwrap(),
      "expected a new absolute PVF directory"
    );
  }
  let mut fixtures = Vec::new();
  check_wasm_presets(&wasm, |id, storage| {
    let mut pair = Vec::new();
    check_service(&id.to_owned(), storage, &wasm, &mut pair);
    let [intake, service] = pair.as_slice() else {
      panic!("expected exactly one automatic pair")
    };
    assert_eq!(service.params.parent_head, intake.result.head_data);
    fixtures.push((id.to_owned(), pair));
  });
  // No files until both presets and the non-exported manual controls pass.
  if let Some(path) = output {
    std::fs::create_dir(&path).unwrap();
    for (preset, pair) in fixtures {
      for (stage, candidate) in ["intake", "service"].into_iter().zip(pair) {
        pvf_fixture::write_candidate(&path, &format!("{preset}-{stage}"), candidate).unwrap();
      }
    }
  }
}

// This proof is a separate read of the oracle state under the sealed output root.
// ValidationResult itself carries neither account values nor a split disposition.
fn check_delivery_state(
  state: &Storage,
  sealed: &Header,
  recipient: &crate::AccountId,
  paid: bool,
) {
  use crate::configs::close_binding::parent_batch::USE_KEY;
  use polkadot_sdk::pallet_assets;
  let mut ext = externalities_with_bound_code(state.clone());
  assert_eq!(ext.backend.root(), sealed.state_root());
  let id = ext.execute_with(|| AssetRegistry::location_to_asset(Location::parent()).unwrap());
  let class = pallet_assets::Asset::<Runtime>::hashed_key_for(id);
  let account = pallet_assets::Account::<Runtime>::hashed_key_for(id, recipient);
  let proof = crate::tests::common::record_parent(&mut ext, || {
    for key in [class.as_slice(), account.as_slice(), USE_KEY] {
      let _ = storage::get(key);
    }
  });
  assert_eq!(proof.value(&class), Some(state.top[&class].clone()));
  assert_eq!(
    proof.value(&account),
    paid.then(|| state.top[&account].clone())
  );
  assert_eq!(proof.value(USE_KEY), None);
  ext.execute_with(|| {
    let amount = if paid { 100 } else { 0 };
    assert_eq!(Assets::total_issuance(id), amount);
    assert_eq!(Assets::balance(id, recipient), amount);
  });
}

fn check_service(
  preset: &PresetId,
  genesis: Storage,
  wasm: &[u8],
  _pair: &mut Vec<pvf_fixture::Candidate>,
) {
  let signer = Sr25519Keyring::Alice.pair();
  let recipient = crate::AccountId::new([77; 32]);
  let wire = VersionedXcm::from(Xcm::<RuntimeCall>(vec![
    unpaid(),
    ReserveAssetDeposited(reserve(100)),
    deposit(&recipient),
  ]))
  .encode();
  let mut chain = ParentChain::new(preset, genesis, wasm);
  let intake = chain.author(&signer, [wire.as_slice()]);
  let header = assert_complete_block_replays_with_aura(&intake);
  externalities_with_bound_code(intake.post_state.clone()).execute_with(|| {
    assert_eq!(LastDmqMqcHead::<Runtime>::get().head(), chain.dmq.head());
    assert_pending(0, &[&wire]);
    assert!(!storage::exists(TRANSACTION_LEVEL_KEY));
  });
  #[cfg(not(feature = "benchmark-authority-scaffolding"))]
  let guest = (!wasm.is_empty()).then(|| guest::Guest::new(wasm));
  #[cfg(not(feature = "benchmark-authority-scaffolding"))]
  if let Some(guest) = &guest {
    let (_, candidate) = guest.check_intake(preset, &chain.parent, &intake, &header, 1);
    _pair.push(candidate);
  }
  check_delivery_state(&intake.post_state, &header, &recipient, false);
  let origin = AggregateMessageOrigin::Parent;
  let weight_limit = crate::configs::MessageQueueServiceWeight::get();
  let call = RuntimeCall::MessageQueue(Call::execute_overweight {
    message_origin: origin.clone(),
    page: 0,
    index: 0,
    weight_limit,
  });

  for manual in [false, true] {
    let mut parent = header.clone();
    let mut state = intake.post_state.clone();
    let mut calls = Vec::new();
    if manual {
      // Only the manual branch prepares eligibility. No claim of natural overweight.
      state = externalities_with_bound_code(state).execute_with(|| {
        MessageQueue::sweep_queue(origin.clone());
        current_top_storage()
      });
      // Re-anchor the prepared parent without carrying the original Aura seal.
      parent = parent_header_for(state.clone(), wasm, 1);
      assert_ne!(parent.state_root(), header.state_root());
      calls.push((&signer, 0, &call));
    }

    // Isolated guard controls. Neither synthetic depth is carried into block 2.
    LAYERS.set(Some(Vec::new()));
    externalities_with_bound_code(state.clone()).execute_with(|| {
      System::reset_events();
      let ambient = TRANSACTIONAL_LIMIT - u32::from(manual);
      storage::set(TRANSACTION_LEVEL_KEY, &ambient.encode());
      if manual {
        assert_noop!(
          MessageQueue::execute_overweight(
            RuntimeOrigin::signed(Sr25519Keyring::Alice.to_account_id()),
            origin.clone(),
            0,
            0,
            weight_limit
          ),
          Error::<Runtime>::TemporarilyUnprocessable
        );
        assert_pending(0, &[&wire]);
      } else {
        MessageQueue::on_initialize(2);
        assert!(System::events().iter().any(|r| matches!(
          r.event,
          RuntimeEvent::MessageQueue(QueueEvent::ProcessingFailed {
            error: ProcessMessageError::StackLimitReached,
            ..
          })
        )));
        assert_pending(0, &[]);
      }
      let asset = AssetRegistry::location_to_asset(Location::parent()).unwrap();
      assert_eq!(Assets::total_issuance(asset), 0);
    });

    LAYERS.with_borrow(|seen| assert!(seen.as_ref().unwrap().is_empty()));
    let authored = author_complete_block_after_with_context(
      state,
      wasm,
      &parent,
      2,
      UserDemand::ActorOnly,
      &signer,
      0,
      &BTreeMap::new(),
      &calls,
      inherent(&parent, 2, &mut chain.dmq, []),
    );
    let depth = 1 + u32::from(manual);
    LAYERS.with_borrow(|seen| assert_eq!(seen.as_deref(), Some([depth].as_slice())));
    let sealed = assert_complete_block_replays_with_aura(&authored);
    assert_eq!(*sealed.parent_hash(), parent.hash());
    assert_eq!(LAYERS.take().unwrap(), [depth, depth]);
    let credit = pvf_fixture::FirstCredit {
      holder: &recipient,
      amount: 100,
    };
    let bind = |expected| {
      pvf_fixture::check_parent_binding(preset, &authored.pre_state, &authored.post_state, expected)
    };
    let id = bind(Some(credit)).unwrap();
    assert!(bind(None).unwrap_err().ends_with("preset Parent class"));
    let other = crate::AccountId::new([78; 32]);
    for wrong in [
      pvf_fixture::FirstCredit {
        amount: 99,
        ..credit
      },
      pvf_fixture::FirstCredit {
        holder: &other,
        ..credit
      },
    ] {
      assert!(bind(Some(wrong)).unwrap_err().contains("holder or amount"));
    }
    // Keep the correct holder and supply but change a non-accounting class field.
    let mut stale = authored.post_state.clone();
    let key = polkadot_sdk::pallet_assets::Asset::<Runtime>::hashed_key_for(id);
    let raw = stale.top.get_mut(&key).unwrap();
    let mut class = polkadot_sdk::pallet_assets::AssetDetails::<
      crate::Balance,
      crate::AccountId,
      crate::Balance,
    >::decode(&mut &raw[..])
    .unwrap();
    class.min_balance += 1;
    *raw = class.encode();
    assert!(
      pvf_fixture::check_parent_binding(preset, &authored.pre_state, &stale, Some(credit))
        .unwrap_err()
        .ends_with("preset Parent class")
    );
    #[cfg(not(feature = "benchmark-authority-scaffolding"))]
    if let Some(guest) = &guest {
      let replay = replay_authored_block(&authored, wasm, "Parent queue service");
      assert_eq!(replay.pre_state_root, *parent.state_root());
      let block = Block {
        header: sealed.clone(),
        extrinsics: authored.block.extrinsics,
      };
      let mut fee = 0;
      if manual {
        fee = guest.check_signed_admission(
          preset,
          (&authored.pre_state, &authored.post_state, &parent, &block),
          (block.extrinsics.len() - 1).try_into().unwrap(),
          &Sr25519Keyring::Alice.to_account_id(),
          0,
        );
      }
      let (bytes, candidate) = guest.check_validation(
        preset,
        (
          authored.pre_state,
          authored.post_state.clone(),
          &parent,
          block,
          authored.inherent_data,
        ),
        0,
        Some(credit),
      );
      if !manual {
        _pair.push(candidate);
      }
      println!(
        "parent_service preset={preset} manual={manual} native_depth={depth} fee={fee} parent={:?} state={:?} validation_bytes={bytes}",
        replay.pre_state_root, replay.post_state_root
      );
    }
    check_delivery_state(&authored.post_state, &sealed, &recipient, true);
    externalities_with_bound_code(authored.post_state).execute_with(|| {
      assert!(!storage::exists(TRANSACTION_LEVEL_KEY));
      assert_eq!(
        System::account_nonce(Sr25519Keyring::Alice.to_account_id()),
        u32::from(manual)
      );
      assert_pending(0, &[]);
      let asset = AssetRegistry::location_to_asset(Location::parent()).unwrap();
      assert_parent_backing(asset, 0);
    });
  }
}
