//! Test-only comparison with the isolated Rococo fixed allocation, not grant admission.
use super::*;
use crate::configs::close_binding::parent_batch::{SplitAdmission, SplitPolicy};
use polkadot_sdk::{
  cumulus_pallet_parachain_system::{
    Call, RelayChainStateProof,
    relay_state_snapshot::{Error as ProofError, ReadEntryErr},
  },
  frame_support::storage::storage_prefix,
};

fn fixed_split() -> InboundDownwardMessage {
  let mut msg = RELAY_SPLIT_PAYLOAD.to_vec();
  let topic_start = msg.len() - 32;
  msg[topic_start..].copy_from_slice(&ROUTER_SPLIT_TOPIC);
  InboundDownwardMessage { sent_at: 2, msg }
}

#[cfg(not(feature = "benchmark-authority-scaffolding"))]
#[test]
#[ignore = "requires DEOS_PRODUCTION_WASM"]
fn exact_split_retention_wasm() {
  let wasm = production_wasm();
  check_wasm_presets(&wasm, |id, storage| {
    check_exact_split(&id.to_owned(), storage, &wasm);
  });
}

#[test]
fn exact_split_retention() {
  for preset in crate::genesis_config_presets::preset_names() {
    check_exact_split(&preset, preset_genesis_storage(&[], &preset), &[]);
  }
}

// Supply a matching synthetic relay use without installing any trial binding.
fn check_exact_split(
  preset: &polkadot_sdk::sp_genesis_builder::PresetId,
  genesis: Storage,
  wasm: &[u8],
) {
  use crate::configs::close_binding::parent_batch::{BatchSplits, USE_KEY};
  use polkadot_sdk::{pallet_message_queue as mq, sp_io::storage};
  assert!(!BatchSplits::get() && SplitPolicy::get() == SplitAdmission::Unbound);
  let split = fixed_split();
  let link = MessageQueueChain::default().extend_downward(&split).head();
  let key = storage_prefix(b"Dmp", b"SplitUse");
  let page = mq::Pages::<Runtime>::hashed_key_for(AggregateMessageOrigin::Parent, 0u32);
  let signer = sr25519::Pair::from_seed(&[0; 32]);
  let mut chain = ParentChain::new(preset, genesis, wasm);
  #[cfg(not(feature = "benchmark-authority-scaffolding"))]
  let guest = (!wasm.is_empty()).then(|| guest::Guest::new(wasm));
  for n in 1..=3 {
    let intake = n == 2;
    let authored = if intake {
      let data = inherent_with_entries(
        &chain.parent,
        n,
        &mut chain.dmq,
        [split.clone()],
        vec![(key.to_vec(), Some(link).encode())],
      );
      chain.author_with_data(&signer, data)
    } else {
      chain.author(&signer, [])
    };
    let sealed = assert_complete_block_replays_with_aura(&authored);
    assert_eq!(*sealed.parent_hash(), chain.parent.hash());
    #[cfg(not(feature = "benchmark-authority-scaffolding"))]
    if let Some(guest) = &guest {
      let (bytes, _) =
        guest.check_intake(preset, &chain.parent, &authored, &sealed, u32::from(intake));
      println!(
        "exact_split preset={preset} block={n} intake={intake} state={:?} validation_bytes={bytes}",
        sealed.state_root()
      );
    }
    let mut ext = externalities_with_bound_code(authored.post_state.clone());
    assert_eq!(ext.backend.root(), sealed.state_root());
    let proof = crate::tests::common::record_parent(&mut ext, || {
      let _ = storage::get(&page);
      let _ = storage::get(USE_KEY);
    });
    assert_eq!(proof.value(USE_KEY), None);
    assert_eq!(
      proof.value(&page),
      (n >= 2).then(|| authored.post_state.top[&page].clone())
    );
    ext.execute_with(|| {
      if intake {
        let RuntimeCall::ParachainSystem(Call::set_validation_data { data, .. }) =
          &authored.block.extrinsics[0].function
        else {
          unreachable!()
        };
        let relay = RelayChainStateProof::new(
          crate::PARACHAIN_ID.into(),
          data.validation_data.relay_parent_storage_root,
          data.relay_chain_state.clone(),
        )
        .unwrap();
        assert_eq!(
          relay.read_entry::<Option<H256>>(&key, None).unwrap(),
          Some(link)
        );
        assert_transport(&authored.block, H256::zero(), &[&split.msg], 2, 0);
      } else if n == 3 {
        assert_pending(0, &[&split.msg]);
        assert_eq!(
          authored.pre_state.top[&page],
          authored.post_state.top[&page]
        );
      }
      assert_eq!(LastDmqMqcHead::<Runtime>::get().head(), chain.dmq.head());
      assert_parent_receipt(None, preset, 0, n);
      assert_fee_custody(
        AssetRegistry::location_to_asset(Location::parent()).unwrap(),
        0,
        0,
      );
    });
    chain.parent = sealed;
    chain.storage = authored.post_state;
  }
}

// Return the accepted block-2 state before varying either service or supply.
fn fixed_intake<'a>(
  mut intake: ParentChain<'a>,
  split: &InboundDownwardMessage,
  grant: Option<H256>,
) -> ParentChain<'a> {
  use crate::configs::close_binding::parent_batch::{SplitRight, right};
  let signer = sr25519::Pair::from_seed(&[0; 32]);
  let key = storage_prefix(b"Dmp", b"SplitUse");
  SplitPolicy::set(SplitAdmission::ProofOnly);
  crate::configs::with_split_cover(|| {
    intake.advance(&signer, "before fixed split", [], |_, _| {});
    let data = inherent_with_entries(
      &intake.parent,
      2,
      &mut intake.dmq,
      [split.clone()],
      vec![(key.to_vec(), grant.encode())],
    );
    let stamped = [intake.dmq.head().as_bytes(), split.msg.as_slice()].concat();
    let authored = intake.author_with_data(&signer, data);
    intake.accept(authored, "fixed split", |_| {
      assert_eq!(right(), grant.map(SplitRight::Ready));
      assert_pending(0, &[&stamped]);
    });
  });
  intake
}

const PRINCIPAL: u128 = 3_000_000_000_000;

fn assert_fixed_state(stamped: &[u8], grant: Option<H256>, outside: u128, paid: bool) {
  use crate::configs::close_binding::parent_batch::{SplitRight, right};
  let sink = <Runtime as pallet_deos_actors::Config>::FeeSink::get();
  let class = AssetRegistry::location_to_asset(Location::parent()).unwrap();
  let count = u128::from(paid);
  assert_eq!(Assets::balance(class, &sink), count * SPLIT_FEE);
  assert_eq!(
    Assets::balance(class, &crate::AccountId::new([9; 32])),
    count * PRINCIPAL
  );
  assert_eq!(
    Assets::total_issuance(class),
    outside + count * (SPLIT_FEE + PRINCIPAL)
  );
  assert_parent_backing(class, 0);
  assert_eq!(
    right(),
    grant.map(if paid {
      SplitRight::Credited
    } else {
      SplitRight::Ready
    })
  );
  assert_eq!(crate::configs::retained_parent(), None);
  assert_eq!(
    MessageQueue::footprint(AggregateMessageOrigin::Here),
    Default::default()
  );
  if paid {
    assert_pending(0, &[]);
  } else {
    assert_pending(0, &[stamped]);
  }
}

// Direct calls on copies, not a signed extension or a ledger-wide hook.
fn check_shared_mint_limit(storage: &Storage, class: u32, issuer: &crate::AccountId) {
  use crate::configs::{
    admit_independent_mint,
    close_binding::parent_batch::{SplitRight, right},
  };
  use polkadot_sdk::{
    frame_support::traits::{
      fungibles::{Balanced, Mutate},
      tokens::{Fortitude, Precision, Preservation},
    },
    sp_io::storage,
    sp_runtime::DispatchError::Exhausted,
  };
  use primitives::AssetKind;
  let recipient = crate::AccountId::new([77; 32]);
  let root = || storage::root(crate::VERSION.state_version());
  for signed_first in [true, false] {
    externalities_with_bound_code(storage.clone()).execute_with(|| {
      let mint = |signed: bool, amount| {
        let asset = if signed {
          AssetKind::Foreign(class)
        } else {
          AssetKind::Local(class)
        };
        admit_independent_mint(asset, || Ok(amount))?;
        if signed {
          Assets::mint(
            RuntimeOrigin::signed(issuer.clone()),
            class,
            issuer.clone().into(),
            amount,
          )
        } else {
          Assets::mint_into(class, issuer, amount).map(|_| ())
        }
      };
      let before = root();
      assert_eq!(mint(signed_first, 2), Err(Exhausted));
      assert_eq!(root(), before);
      assert_ok!(mint(signed_first, 1));
      let full = u128::MAX - PRINCIPAL - SPLIT_FEE;
      assert_eq!(Assets::total_issuance(class), full);
      assert_eq!(Assets::balance(class, issuer), 1);
      let reserved = root();
      assert_eq!(mint(!signed_first, 1), Err(Exhausted));
      assert_eq!(root(), reserved);

      // Moving the issued unit neither frees room nor requires another unit.
      let credit = Assets::withdraw(
        class,
        issuer,
        1,
        Precision::Exact,
        Preservation::Expendable,
        Fortitude::Polite,
      )
      .unwrap();
      assert_eq!(credit.peek(), 1);
      assert_eq!(Assets::total_issuance(class), full);
      assert_eq!(mint(!signed_first, 1), Err(Exhausted));
      assert!(Assets::resolve_credit_with(&recipient, credit, || Ok(())).is_ok());
      assert_eq!(Assets::balance(class, issuer), 0);
      assert_eq!(Assets::balance(class, &recipient), 1);
      assert_eq!(Assets::total_issuance(class), full);
      assert_eq!(right(), Some(SplitRight::Reserved));
    });
  }
}

// Isolate issuer authority from the three adapter guards. Only the issuer
// changes on the prepared branch, after the opening reservation exists.
fn check_reserved_issuer(
  preset: &str,
  genesis: &Storage,
  link: H256,
  stamped: &[u8],
  intake: impl Fn(&mut ParentChain<'_>, Option<H256>),
) {
  use crate::configs::{
    close_binding::parent_batch::{FilterSplitMint, SplitRight, right},
    reserve_parent_split, with_split_cover,
  };
  use polkadot_sdk::{
    frame_support::traits::fungibles::Mutate, pallet_assets, sp_keyring::Sr25519Keyring,
  };
  let signer = Sr25519Keyring::Alice.pair();
  let alice = crate::AccountId::from(signer.public());
  let opening = u128::MAX - PRINCIPAL - SPLIT_FEE - 1;
  for (delegate, amount, filter) in [
    (false, 2, false),
    (true, 1, false),
    (true, 2, false),
    (false, 1, true),
    (false, 2, true),
    (true, 1, true),
    (true, 2, true),
  ] {
    FilterSplitMint::set(filter);
    let (storage, class) = externalities_with_bound_code(genesis.clone()).execute_with(|| {
      let class = assert_preset_assets(preset);
      assert_ok!(Assets::mint_into(
        class,
        &crate::AccountId::new([76; 32]),
        opening
      ));
      assert_ok!(reserve_parent_split());
      if delegate {
        let asset = pallet_assets::Asset::<Runtime>::get(class).unwrap();
        assert_ok!(Assets::force_asset_status(
          RuntimeOrigin::root(),
          class,
          asset.owner.into(),
          alice.clone().into(),
          asset.admin.into(),
          asset.freezer.into(),
          asset.min_balance,
          asset.is_sufficient,
          false,
        ));
      }
      (current_top_storage(), class)
    });
    if delegate && amount == 2 && !filter {
      check_shared_mint_limit(&storage, class, &alice);
    }
    let mut chain = ParentChain::new(preset, storage, &[]);
    // The filter sees the call before pallet issuer authorization.
    let filtered = filter && amount > 1;
    let issued = if delegate && !filtered { amount } else { 0 };
    let expected = if filtered {
      Err(polkadot_sdk::frame_system::Error::<Runtime>::CallFiltered.into())
    } else if delegate {
      Ok(())
    } else {
      Err(pallet_assets::Error::<Runtime>::NoPermission.into())
    };
    let call = RuntimeCall::Assets(pallet_assets::Call::mint {
      id: class,
      beneficiary: alice.clone().into(),
      amount,
    });
    with_split_cover(|| {
      chain.advance_signed(&signer, None, 0, call, expected, |_| {
        assert_eq!(right(), Some(SplitRight::Reserved));
        assert_eq!(Assets::balance(class, &alice), issued);
        assert_eq!(Assets::total_issuance(class), opening + issued);
      });
      if filtered && delegate {
        // Dispatch refusal leaves the raw ledger entry points unchanged.
        externalities_with_bound_code(chain.storage.clone()).execute_with(|| {
          assert_ok!(Assets::mint(
            RuntimeOrigin::signed(alice.clone()),
            class,
            alice.clone().into(),
            amount,
          ));
          assert_eq!(Assets::total_issuance(class), opening + amount);
          assert_eq!(right(), Some(SplitRight::Reserved));
        });
      }
      if !delegate && !filter {
        // Fork the state after NoPermission. No change of issuer, and no
        // synthetic trait mutation carried into the authored settlement.
        externalities_with_bound_code(chain.storage.clone()).execute_with(|| {
          use crate::configs::actor_config::TmctolAssetOps;
          use pallet_deos_actors::{AssetOps, TaskFailure};
          use polkadot_sdk::{sp_io::storage, sp_runtime::DispatchError::Exhausted};
          use primitives::AssetKind;
          let root = || storage::root(crate::VERSION.state_version());
          let before = root();
          let issuer = || pallet_assets::Asset::<Runtime>::get(class).unwrap().issuer;
          let preset_issuer = issuer();
          assert_ne!(preset_issuer, alice);
          assert_eq!(
            TmctolAssetOps::mint(&alice, AssetKind::Foreign(class), amount),
            Err(TaskFailure::permanent(Exhausted))
          );
          assert_eq!(root(), before);
          assert_eq!(Assets::mint_into(class, &alice, amount), Ok(amount));
          assert_eq!(issuer(), preset_issuer);
          assert_eq!(right(), Some(SplitRight::Reserved));
          assert_eq!(Assets::balance(class, &alice), amount);
          assert_eq!(
            u128::MAX - Assets::total_issuance(class),
            PRINCIPAL + SPLIT_FEE - 1
          );
        });
      }
      intake(&mut chain, Some(link));
      let paid = issued <= 1;
      for n in 3..=4 {
        chain.advance(&signer, "signed issuer after reservation", [], |_, _| {
          assert_eq!(Assets::balance(class, &alice), issued);
          assert_fixed_state(stamped, Some(link), opening + issued, paid);
          assert_parent_receipt(
            (paid && n == 3).then_some(link),
            preset,
            u128::MAX - opening - issued,
            n,
          );
        });
      }
    });
  }
  FilterSplitMint::reset();
}

#[test]
fn exact_split_preallocation_protects_room_before_and_after_matching_use() {
  use crate::configs::{
    ActorAwareAssetTransactor,
    actor_config::TmctolAssetOps,
    close_binding::parent_batch::{
      ProtectActorSplit, ProtectRouterSplit, ProtectXcmSplit, SplitRight, right,
    },
    reserve_parent_split, with_split_cover,
  };
  use pallet_deos_actors::{AssetOps, TaskFailure};
  use polkadot_sdk::{
    frame_support::traits::fungibles::Mutate,
    sp_io::storage,
    sp_keyring::Sr25519Keyring,
    sp_runtime::DispatchError::{Corruption, Exhausted},
    staging_xcm::latest::{Error as XcmError, XcmContext},
    staging_xcm_executor::traits::TransactAsset,
  };
  use primitives::{AssetKind, ecosystem::params::PRECISION};

  let signer = Sr25519Keyring::Alice.pair();
  let alice = crate::AccountId::from(signer.public());
  let holder = crate::AccountId::new([76; 32]);
  let split = fixed_split();
  let link = MessageQueueChain::default().extend_downward(&split).head();
  let stamped = [link.as_bytes(), split.msg.as_slice()].concat();
  let required = PRINCIPAL + SPLIT_FEE;
  let root = || storage::root(crate::VERSION.state_version());
  with_stamps(|| {
    SplitPolicy::set(SplitAdmission::Preallocated);
    ProtectActorSplit::set(true);
    ProtectRouterSplit::set(true);
    ProtectXcmSplit::set(true);
    for preset in crate::genesis_config_presets::preset_names() {
      let genesis = preset_genesis_storage(&[], &preset);
      let intake = |chain: &mut ParentChain<'_>, grant: Option<H256>| {
        let data = inherent_with_entries(
          &chain.parent,
          2,
          &mut chain.dmq,
          [split.clone()],
          vec![(storage_prefix(b"Dmp", b"SplitUse").to_vec(), grant.encode())],
        );
        let authored = chain.author_with_data(&signer, data);
        chain.accept(authored, "preallocation trial", |_| {
          assert_pending(0, &[&stamped]);
        });
      };
      check_reserved_issuer(&preset, &genesis, link, &stamped, intake);
      // A matching proof alone cannot create a missing opening allocation.
      with_split_cover(|| {
        let mut empty = ParentChain::new(&preset, genesis.clone(), &[]);
        empty.advance(&signer, "no opening allocation", [], |_, _| {
          assert_eq!(reserve_parent_split(), Err(Corruption));
        });
        intake(&mut empty, Some(link));
        externalities_with_bound_code(empty.storage).execute_with(|| assert_eq!(right(), None));
      });
      for short in [false, true] {
        externalities_with_bound_code(genesis.clone()).execute_with(|| {
          let class = assert_preset_assets(&preset);
          let opening = u128::MAX - required + u128::from(short);
          assert_eq!(Assets::mint_into(class, &holder, opening), Ok(opening));
          let before = root();
          if short {
            assert_eq!(reserve_parent_split(), Err(Exhausted));
            assert_eq!(right(), None);
            assert_eq!(root(), before);
          } else {
            assert_ok!(reserve_parent_split());
            assert_eq!(right(), Some(SplitRight::Reserved));
            let reserved = root();
            assert_eq!(reserve_parent_split(), Err(Corruption));
            assert_eq!(root(), reserved);
          }
        });
      }
      let (storage, class, call, output) =
        externalities_with_bound_code(genesis).execute_with(|| {
          let class = assert_preset_assets(&preset);
          let call = parent_swap(class, true, alice.clone(), 1);
          let output = PRECISION - crate::DeosRouter::calculate_router_fee(PRECISION);
          let opening = u128::MAX - required - output - 1;
          assert_eq!(Assets::mint_into(class, &holder, opening), Ok(opening));
          assert_ok!(reserve_parent_split());
          (current_top_storage(), class, call, output)
        });
      // Probe on copies: one spare unit must remain usable, never two.
      let probe = |storage: Storage, expected| {
        externalities_with_bound_code(storage).execute_with(|| {
          assert_eq!(right(), Some(expected));
          assert_eq!(Assets::total_issuance(class), u128::MAX - required - 1);
          let before = root();
          let context = XcmContext::with_message_id(link.into());
          assert!(matches!(
            ActorAwareAssetTransactor::mint_asset(&(Location::parent(), 2u128).into(), &context),
            Err(XcmError::NotDepositable)
          ));
          assert_eq!(
            TmctolAssetOps::mint(&holder, AssetKind::Local(class), 2),
            Err(TaskFailure::permanent(Exhausted))
          );
          assert_eq!(root(), before);
          assert_ok!(TmctolAssetOps::mint(&holder, AssetKind::Foreign(class), 1));
          assert_eq!(Assets::total_issuance(class), u128::MAX - required);
        });
      };
      let mut base = ParentChain::new(&preset, storage, &[]);
      with_split_cover(|| {
        base.advance_signed(&signer, None, 0, call, Ok(()), |_| {
          assert_signed_distribution(class, &alice, output, false, false);
          assert_pending(0, &[]);
        });
        probe(base.storage.clone(), SplitRight::Reserved);
        for grant in [None, Some(H256::zero()), Some(link)] {
          let mut chain = ParentChain {
            storage: base.storage.clone(),
            parent: base.parent.clone(),
            dmq: base.dmq.clone(),
            ..base
          };
          intake(&mut chain, grant);
          let matched = grant == Some(link);
          probe(
            chain.storage.clone(),
            if matched {
              SplitRight::Ready(link)
            } else {
              SplitRight::Reserved
            },
          );
          for n in 3..=4 {
            chain.advance(&signer, "preallocated settlement", [], |_, _| {
              if matched {
                assert_fixed_state(&stamped, Some(link), u128::MAX - required - 1, true);
              } else {
                assert_eq!(right(), Some(SplitRight::Reserved));
                assert_pending(0, &[&stamped]);
                assert_eq!(Assets::total_issuance(class), u128::MAX - required - 1);
              }
              assert_parent_receipt((matched && n == 3).then_some(link), &preset, 1, n);
            });
          }
        }
      });
    }
  });
}

#[test]
fn exact_split_ready_survives_one_unit_short_and_recovers_once() {
  check_split_capacity(false);
}

#[test]
fn exact_split_here_survives_competing_issue_after_handoff() {
  check_split_capacity(true);
}

// Both handoff fixtures start with one unit in the blocked recipient account.
fn assert_here_state(class: u32, link: H256, body: &[u8], before_payment: u128, paid: bool) {
  use crate::configs::close_binding::parent_batch::{SplitRight, right};
  let sink = <Runtime as pallet_deos_actors::Config>::FeeSink::get();
  let recipient = crate::AccountId::new([9; 32]);
  let count = u128::from(paid);
  assert_pending(0, &[]);
  assert_eq!(
    Assets::total_issuance(class),
    before_payment + count * (PRINCIPAL + SPLIT_FEE)
  );
  assert_eq!(Assets::balance(class, &recipient), 1 + count * PRINCIPAL);
  assert_eq!(Assets::balance(class, &sink), count * SPLIT_FEE);
  assert_parent_backing(class, 0);
  let wake = MessageQueue::footprint(AggregateMessageOrigin::Here);
  if paid {
    assert_eq!(right(), Some(SplitRight::Credited(link)));
    assert_eq!(crate::configs::retained_parent(), None);
    assert_eq!(wake, Default::default());
  } else {
    assert_eq!(right(), Some(SplitRight::Ready(link)));
    assert_eq!(
      crate::configs::retained_parent(),
      Some((link, class, body.to_vec()))
    );
    assert_eq!(wake.storage.count, 1);
  }
}

pub(super) fn check_router_rollback(authored: &AuthoredBlock, signer: &sr25519::Pair) {
  use polkadot_sdk::{sp_io::storage, sp_runtime::DispatchError};
  use primitives::{
    AssetKind,
    ecosystem::params::{PRECISION, TMC_USER_ALLOCATION},
  };
  externalities_with_bound_code(authored.pre_state.clone()).execute_with(|| {
    Executive::initialize_block(&authored.block.header);
    let (_, prefix) = authored.block.extrinsics.split_last().unwrap();
    for xt in prefix {
      assert_eq!(Executive::apply_extrinsic(xt.clone()), Ok(Ok(())));
    }
    let alice = crate::AccountId::from(signer.public());
    let split = fixed_split();
    let link = MessageQueueChain::default().extend_downward(&split).head();
    let class = AssetRegistry::location_to_asset(Location::parent()).unwrap();
    let supply = Assets::total_issuance(class);
    let here = crate::configs::retained_parent().is_some();
    if here {
      assert_here_state(class, link, &split.msg, supply, false);
    } else {
      let stamped = [link.as_bytes(), split.msg.as_slice()].concat();
      assert_fixed_state(&stamped, Some(link), supply, false);
    }
    let from = AssetKind::Foreign(0xF000_0001);
    let to = AssetKind::Foreign(class);
    let quote = crate::DeosRouter::quote_exact_input(alice.clone(), from, to, PRECISION).unwrap();
    let output = PRECISION - crate::DeosRouter::calculate_router_fee(PRECISION);
    assert_eq!(quote.amount_after_fee, output);
    assert_eq!(quote.amount_out, TMC_USER_ALLOCATION.mul_floor(output));
    assert!(quote.amount_out > 0 && quote.amount_out < output);
    assert_eq!(
      u128::MAX - Assets::total_issuance(class),
      PRINCIPAL + SPLIT_FEE + output - 1
    );
    let reject = |error| {
      let before = storage::root(crate::VERSION.state_version());
      assert_eq!(
        crate::DeosRouter::execute_swap_for(&alice, from, to, PRECISION, 1, &alice)
          .map_err(DispatchError::from),
        Err(error)
      );
      assert_eq!(storage::root(crate::VERSION.state_version()), before);
    };
    reject(DispatchError::Exhausted);

    // Corrupt only this disposable prefix, never the signed block.
    use crate::configs::close_binding::parent_batch::{SplitRight, USE_KEY};
    storage::clear(USE_KEY);
    reject(DispatchError::Corruption);
    // Only the retained record independently binds the expected link here.
    let mut faults = vec![[SplitRight::Ready(link).encode(), vec![0]].concat()];
    if here {
      faults.extend([
        SplitRight::Ready(H256::zero()).encode(),
        SplitRight::Credited(link).encode(),
      ]);
    }
    for invalid in faults {
      storage::set(USE_KEY, &invalid);
      reject(DispatchError::Corruption);
    }
  });
}

fn assert_signed_distribution(
  class: u32,
  alice: &crate::AccountId,
  issued: u128,
  processed: bool,
  refused: bool,
) {
  use crate::configs::{
    assets_config::AssetRegistryAccount, deos_router_config::LiquidityActorAccount,
  };
  use polkadot_sdk::{frame_system::Phase, pallet_assets};
  use primitives::ecosystem::params::{PRECISION, TMC_USER_ALLOCATION};
  let swapped = issued != 0;
  let phases: Vec<_> = System::events()
    .into_iter()
    .filter_map(|record| match &record.event {
      RuntimeEvent::MessageQueue(QueueEvent::Processed { .. })
      | RuntimeEvent::TokenMintingCurve(pallet_tmc::Event::ZapAllocationDistributed { .. }) => {
        Some(record.phase)
      }
      _ => None,
    })
    .collect();
  let mut expected = Vec::new();
  if processed {
    expected.push(Phase::Initialization);
  }
  if swapped {
    expected.push(Phase::ApplyExtrinsic(3));
  }
  assert_eq!(phases, expected);
  assert_eq!(
    pallet_assets::Asset::<Runtime>::get(class).unwrap().issuer,
    AssetRegistryAccount::get()
  );
  let user = TMC_USER_ALLOCATION.mul_floor(issued);
  assert_eq!(Assets::balance(class, alice), user);
  assert_eq!(
    Assets::balance(class, &LiquidityActorAccount::get()),
    issued - user
  );
  assert_eq!(
    Assets::balance(0xF000_0001, alice),
    (1u128 << 60) - PRECISION * u128::from(swapped)
  );
  if refused {
    assert!(
      !System::events()
        .iter()
        .any(|r| r.phase == Phase::ApplyExtrinsic(3)
          && matches!(
            r.event,
            RuntimeEvent::DeosRouter(_)
              | RuntimeEvent::Assets(_)
              | RuntimeEvent::TokenMintingCurve(_)
              | RuntimeEvent::Actors(_)
          ))
    );
  }
}

#[test]
fn exact_split_router_guard_does_not_reserve_against_system_mint() {
  check_system_mint_capacity(false);
}

#[test]
fn exact_split_shared_guard_admits_only_spare_system_mint() {
  check_system_mint_capacity(true);
}

fn check_system_mint_capacity(shared: bool) {
  use crate::configs::{
    actor_config::TmctolAssetOps,
    assets_config::AssetRegistryAccount,
    close_binding::parent_batch::{ProtectActorSplit, ProtectRouterSplit},
    with_split_cover, with_split_window,
  };
  use pallet_deos_actors::{AssetOps, TaskFailure};
  use polkadot_sdk::{
    frame_support::{traits::fungibles::Mutate, weights::Weight},
    pallet_assets,
    sp_keyring::Sr25519Keyring,
  };
  use polkadot_sdk::{sp_io::storage, sp_runtime::DispatchError};
  use primitives::AssetKind;

  let signer = Sr25519Keyring::Alice.pair();
  let split = fixed_split();
  let link = MessageQueueChain::default().extend_downward(&split).head();
  let stamped = [link.as_bytes(), split.msg.as_slice()].concat();
  let holder = crate::AccountId::new([76; 32]);
  let registry = AssetRegistryAccount::get();
  with_stamps(|| {
    ProtectRouterSplit::set(true);
    ProtectActorSplit::set(shared);
    for preset in crate::genesis_config_presets::preset_names() {
      // The Actor-only control uses the same fixed right as the signed Router.
      for (configured, spare) in [(false, 0u128), (true, 1), (true, 0)] {
        let opening = u128::MAX - PRINCIPAL - SPLIT_FEE - spare;
        let genesis = preset_genesis_storage(&[], &preset);
        let (storage, class, actor, account) =
          externalities_with_bound_code(genesis).execute_with(|| {
            let class = assert_preset_assets(&preset);
            let (actor, account) = prepare_system_mint(class, configured);
            assert_eq!(Assets::mint_into(class, &holder, opening), Ok(opening));
            (current_top_storage(), class, actor, account)
          });
        let mut chain = fixed_intake(ParentChain::new(&preset, storage, &[]), &split, Some(link));
        let refused = shared && configured && spare == 0;
        externalities_with_bound_code(chain.storage.clone()).execute_with(|| {
          // Probe only the adapter on a disposable copy. The authored attempt below
          // can commit cycle control and fees even when its Mint effect fails.
          if refused {
            let before = storage::root(crate::VERSION.state_version());
            for asset in [AssetKind::Foreign(class), AssetKind::Local(class)] {
              assert_eq!(
                TmctolAssetOps::mint(&account, asset, 1),
                Err(TaskFailure::permanent(DispatchError::Exhausted))
              );
              assert_eq!(storage::root(crate::VERSION.state_version()), before);
            }
          }
          assert_eq!(Actors::pending_signal(actor), configured);
          assert_eq!(Assets::balance(class, &account), 0);
          assert_fixed_state(&stamped, Some(link), opening, false);
        });
        let issued = u128::from(configured && !refused);
        for n in 3..=5 {
          let advance = || {
            chain.advance(&signer, "System Mint with Router guard", [], |block, _| {
              assert_eq!(*block.header.number(), n);
              assert!(ProtectRouterSplit::get());
              let details = pallet_assets::Asset::<Runtime>::get(class).unwrap();
              assert_eq!(details.owner, registry);
              assert_eq!(details.issuer, registry);
              assert_eq!(ProtectActorSplit::get(), shared);
              let attempted = configured && n == 3;
              assert_mint_outcome(actor, class, attempted, refused);
              assert_eq!(Assets::balance(class, &holder), opening);
              assert_eq!(Assets::balance(class, &account), issued);
              let paid = n >= 4 && issued <= spare;
              assert_fixed_state(&stamped, Some(link), opening + issued, paid);
              assert_eq!(
                receipts(),
                (paid && n == 4)
                  .then_some((AggregateMessageOrigin::Parent, link, true))
                  .as_slice()
              );
            });
          };
          if n == 3 {
            // Keep Ready on Parent until the independent writer has run.
            with_split_window(SPLIT_FEE + 1, Weight::zero(), advance);
          } else {
            with_split_cover(advance);
          }
        }
      }
    }
  });
}

#[test]
fn exact_split_signed_owner_can_add_a_system_mint_after_intake() {
  check_signed_writer_change(WriterTarget::Active);
}

#[test]
fn exact_split_signed_activation_requires_control_of_a_dormant_system_actor() {
  check_signed_writer_change(WriterTarget::PresetDormant);
  check_signed_writer_change(WriterTarget::DelegatedDormant);
}

#[derive(Clone, Copy)]
enum WriterTarget {
  Active,
  PresetDormant,
  DelegatedDormant,
}

fn check_signed_writer_change(target: WriterTarget) {
  use crate::configs::{
    assets_config::AssetRegistryAccount, close_binding::parent_batch::ProtectActorSplit,
    with_split_cover, with_split_window,
  };
  use polkadot_sdk::sp_runtime::traits::AccountIdConversion;
  use polkadot_sdk::{
    frame_support::{traits::fungibles::Mutate, weights::Weight},
    pallet_assets,
    sp_keyring::Sr25519Keyring,
  };
  let preset_target = matches!(target, WriterTarget::PresetDormant);
  let owner: crate::AccountId = if preset_target {
    crate::configs::actor_config::ActorsPalletId::get().into_account_truncating()
  } else {
    Sr25519Keyring::Alice.to_account_id()
  };
  let holder = crate::AccountId::new([76; 32]);
  let split = fixed_split();
  let link = MessageQueueChain::default().extend_downward(&split).head();
  let stamped = [link.as_bytes(), split.msg.as_slice()].concat();
  let opening = u128::MAX - PRINCIPAL - SPLIT_FEE;
  with_stamps(|| {
    for preset in crate::genesis_config_presets::preset_names() {
      let genesis = preset_genesis_storage(&[], &preset);
      // Keep the preset identity intact or delegate an additional Actor without Mint.
      let (storage, class, actor, initial) =
        externalities_with_bound_code(genesis).execute_with(|| {
          let class = assert_preset_assets(&preset);
          let initial = matches!(target, WriterTarget::Active).then(|| {
            let mut contract = system_mint_contract(class);
            contract.steps = Default::default();
            contract.trigger = Trigger::at_time(1000);
            contract
          });
          let actor = if preset_target {
            primitives::ecosystem::actor_ids::TOL_BUCKET_B_ACTORS_ID
          } else {
            let actor = Actors::next_actor_id();
            assert_ok!(Actors::create_system_actor(
              RuntimeOrigin::root(),
              owner.clone(),
              Mutability::Mutable,
              initial.clone(),
            ));
            actor
          };
          assert_eq!(Assets::mint_into(class, &holder, opening), Ok(opening));
          (current_top_storage(), class, actor, initial)
        });
      let account = Actors::sovereign_account_id_system(actor);
      let intake = fixed_intake(ParentChain::new(&preset, storage, &[]), &split, Some(link));
      externalities_with_bound_code(intake.storage.clone()).execute_with(|| {
        let identity = Actors::actor_identity(actor).unwrap();
        assert_eq!(identity.owner, owner);
        assert_eq!(identity.sovereign_account, account);
        assert_eq!(identity.actor_class.actor_type(), ActorType::System);
        assert_eq!(identity.mutability, Mutability::Mutable);
        assert_eq!(Actors::actor_contract(actor), initial);
        assert_eq!(Actors::actor_hot(actor).is_some(), initial.is_some());
        assert!(!Actors::pending_signal(actor));
        assert_fixed_state(&stamped, Some(link), opening, false);
        if preset_target {
          // On this disposable copy only, distinguish authority from an invalid Contract.
          assert_ok!(Actors::activate_actor(
            RuntimeOrigin::root(),
            actor,
            system_mint_contract(class),
          ));
          assert!(Actors::actor_hot(actor).is_some());
        }
      });
      let cases: &[_] = if preset_target {
        &[(Sr25519Keyring::Alice, false)]
      } else {
        &[
          (Sr25519Keyring::Alice, false),
          (Sr25519Keyring::Bob, false),
          (Sr25519Keyring::Alice, true),
        ]
      };
      for &(key, guarded) in cases {
        let signer = key.pair();
        let allowed = !preset_target && key == Sr25519Keyring::Alice;
        assert_eq!(key.to_account_id() == owner, allowed);
        let mut chain = ParentChain {
          storage: intake.storage.clone(),
          parent: intake.parent.clone(),
          dmq: intake.dmq.clone(),
          ..intake
        };
        ProtectActorSplit::set(guarded);
        let contract = system_mint_contract(class);
        let call = RuntimeCall::Actors(if initial.is_some() {
          pallet_deos_actors::Call::update_contract {
            actor_id: actor,
            contract: contract.clone(),
          }
        } else {
          pallet_deos_actors::Call::activate_actor {
            actor_id: actor,
            contract: contract.clone(),
          }
        });
        let result = if allowed {
          Ok(())
        } else {
          Err(pallet_deos_actors::Error::<Runtime>::NotOwner.into())
        };
        let check = |n| {
          assert_eq!(Actors::actor_identity(actor).unwrap().owner, owner);
          let expected = if allowed {
            Some(&contract)
          } else {
            initial.as_ref()
          };
          assert_eq!(Actors::actor_contract(actor).as_ref(), expected);
          assert_eq!(Actors::actor_hot(actor).is_some(), expected.is_some());
          assert_eq!(
            pallet_assets::Asset::<Runtime>::get(class).unwrap().issuer,
            AssetRegistryAccount::get()
          );
          assert_eq!(Actors::pending_signal(actor), allowed && n == 4);
          assert_mint_outcome(actor, class, allowed && n == 5, guarded);
          let issued = u128::from(allowed && !guarded && n >= 5);
          assert_eq!(Assets::balance(class, &account), issued);
          assert_eq!(Assets::balance(class, &holder), opening);
          let paid = n >= 6 && issued == 0;
          assert_fixed_state(&stamped, Some(link), opening + issued, paid);
          assert_parent_receipt((paid && n == 6).then_some(link), &preset, 0, n);
        };
        // Withhold cover until the newly authored Step has had its turn.
        with_split_window(SPLIT_FEE + 1, Weight::zero(), || {
          chain.advance_signed(&signer, None, 0, call, result, check);
        });
        for n in 4..=7 {
          let advance = || {
            chain.advance(&signer, "signed writer change", [], |block, _| {
              check(*block.header.number())
            })
          };
          if n < 6 {
            with_split_window(SPLIT_FEE + 1, Weight::zero(), advance);
          } else {
            with_split_cover(advance);
          }
        }
      }
    }
  });
}

fn assert_mint_outcome(actor: ActorId, class: u32, attempted: bool, refused: bool) {
  use pallet_deos_actors::RetryClass;
  use polkadot_sdk::sp_runtime::DispatchError;
  use primitives::AssetKind;
  let mut mints = 0;
  let mut failures = 0;
  let mut summaries = 0;
  for record in System::events() {
    match record.event {
      RuntimeEvent::Actors(Event::MintExecuted {
        actor_id,
        cycle_nonce,
        step_index,
        asset,
        amount,
      }) if actor_id == actor => {
        assert_eq!(
          (cycle_nonce, step_index, asset, amount),
          (1, 0, AssetKind::Foreign(class), 1)
        );
        mints += 1;
      }
      RuntimeEvent::Actors(Event::StepFailed {
        actor_id,
        cycle_nonce,
        step_index,
        retry_class,
        error,
      }) if actor_id == actor => {
        assert_eq!((cycle_nonce, step_index), (1, 0));
        assert_eq!(
          (retry_class, error),
          (RetryClass::Permanent, DispatchError::Exhausted)
        );
        failures += 1;
      }
      RuntimeEvent::Actors(Event::CycleSummary {
        actor_id,
        cycle_nonce,
        result,
        outcomes,
      }) if actor_id == actor => {
        assert_eq!(cycle_nonce, 1);
        assert_eq!(
          result,
          if refused {
            CycleResult::Failed
          } else {
            CycleResult::Completed
          }
        );
        assert_eq!(outcomes.failed_steps, u32::from(refused));
        assert_eq!(outcomes.committed_effectful_tasks, u32::from(!refused));
        summaries += 1;
      }
      RuntimeEvent::Actors(Event::CycleSuspended { actor_id, .. }) if actor_id == actor => {
        panic!("AbortCycle cannot suspend")
      }
      _ => (),
    }
  }
  assert_eq!(
    (mints, failures, summaries),
    (
      u32::from(attempted && !refused),
      u32::from(attempted && refused),
      u32::from(attempted)
    )
  );
}

#[test]
fn exact_split_joint_router_and_system_mint_share_current_room() {
  use crate::configs::{
    close_binding::parent_batch::{ProtectActorSplit, ProtectRouterSplit},
    with_split_cover, with_split_window,
  };
  use polkadot_sdk::{
    frame_support::{traits::fungibles::Mutate, weights::Weight},
    frame_system::Phase,
    sp_keyring::Sr25519Keyring,
  };
  use primitives::ecosystem::params::PRECISION;

  let signer = Sr25519Keyring::Alice.pair();
  let alice = crate::AccountId::from(signer.public());
  let split = fixed_split();
  let link = MessageQueueChain::default().extend_downward(&split).head();
  let stamped = [link.as_bytes(), split.msg.as_slice()].concat();
  let holder = crate::AccountId::new([76; 32]);
  with_stamps(|| {
    ProtectActorSplit::set(true);
    for preset in crate::genesis_config_presets::preset_names() {
      for spare in [1u128, 0] {
        let genesis = preset_genesis_storage(&[], &preset);
        let (storage, class, actor, account, call, output, opening) =
          externalities_with_bound_code(genesis).execute_with(|| {
            let class = assert_preset_assets(&preset);
            let (actor, account) = prepare_system_mint(class, true);
            let call = parent_swap(class, true, alice.clone(), 3);
            let output = PRECISION - crate::DeosRouter::calculate_router_fee(PRECISION);
            assert!(output > 1);
            let opening = u128::MAX - PRINCIPAL - SPLIT_FEE - output - spare;
            assert_eq!(Assets::mint_into(class, &holder, opening), Ok(opening));
            (
              current_top_storage(),
              class,
              actor,
              account,
              call,
              output,
              opening,
            )
          });
        let intake = fixed_intake(ParentChain::new(&preset, storage, &[]), &split, Some(link));
        externalities_with_bound_code(intake.storage.clone()).execute_with(|| {
          assert!(Actors::pending_signal(actor));
          assert_eq!(Assets::balance(class, &account), 0);
          assert_fixed_state(&stamped, Some(link), opening, false);
        });
        // At the tighter boundary disable only the second writer's check on a sibling fork.
        for shared in [true, false] {
          if !shared && spare == 1 {
            continue;
          }
          ProtectRouterSplit::set(shared);
          let mut chain = ParentChain {
            storage: intake.storage.clone(),
            parent: intake.parent.clone(),
            dmq: intake.dmq.clone(),
            ..intake
          };
          let refused = shared && spare == 0;
          let distributed = if refused { 0 } else { output };
          let check = |n| {
            let paid = n >= 4 && shared;
            assert_eq!(Assets::balance(class, &holder), opening);
            assert_eq!(Assets::balance(class, &account), 1);
            assert_mint_outcome(actor, class, n == 3, false);
            assert_fixed_state(&stamped, Some(link), opening + 1 + distributed, paid);
            assert_eq!(
              receipts(),
              (paid && n == 4)
                .then_some((AggregateMessageOrigin::Parent, link, true))
                .as_slice()
            );
          };
          with_split_window(SPLIT_FEE + 1, Weight::zero(), || {
            let result = if refused {
              Err(polkadot_sdk::sp_runtime::DispatchError::Exhausted)
            } else {
              Ok(())
            };
            chain.advance_signed(&signer, None, 0, call.clone(), result, |n| {
              assert_eq!(n, 3);
              assert_signed_distribution(class, &alice, distributed, false, refused);
              let order: Vec<_> = System::events()
                .into_iter()
                .filter_map(|record| match record.event {
                  RuntimeEvent::DeosRouter(pallet_deos_router::Event::SwapExecuted {
                    who, ..
                  }) if who == alice => Some(("swap", record.phase)),
                  RuntimeEvent::System(polkadot_sdk::frame_system::Event::ExtrinsicFailed {
                    ..
                  }) => Some(("refusal", record.phase)),
                  RuntimeEvent::Actors(Event::MintExecuted { actor_id, .. })
                    if actor_id == actor =>
                  {
                    Some(("mint", record.phase))
                  }
                  _ => None,
                })
                .collect();
              assert_eq!(
                order,
                [
                  ("mint", Phase::ApplyExtrinsic(2)),
                  (
                    if refused { "refusal" } else { "swap" },
                    Phase::ApplyExtrinsic(3)
                  )
                ]
              );
              check(n);
            });
          });
          with_split_cover(|| {
            for n in 4..=5 {
              chain.advance(&signer, "Parent after joint issuance", [], |block, _| {
                assert_eq!(*block.header.number(), n);
                check(n);
              });
            }
          });
        }
      }
    }
  });
}

#[test]
fn exact_split_curve_authority_and_distribution_admission_after_intake() {
  use crate::configs::{
    close_binding::parent_batch::ProtectRouterSplit,
    deos_router_config::{LiquidityActorAccount, TmcPalletAdapter},
    with_split_cover, with_split_window,
  };
  use pallet_deos_router::TmcInterface;
  use polkadot_sdk::{
    frame_support::{
      storage::{TransactionOutcome, with_transaction},
      traits::{ServiceQueues, fungibles::Mutate},
      weights::Weight,
    },
    sp_io::storage,
    sp_keyring::Sr25519Keyring,
    sp_runtime::{DispatchError, traits::Dispatchable},
  };
  use primitives::{
    AssetKind,
    ecosystem::params::{PRECISION, TMC_USER_ALLOCATION},
  };
  let signer = Sr25519Keyring::Alice.pair();
  let alice = crate::AccountId::from(signer.public());
  let split = fixed_split();
  let link = MessageQueueChain::default().extend_downward(&split).head();
  let stamped = [link.as_bytes(), split.msg.as_slice()].concat();
  let opening = u128::MAX - PRINCIPAL - SPLIT_FEE - PRECISION + 1;
  let demo = 0xF000_0001;
  let collateral = AssetKind::Foreign(demo);
  with_stamps(|| {
    ProtectRouterSplit::set(true);
    for preset in crate::genesis_config_presets::preset_names() {
      let genesis = preset_genesis_storage(&[], &preset);
      let (storage, class) = externalities_with_bound_code(genesis).execute_with(|| {
        let class = assert_preset_assets(&preset);
        let holder = crate::AccountId::new([76; 32]);
        assert_eq!(Assets::mint_into(class, &holder, opening), Ok(opening));
        (current_top_storage(), class)
      });
      let mut chain = fixed_intake(ParentChain::new(&preset, storage, &[]), &split, Some(link));
      let aliases = [AssetKind::Foreign(class), AssetKind::Local(class)];
      for (nonce, token) in (0u32..).zip(aliases) {
        let call = RuntimeCall::TokenMintingCurve(pallet_tmc::Call::create_curve {
          token_asset: token,
          foreign_asset: collateral,
          initial_price: PRECISION,
          slope: 0,
        });
        // Root and the raw Rust caller exist only on a disposable sibling of signed history.
        externalities_with_bound_code(chain.storage.clone()).execute_with(|| {
          let root = storage::root(crate::VERSION.state_version());
          let created = call
            .clone()
            .dispatch(RuntimeOrigin::root())
            .map_err(|e| e.error);
          if token == AssetKind::Local(class) {
            assert_eq!(
              created,
              Err(pallet_tmc::Error::<Runtime>::InvalidParameters.into())
            );
            assert_eq!(storage::root(crate::VERSION.state_version()), root);
            return;
          }
          assert_ok!(created);
          let curve = crate::TokenMintingCurve::get_curve(token).unwrap();
          assert_eq!(curve.initial_issuance, opening);
          let before = storage::root(crate::VERSION.state_version());
          assert_eq!(
            TmcPalletAdapter::<Runtime>::mint_with_distribution(
              &alice, &alice, token, collateral, PRECISION,
            )
            .map_err(pallet_deos_router::AdapterFailure::into_dispatch_error),
            Err(DispatchError::Exhausted)
          );
          assert_eq!(storage::root(crate::VERSION.state_version()), before);
          let service = || {
            with_split_cover(|| {
              MessageQueue::service_queues(crate::configs::MessageQueueServiceWeight::get());
            });
          };
          with_transaction(|| {
            assert_eq!(
              crate::TokenMintingCurve::mint_with_distribution(
                &alice, &alice, token, collateral, PRECISION,
              ),
              Ok(PRECISION)
            );
            let user = TMC_USER_ALLOCATION.mul_floor(PRECISION);
            let sink = LiquidityActorAccount::get();
            assert_eq!(Assets::balance(class, &alice), user);
            assert_eq!(Assets::balance(class, &sink), PRECISION - user);
            assert_eq!(Assets::balance(demo, &sink), PRECISION);
            assert_eq!(Assets::balance(demo, &alice), (1u128 << 60) - PRECISION);
            assert_eq!(Assets::total_issuance(demo), 1u128 << 60);
            service();
            assert_fixed_state(&stamped, Some(link), opening + PRECISION, false);
            assert!(receipts().is_empty());
            TransactionOutcome::Rollback(Ok::<_, DispatchError>(()))
          })
          .unwrap();
          assert_eq!(storage::root(crate::VERSION.state_version()), before);
          service();
          assert_fixed_state(&stamped, Some(link), opening, true);
          assert_eq!(receipts(), [(AggregateMessageOrigin::Parent, link, true)]);
        });
        with_split_window(SPLIT_FEE + 1, Weight::zero(), || {
          chain.advance_signed(
            &signer,
            None,
            nonce,
            call,
            Err(DispatchError::BadOrigin),
            |_| {
              assert!(
                aliases
                  .iter()
                  .all(|asset| !crate::TokenMintingCurve::has_curve(*asset))
              );
              assert_fixed_state(&stamped, Some(link), opening, false);
              assert!(receipts().is_empty());
            },
          );
        });
      }
      with_split_cover(|| {
        for n in 5..=6 {
          chain.advance(
            &signer,
            "Parent after refused curve creation",
            [],
            |block, _| {
              assert_eq!(*block.header.number(), n);
              assert_fixed_state(&stamped, Some(link), opening, true);
              assert_parent_receipt((n == 5).then_some(link), &preset, PRECISION - 1, n);
            },
          );
        }
      });
    }
  });
}

#[test]
fn exact_split_router_counts_ready_parent_once_and_not_again_after_credit() {
  use crate::configs::{
    close_binding::parent_batch::ProtectRouterSplit, with_split_cover, with_split_window,
  };
  use polkadot_sdk::{
    frame_support::{traits::fungibles::Mutate, weights::Weight},
    sp_keyring::Sr25519Keyring,
    sp_runtime::DispatchError,
  };
  use primitives::ecosystem::params::PRECISION;

  let signer = Sr25519Keyring::Alice.pair();
  let alice = crate::AccountId::from(signer.public());
  let split = fixed_split();
  let link = MessageQueueChain::default().extend_downward(&split).head();
  let stamped = [link.as_bytes(), split.msg.as_slice()].concat();
  let holder = crate::AccountId::new([76; 32]);
  with_stamps(|| {
    ProtectRouterSplit::set(true);
    for preset in crate::genesis_config_presets::preset_names() {
      for short in [false, true] {
        let genesis = preset_genesis_storage(&[], &preset);
        let (storage, class, call, output, opening) = externalities_with_bound_code(genesis)
          .execute_with(|| {
            let class = assert_preset_assets(&preset);
            let call = parent_swap(class, true, alice.clone(), 3);
            let output = PRECISION - crate::DeosRouter::calculate_router_fee(PRECISION);
            let opening = u128::MAX - PRINCIPAL - SPLIT_FEE - output + u128::from(short);
            assert_eq!(Assets::mint_into(class, &holder, opening), Ok(opening));
            (current_top_storage(), class, call, output, opening)
          });
        let intake = fixed_intake(ParentChain::new(&preset, storage, &[]), &split, Some(link));
        let issued = if short { 0 } else { output };

        for early in [false, true] {
          let mut chain = ParentChain {
            storage: intake.storage.clone(),
            parent: intake.parent.clone(),
            dmq: intake.dmq.clone(),
            ..intake
          };
          let check = |paid, receipt: bool| {
            assert_eq!(Assets::balance(class, &holder), opening);
            assert_fixed_state(&stamped, Some(link), opening + issued, paid);
            assert_eq!(
              receipts(),
              receipt
                .then_some((AggregateMessageOrigin::Parent, link, true))
                .as_slice()
            );
          };
          let swap = || {
            let result = match (short, early) {
              (false, _) => Ok(()),
              (true, false) => Err(DispatchError::Exhausted),
              // After credit only the physical supply ceiling remains.
              (true, true) => Err(polkadot_sdk::sp_runtime::ArithmeticError::Overflow.into()),
            };
            chain.advance_signed(&signer, None, 0, call.clone(), result, |n| {
              assert_eq!(n, 3);
              check(early, early);
              assert_signed_distribution(class, &alice, issued, early, short);
            });
          };
          if early {
            with_split_cover(swap);
          } else {
            with_split_window(SPLIT_FEE + 1, Weight::zero(), swap);
          }
          with_split_cover(|| {
            for n in 4..=5 {
              chain.advance(&signer, "Parent after signed swap", [], |block, _| {
                assert_eq!(*block.header.number(), n);
                check(true, !early && n == 4);
                assert_eq!(
                  u128::MAX - Assets::total_issuance(class),
                  if short { output - 1 } else { 0 }
                );
              });
            }
          });
        }
      }
    }
  });
}

#[test]
fn exact_split_here_competes_with_signed_router_after_handoff() {
  use crate::configs::{assets_config::AssetRegistryAccount, with_split_cover};
  use polkadot_sdk::{
    frame_support::{assert_ok, traits::fungibles::Mutate},
    sp_keyring::Sr25519Keyring,
  };
  use primitives::ecosystem::params::PRECISION;

  let signer = Sr25519Keyring::Alice.pair();
  let alice = crate::AccountId::from(signer.public());
  let split = fixed_split();
  let link = MessageQueueChain::default().extend_downward(&split).head();
  let recipient = crate::AccountId::new([9; 32]);
  let holder = crate::AccountId::new([76; 32]);
  let admin = || RuntimeOrigin::signed(AssetRegistryAccount::get());
  let required = PRINCIPAL + SPLIT_FEE;
  use crate::configs::close_binding::parent_batch::ProtectRouterSplit;
  assert!(!ProtectRouterSplit::get());
  with_stamps(|| {
    for preset in crate::genesis_config_presets::preset_names() {
      for (configured, extra, guarded) in [
        (false, 1u128, true),
        (true, 0, true),
        (true, 1, true),
        (true, 1, false),
      ] {
        ProtectRouterSplit::set(guarded);
        let genesis = preset_genesis_storage(&[], &preset);
        let (storage, class, call, output, opening) = externalities_with_bound_code(genesis)
          .execute_with(|| {
            let class = assert_preset_assets(&preset);
            let call = parent_swap(class, configured, alice.clone(), 3);
            let output = PRECISION - crate::DeosRouter::calculate_router_fee(PRECISION);
            assert!(output > 1);
            // Prepared supply includes one unit for the blocked beneficiary.
            let opening = u128::MAX - required - output + extra;
            assert_eq!(
              Assets::mint_into(class, &holder, opening - 1),
              Ok(opening - 1)
            );
            assert_eq!(Assets::mint_into(class, &recipient, 1), Ok(1));
            assert_ok!(Assets::block(admin(), class, recipient.clone().into()));
            (current_top_storage(), class, call, output, opening)
          });
        let mut chain = fixed_intake(ParentChain::new(&preset, storage, &[]), &split, Some(link));
        let refused = configured && guarded && extra == 1;
        let swapped = configured && !refused;
        let issued = if swapped { output } else { 0 };
        let check = |paid: bool| {
          assert_eq!(Assets::balance(class, &holder), opening - 1);
          assert_here_state(class, link, &split.msg, opening + issued, paid);
        };
        with_split_cover(|| {
          let result = if refused {
            Err(polkadot_sdk::sp_runtime::DispatchError::Exhausted)
          } else if configured {
            Ok(())
          } else {
            Err(pallet_deos_router::Error::<Runtime>::NoRouteFound.into())
          };
          chain.advance_signed(&signer, None, 0, call, result, |n| {
            assert_eq!(n, 3);
            assert_eq!(receipts(), [(AggregateMessageOrigin::Parent, link, false)]);
            assert_signed_distribution(class, &alice, issued, true, refused);
            check(false);
          });
          let wake = polkadot_sdk::pallet_message_queue::Pages::<Runtime>::hashed_key_for(
            AggregateMessageOrigin::Here,
            0u32,
          );
          let original = chain.storage.top[&wake].clone();
          // Direct administrative thaw is a prepared boundary, not a signed recovery.
          chain.storage = externalities_with_bound_code(core::mem::take(&mut chain.storage))
            .execute_with(|| {
              assert_ok!(Assets::thaw(admin(), class, recipient.clone().into()));
              current_top_storage()
            });
          chain.parent = parent_header_for(chain.storage.clone(), &[], 3);
          let paid = !swapped || extra == 0;
          for n in 4..=5 {
            chain.advance(&signer, "Here after signed swap", [], |block, _| {
              assert_eq!(*block.header.number(), n);
              check(paid);
              assert_eq!(
                polkadot_sdk::sp_io::storage::get(&wake).as_deref(),
                (!paid).then_some(original.as_slice())
              );
              assert_eq!(
                receipts(),
                (paid && n == 4)
                  .then_some((AggregateMessageOrigin::Here, link, true))
                  .as_slice()
              );
            });
          }
        });
      }
    }
  });
}

#[test]
fn exact_split_independent_parent_executor_issues_outside_both_checks() {
  use crate::configs::{
    close_binding::parent_batch::{ProtectActorSplit, ProtectRouterSplit},
    with_split_cover, with_split_window,
  };
  use polkadot_sdk::{
    frame_support::{
      storage::{TransactionOutcome, with_transaction},
      traits::{ServiceQueues, fungibles::Mutate},
      weights::Weight,
    },
    sp_block_builder::runtime_decl_for_block_builder::BlockBuilder,
    sp_io::storage,
    sp_runtime::{DispatchError, transaction_validity::InvalidTransaction},
    staging_xcm::latest::{ExecuteXcm, Outcome},
  };
  type Executor = <Runtime as polkadot_sdk::pallet_xcm::Config>::XcmExecutor;
  let split = fixed_split();
  let link = MessageQueueChain::default().extend_downward(&split).head();
  let stamped = [link.as_bytes(), split.msg.as_slice()].concat();
  let holder = crate::AccountId::new([76; 32]);
  let other = crate::AccountId::new([77; 32]);
  let wire = VersionedXcm::V5(reserve_deposit(&other, 1)).encode();
  with_stamps(|| {
    ProtectRouterSplit::set(true);
    ProtectActorSplit::set(true);
    for preset in crate::genesis_config_presets::preset_names() {
      for spare in [0u128, 1] {
        let opening = u128::MAX - PRINCIPAL - SPLIT_FEE - spare;
        let genesis = preset_genesis_storage(&[], &preset);
        let (storage, class) = externalities_with_bound_code(genesis).execute_with(|| {
          let class = assert_preset_assets(&preset);
          // Only the opening stock is a direct ledger setup.
          assert_eq!(Assets::mint_into(class, &holder, opening), Ok(opening));
          (current_top_storage(), class)
        });
        let intake = fixed_intake(ParentChain::new(&preset, storage, &[]), &split, Some(link));
        let check_state = |issued: u128, paid: bool| {
          assert_eq!(Assets::balance(class, &holder), opening);
          assert_eq!(Assets::balance(class, &other), issued);
          assert_fixed_state(&stamped, Some(link), opening + issued, paid);
          assert_eq!(LastDmqMqcHead::<Runtime>::get().head(), link);
        };
        let check = |issued, paid: bool| {
          check_state(issued, paid);
          assert_parent_receipt(paid.then_some(link), &preset, spare, System::block_number());
        };

        // This ordinary reserve program is not an admitted stamped split.
        with_split_window(SPLIT_FEE + 1, Weight::zero(), || {
          externalities_with_bound_code(intake.storage.clone()).execute_with(|| {
            let data = inherent(
              &intake.parent,
              3,
              &mut intake.dmq.clone(),
              [wire.as_slice()],
            );
            assert_eq!(
              crate::apis::validate_context_inherent_geometry(&data),
              Err(pallet_deos_actors::BlockResourceError::ContextGeometryExceeded)
            );
            let supported = inherent(
              &intake.parent,
              3,
              &mut intake.dmq.clone(),
              [split.msg.as_slice()],
            );
            assert_eq!(
              crate::apis::validate_context_inherent_geometry(&supported),
              Ok(())
            );
            let xt = <Runtime as BlockBuilder<Block>>::inherent_extrinsics(data).remove(0);
            let RuntimeCall::ParachainSystem(Call::set_validation_data {
              inbound_messages_data,
              ..
            }) = &xt.function
            else {
              unreachable!()
            };
            let (full, hashes) = inbound_messages_data.downward_messages.messages();
            assert!(hashes.is_empty());
            assert_eq!(
              full,
              &[InboundDownwardMessage {
                sent_at: 3,
                msg: wire.clone()
              }]
            );
            Executive::initialize_block(&context_header(&intake.parent, 3));
            let before = storage::root(crate::VERSION.state_version());
            assert_eq!(
              apply_shared_candidate(xt),
              Err(InvalidTransaction::BadMandatory.into())
            );
            assert_eq!(storage::root(crate::VERSION.state_version()), before);
            check(0, false);
          });
        });

        // The ordinary executor cannot spend a reserved leg by copying its identity.
        externalities_with_bound_code(intake.storage.clone()).execute_with(|| {
          use crate::configs::close_binding::parent_batch::ProtectXcmSplit;
          use polkadot_sdk::staging_xcm::latest::{Error as XcmError, InstructionError};
          with_split_cover(|| {
            ProtectXcmSplit::set(true);
            let issue = |amount| {
              let mut id = ROUTER_SPLIT_TOPIC;
              Executor::prepare_and_execute(
                Location::parent(),
                reserve_deposit(&other, amount),
                &mut id,
                Weight::MAX,
                Weight::zero(),
              )
            };
            let refused = |outcome| {
              assert!(
                matches!(
                  outcome,
                  Outcome::Incomplete {
                    error: InstructionError {
                      index: 1,
                      error: XcmError::NotDepositable,
                    },
                    ..
                  }
                ),
                "{outcome:?}"
              );
            };
            // Direct executor errors persist; they are not queue failures or traps.
            let guarded = |issued, paid, errors| {
              check_state(issued, paid);
              let mut failures = Vec::new();
              for record in System::events() {
                match record.event {
                  RuntimeEvent::PolkadotXcm(XcmEvent::ProcessXcmError {
                    origin,
                    error,
                    message_id,
                  }) => failures.push((origin, error, message_id)),
                  RuntimeEvent::PolkadotXcm(
                    XcmEvent::AssetsTrapped { .. } | XcmEvent::AssetsTrapFailed { .. },
                  ) => panic!("unexpected trap during independent issue"),
                  _ => (),
                }
              }
              let refusal = (
                Location::parent(),
                XcmError::NotDepositable,
                ROUTER_SPLIT_TOPIC,
              );
              assert_eq!(failures, vec![refusal; errors]);
              let expected = (AggregateMessageOrigin::Parent, link, true);
              assert_eq!(receipts(), paid.then_some(expected).as_slice());
            };
            refused(issue(SPLIT_FEE));
            guarded(0, false, 1);
            let outcome = issue(1);
            if spare == 0 {
              refused(outcome);
            } else {
              assert!(matches!(outcome, Outcome::Complete { .. }), "{outcome:?}");
            }
            let failures = 1 + usize::from(spare == 0);
            guarded(spare, false, failures);
            for _ in 0..2 {
              MessageQueue::service_queues(crate::configs::MessageQueueServiceWeight::get());
              guarded(spare, true, failures);
            }
            ProtectXcmSplit::reset();
          });
        });

        // Sibling from accepted intake: supply Parent explicitly to the real executor.
        // No DMP append, issuer dispatch, or second authored block is implied.
        let mut ext = externalities_with_bound_code(intake.storage.clone());
        assert_eq!(ext.backend.root(), intake.parent.state_root());
        ext.execute_with(|| {
          with_split_cover(|| {
            check(0, false);
            let issue = || {
              let outcome = Executor::prepare_and_execute(
                Location::parent(),
                reserve_deposit(&other, 1),
                &mut [0; 32],
                Weight::MAX,
                Weight::zero(),
              );
              assert!(matches!(outcome, Outcome::Complete { .. }), "{outcome:?}");
              check(1, false);
            };
            let service = || {
              MessageQueue::service_queues(crate::configs::MessageQueueServiceWeight::get());
            };
            let before = storage::root(crate::VERSION.state_version());
            with_transaction(|| {
              issue();
              TransactionOutcome::Rollback(Ok::<_, DispatchError>(()))
            })
            .unwrap();
            assert_eq!(storage::root(crate::VERSION.state_version()), before);
            check(0, false);
            with_transaction(|| {
              service();
              check(0, true);
              TransactionOutcome::Rollback(Ok::<_, DispatchError>(()))
            })
            .unwrap();
            assert_eq!(storage::root(crate::VERSION.state_version()), before);
            issue();
            for _ in 0..2 {
              service();
              check(1, spare == 1);
            }
          })
        });
      }
    }
  });
}

fn check_split_capacity(handoff: bool) {
  let split = fixed_split();
  let link = MessageQueueChain::default().extend_downward(&split).head();
  with_stamps(|| {
    for preset in crate::genesis_config_presets::preset_names() {
      let intake = fixed_intake(
        ParentChain::new(&preset, preset_genesis_storage(&[], &preset), &[]),
        &split,
        Some(link),
      );
      for excess in [0, 1] {
        let mut ext = externalities_with_bound_code(intake.storage.clone());
        assert_eq!(ext.backend.root(), intake.parent.state_root());
        ext.execute_with(|| {
          crate::configs::with_split_cover(|| {
            service_at_capacity(link, &split.msg, handoff, excess);
          })
        });
      }
    }
  });
}

// Prepared ledger and queue calls after intake, not signed issuer access or authored blocks.
fn service_at_capacity(link: H256, body: &[u8], handoff: bool, excess: u128) {
  use crate::configs::assets_config::AssetRegistryAccount;
  use polkadot_sdk::{
    frame_support::{
      assert_ok,
      storage::{TransactionOutcome, with_transaction},
      traits::{
        ServiceQueues,
        fungibles::Mutate,
        tokens::{Fortitude, Precision, Preservation},
      },
    },
    pallet_message_queue::Pages,
    sp_io::storage,
    sp_runtime::DispatchError,
  };
  const REQUIRED: u128 = PRINCIPAL + SPLIT_FEE;
  let class = AssetRegistry::location_to_asset(Location::parent()).unwrap();
  let holder = crate::AccountId::new([76; 32]);
  let recipient = crate::AccountId::new([9; 32]);
  let admin = || RuntimeOrigin::signed(AssetRegistryAccount::get());
  let service = || {
    MessageQueue::service_queues(crate::configs::MessageQueueServiceWeight::get());
  };
  let burn = |amount| {
    assert_eq!(
      Assets::burn_from(
        class,
        &holder,
        amount,
        Preservation::Preserve,
        Precision::Exact,
        Fortitude::Polite
      ),
      Ok(amount)
    );
  };
  let stamped = [link.as_bytes(), body].concat();
  let here = AggregateMessageOrigin::Here;
  let parent = AggregateMessageOrigin::Parent;
  let wake = || Pages::<Runtime>::get(here.clone(), 0u32).map(|page| page.encode());
  let seed = u128::from(handoff);
  let exact = u128::MAX - REQUIRED - seed;
  assert_eq!(Assets::mint_into(class, &holder, exact), Ok(exact));
  if handoff {
    assert_eq!(Assets::mint_into(class, &recipient, seed), Ok(seed));
    assert_ok!(Assets::block(admin(), class, recipient.clone().into()));
    assert_eq!(u128::MAX - Assets::total_issuance(class), REQUIRED);
    service();
  }
  let original = wake();
  assert_eq!(original.is_some(), handoff);
  let check = |outside: u128, paid: bool| {
    assert_eq!(Assets::balance(class, &holder), outside);
    if !handoff {
      assert_fixed_state(&stamped, Some(link), outside, paid);
      assert_parent_receipt(paid.then_some(link), "fixed split", u128::MAX - outside, 2);
      return;
    }
    assert_here_state(class, link, body, outside + seed, paid);
    let mut expected = vec![(parent.clone(), link, false)];
    if paid {
      expected.push((here.clone(), link, true));
      assert_eq!(wake(), None);
    } else {
      assert_eq!(wake(), original);
    }
    assert_eq!(receipts(), expected);
  };
  check(exact, false);
  // A copied occurrence and topic cannot grant ordinary mint authority on either queue.
  {
    use crate::configs::{ActorAwareAssetTransactor, close_binding::parent_batch::ProtectXcmSplit};
    use polkadot_sdk::{
      staging_xcm::latest::{Error as XcmError, XcmContext},
      staging_xcm_executor::traits::TransactAsset,
    };
    ProtectXcmSplit::set(true);
    let context = XcmContext {
      origin: Some(Location::parent()),
      message_id: link.into(),
      topic: Some(ROUTER_SPLIT_TOPIC),
    };
    let before = storage::root(crate::VERSION.state_version());
    assert!(matches!(
      ActorAwareAssetTransactor::mint_asset(&(Location::parent(), SPLIT_FEE).into(), &context),
      Err(XcmError::NotDepositable)
    ));
    assert_eq!(storage::root(crate::VERSION.state_version()), before);
    check(exact, false);
  }
  if excess == 1 {
    assert_eq!(Assets::mint_into(class, &holder, 1), Ok(1));
  }
  if handoff {
    check(exact + excess, false);
    assert_ok!(Assets::thaw(admin(), class, recipient.clone().into()));
  }
  check(exact + excess, false);
  if excess == 1 {
    service();
    service();
    check(exact + 1, false);
    let before = storage::root(crate::VERSION.state_version());
    with_transaction(|| {
      burn(1);
      service();
      check(exact, true);
      TransactionOutcome::Rollback(Ok::<_, DispatchError>(()))
    })
    .unwrap();
    assert_eq!(storage::root(crate::VERSION.state_version()), before);
    check(exact + 1, false);
    burn(1);
    check(exact, false);
  } else {
    use crate::configs::close_binding::parent_batch::{RefusedSplitFee, USE_KEY, right};
    check_unbound_split(body, link, class, seed);
    check(exact, false);
    // A valid prefix with trailing data cannot select the reserved executor.
    let valid = storage::get(USE_KEY).unwrap();
    let mut malformed = valid.to_vec();
    malformed.push(0);
    storage::set(USE_KEY, &malformed);
    assert_eq!(right(), None);
    service();
    assert_eq!(storage::get(USE_KEY).unwrap().to_vec(), malformed);
    storage::set(USE_KEY, &valid);
    check(exact, false);
    // The observer survives item rollback, but no ledger, receipt or custody change may.
    let events = System::events();
    RefusedSplitFee::set(Some(0));
    service();
    assert_eq!(RefusedSplitFee::get(), Some(SPLIT_FEE));
    RefusedSplitFee::reset();
    assert_eq!(System::events(), events);
    check(exact, false);
    let before = storage::root(crate::VERSION.state_version());
    with_transaction(|| {
      service();
      check(exact, true);
      TransactionOutcome::Rollback(Ok::<_, DispatchError>(()))
    })
    .unwrap();
    assert_eq!(storage::root(crate::VERSION.state_version()), before);
    check(exact, false);
  }
  service();
  check(exact, true);
  // Full issuance must not be what prevents a duplicate payment.
  burn(REQUIRED);
  service();
  check(exact - REQUIRED, true);
}

// Direct processor calls, not additional relay deliveries. Roll back each sibling
// explicitly: Yield requests rollback from the queue, it does not perform it.
fn check_unbound_split(body: &[u8], link: H256, class: u32, seed: u128) {
  use crate::configs::close_binding::parent_batch::{
    BatchSplits, ProtectXcmSplit, SplitRight, right,
  };
  use polkadot_sdk::{
    frame_support::{
      storage::{TransactionOutcome, with_transaction},
      traits::{ProcessMessage, ProcessMessageError},
      weights::WeightMeter,
    },
    sp_io::storage,
    sp_runtime::DispatchError,
    staging_xcm::latest::Error as XcmError,
  };
  type Processor = <Runtime as polkadot_sdk::pallet_message_queue::Config>::MessageProcessor;
  type Weights = <Runtime as polkadot_sdk::pallet_message_queue::Config>::WeightInfo;
  let overhead = crate::configs::parent_service::single_head_control::<Weights>();
  let sink = <Runtime as pallet_deos_actors::Config>::FeeSink::get();
  let recipient = crate::AccountId::new([9; 32]);
  let before = storage::root(crate::VERSION.state_version());
  let stamped = [link.as_bytes(), body].concat();
  for (batch, bytes) in [(false, body), (true, stamped.as_slice())] {
    // After handoff the same Parent envelope is rejected before mint as a duplicate.
    if batch && seed != 0 {
      continue;
    }
    // Raw program with a live right, or identical envelope without right enforcement.
    BatchSplits::set(batch);
    SplitPolicy::set(if batch {
      SplitAdmission::Unbound
    } else {
      SplitAdmission::ProofOnly
    });
    for guarded in [false, true] {
      ProtectXcmSplit::set(guarded);
      with_transaction(|| {
        let mut meter = WeightMeter::new();
        meter.consume(overhead);
        let mut id = link.into();
        let events = System::events().len();
        let result =
          Processor::process_message(bytes, AggregateMessageOrigin::Parent, &mut meter, &mut id);
        if guarded {
          assert_eq!(result, Err(ProcessMessageError::Yield));
          assert!(matches!(
            &System::events()[events..],
            [record] if matches!(record.event, RuntimeEvent::PolkadotXcm(
              XcmEvent::ProcessXcmError { error: XcmError::NotDepositable, .. }
            ))
          ));
        } else {
          assert_eq!(result, Ok(true));
        }
        let paid = u128::from(!guarded);
        assert_eq!(Assets::balance(class, &sink), paid * SPLIT_FEE);
        assert_eq!(Assets::balance(class, &recipient), seed + paid * PRINCIPAL);
        assert_eq!(
          Assets::total_issuance(class),
          u128::MAX - (1 - paid) * (SPLIT_FEE + PRINCIPAL)
        );
        assert_parent_backing(class, 0);
        assert_eq!(right(), Some(SplitRight::Ready(link)));
        TransactionOutcome::Rollback(Ok::<_, DispatchError>(()))
      })
      .unwrap();
      assert_eq!(storage::root(crate::VERSION.state_version()), before);
    }
  }
  BatchSplits::set(true);
  SplitPolicy::set(SplitAdmission::ProofOnly);
}

#[test]
fn exact_split_cover_and_authorization_are_independent() {
  use crate::configs::{with_split_cover, with_split_window};
  use polkadot_sdk::frame_support::weights::Weight;

  let signer = sr25519::Pair::from_seed(&[0; 32]);
  let split = fixed_split();
  let link = MessageQueueChain::default().extend_downward(&split).head();
  let stamped = [link.as_bytes(), split.msg.as_slice()].concat();
  let check = |n, grant: Option<H256>, settlement: Option<u32>| {
    assert_fixed_state(&stamped, grant, 0, settlement.is_some_and(|at| n >= at));
    assert_parent_receipt((settlement == Some(n)).then_some(link), "fixed split", 0, n);
  };
  with_stamps(|| {
    for preset in crate::genesis_config_presets::preset_names() {
      for grant in [None, Some(link)] {
        let intake = fixed_intake(
          ParentChain::new(&preset, preset_genesis_storage(&[], &preset), &[]),
          &split,
          grant,
        );

        // Each fork starts from the same accepted header and exact stamped page.
        // Disable the grant check only on a clone with no right (pending use).
        let mut inputs = None;
        for bound in [true, false] {
          if !bound && grant.is_some() {
            continue;
          }
          SplitPolicy::set(if bound {
            SplitAdmission::ProofOnly
          } else {
            SplitAdmission::Unbound
          });
          for (price, windows, earliest) in [
            (SPLIT_FEE + 1, [false, true], 4),
            (SPLIT_FEE + 1, [true, true], 3),
            (SPLIT_FEE, [false, false], 3),
          ] {
            let settlement = (!bound || grant.is_some()).then_some(earliest);
            let mut chain = ParentChain {
              storage: intake.storage.clone(),
              parent: intake.parent.clone(),
              dmq: intake.dmq.clone(),
              ..intake
            };
            for (n, covered) in (3..=4).zip(windows) {
              let service = || {
                chain.advance(&signer, "fixed terms", [], |block, _| {
                  if n == 3 {
                    assert_eq!(*block.header.parent_hash(), intake.parent.hash());
                    assert_eq!(
                      block.header.extrinsics_root(),
                      inputs.get_or_insert(*block.header.extrinsics_root())
                    );
                  }
                  check(n, grant, settlement);
                })
              };
              if covered {
                with_split_cover(service);
              } else {
                with_split_window(price, Weight::zero(), service);
              }
            }
          }
        }
      }
    }
  });
}

// Remove only the external V1 use node. The same root still proves transport.
fn without_use_node(proof: &StorageProof, root: H256, used: H256, head: H256) -> StorageProof {
  let mut nodes = proof.clone().into_nodes();
  assert!(nodes.remove(&Some(used).encode()));
  let reduced = StorageProof::new(nodes);
  let relay = RelayChainStateProof::new(crate::PARACHAIN_ID.into(), root, reduced.clone()).unwrap();
  let host = relay.read_abridged_host_configuration().unwrap();
  assert_eq!(
    relay
      .read_messaging_state_snapshot(&host)
      .unwrap()
      .dmq_mqc_head,
    head
  );
  let key = storage_prefix(b"Dmp", b"SplitUse");
  assert!(matches!(
    relay.read_optional_entry::<Option<H256>>(&key),
    Err(ProofError::ReadOptionalEntry(ReadEntryErr::Proof))
  ));
  reduced
}

#[test]
fn parent_intake_distinguishes_intermediate_link_from_grant_authority() {
  let notice = |i| VersionedXcm::from(Xcm::<()>(vec![SetTopic([i; 32])])).encode();
  let mut bodies: Vec<_> = (0..31).map(notice).collect();
  bodies.push(fixed_split().msg);
  bodies.push(notice(0));
  let batch: Vec<_> = bodies.iter().map(Vec::as_slice).collect();
  // Same ordered bytes, height and relay-side hash formula as one_grant_at_two_free_slots.
  let links: Vec<_> = bodies
    .iter()
    .scan(H256::zero(), |head, body| {
      *head = BlakeTwo256::hash_of(&(*head, 2u32, BlakeTwo256::hash_of(body)));
      Some(*head)
    })
    .collect();
  let signer = sr25519::Pair::from_seed(&[0; 32]);
  let para = crate::PARACHAIN_ID.into();
  let key = storage_prefix(b"Dmp", b"SplitUse");
  for preset in crate::genesis_config_presets::preset_names() {
    let mut base = ParentChain::new(&preset, preset_genesis_storage(&[], &preset), &[]);
    base.advance(&signer, "empty before grant", [], |_, _| {});
    let previous = base.dmq.head();
    assert_eq!(previous, H256::zero());
    let mut roots = Vec::new();
    for (record, expected) in [
      (None, None),
      (Some(None), None),
      (Some(Some(links[32])), None),
      (Some(Some(links[31])), Some(31)),
    ] {
      let mut chain = ParentChain {
        parent: base.parent.clone(),
        storage: base.storage.clone(),
        dmq: base.dmq.clone(),
        ..base
      };
      let entries = record
        .into_iter()
        .map(|value| (key.to_vec(), value.encode()))
        .collect();
      let messages = bodies
        .iter()
        .cloned()
        .map(|msg| InboundDownwardMessage { sent_at: 2, msg });
      let data = inherent_with_entries(&chain.parent, 2, &mut chain.dmq, messages, entries);
      let authored = chain.author_with_data(&signer, data);
      chain.accept(authored, "intermediate grant link", |block| {
        assert_transport(block, previous, &batch, 2, 0);
        let RuntimeCall::ParachainSystem(Call::set_validation_data {
          data,
          inbound_messages_data,
        }) = &block.extrinsics[0].function
        else {
          unreachable!()
        };
        let (full, _) = inbound_messages_data.downward_messages.messages();
        let mut prefix = MessageQueueChain::new(previous);
        let observed: Vec<_> = full
          .iter()
          .map(|message| prefix.extend_downward(message).head())
          .collect();
        assert_eq!(observed, links);
        let root = data.validation_data.relay_parent_storage_root;
        let proof = &data.relay_chain_state;
        for &other in &roots {
          assert_ne!(root, other);
          assert!(matches!(
            RelayChainStateProof::new(para, other, proof.clone()),
            Err(ProofError::RootMismatch)
          ));
        }
        roots.push(root);
        let relay = RelayChainStateProof::new(para, root, proof.clone()).unwrap();
        let snapshot = relay
          .read_messaging_state_snapshot(&relay.read_abridged_host_configuration().unwrap())
          .unwrap();
        assert_eq!(snapshot.dmq_mqc_head, observed[32]);
        assert_ne!(observed[31], observed[32]);

        // Missing key and pending value are distinct; a missing proof is an error.
        let used: Option<Option<H256>> = relay.read_optional_entry(&key).unwrap();
        assert_eq!(used, record);
        let selected = observed
          .iter()
          .zip(full)
          .position(|(link, msg)| Some(*link) == used.flatten() && msg.msg == bodies[31]);
        assert_eq!(selected, expected);
        if expected.is_some() {
          without_use_node(proof, root, links[31], observed[32]);
        }
        assert_fee_custody(
          AssetRegistry::location_to_asset(Location::parent()).unwrap(),
          0,
          0,
        );
      });
    }
  }
}

#[test]
fn stock_parent_reoffer_matches_only_the_full_granted_occurrence() {
  use cumulus_primitives_parachain_inherent::HashedMessage;
  use polkadot_sdk::{
    cumulus_pallet_parachain_system::{LastProcessedDownwardMessage, ProcessedDownwardMessages},
    sp_block_builder::runtime_decl_for_block_builder::BlockBuilder,
  };
  // Synthetic evidence, not a history the exclusive relay writer could create:
  // the first ungranted copy is byte-identical and holds the queue at fee refusal.
  let split = fixed_split();
  let mut offer = vec![split.clone()];
  offer.extend((0..27).map(|i| automatic_mq::sized_message(i, 65_536)));
  offer.push(split.clone());
  offer.push(InboundDownwardMessage {
    sent_at: 2,
    msg: VersionedXcm::from(Xcm::<()>(vec![SetTopic([0; 32])])).encode(),
  });
  let mut relay = MessageQueueChain::default();
  let links: Vec<_> = offer
    .iter()
    .map(|m| relay.extend_downward(m).head())
    .collect();
  let grant = links[28];
  assert_ne!(grant, links[0]);
  let key = storage_prefix(b"Dmp", b"SplitUse");
  let signer = sr25519::Pair::from_seed(&[0; 32]);
  for preset in crate::genesis_config_presets::preset_names() {
    let mut chain = ParentChain::new(&preset, preset_genesis_storage(&[], &preset), &[]);
    chain.advance(&signer, "empty before reoffer", [], |_, _| {});
    let mut roots = vec![];
    for (number, start, end) in [(2, 0, 27), (3, 27, 30), (4, 30, 30)] {
      // Each included parent acknowledges its prefix. Keep the original sent_at.
      let mut snapshot = chain.dmq.clone();
      let data = inherent_with_entries(
        &chain.parent,
        number,
        &mut snapshot,
        offer[start..].iter().cloned(),
        vec![(key.to_vec(), Some(grant).encode())],
      );
      assert_eq!(snapshot.head(), relay.head());
      let authored = chain.author_with_data(&signer, data);
      TestExternalities::new(authored.pre_state.clone()).execute_with(|| {
        assert!(
          <Runtime as BlockBuilder<Block>>::check_inherents(
            authored.block.clone().into(),
            authored.inherent_data.clone()
          )
          .ok()
        );
      });
      let previous = chain.dmq.head();
      chain.dmq = MessageQueueChain::new(links[end - 1]);
      chain.accept(authored, "stock grant reoffer", |block| {
        let RuntimeCall::ParachainSystem(Call::set_validation_data {
          data,
          inbound_messages_data,
        }) = &block.extrinsics[0].function
        else {
          unreachable!()
        };
        let (full, hashes) = inbound_messages_data.downward_messages.messages();
        assert_eq!((full.len(), hashes.len()), (end - start, offer.len() - end));
        assert_eq!(full, &offer[start..end]);
        assert_eq!(
          hashes,
          offer[end..]
            .iter()
            .map(HashedMessage::from)
            .collect::<Vec<_>>()
        );
        let root = data.validation_data.relay_parent_storage_root;
        assert!(!roots.contains(&root));
        roots.push(root);
        let proof = RelayChainStateProof::new(
          crate::PARACHAIN_ID.into(),
          root,
          data.relay_chain_state.clone(),
        )
        .unwrap();
        let host = proof.read_abridged_host_configuration().unwrap();
        let head = proof
          .read_messaging_state_snapshot(&host)
          .unwrap()
          .dmq_mqc_head;
        assert_eq!(head, relay.head());
        let used = proof.read_entry::<Option<H256>>(&key, None).unwrap();
        assert_eq!(used, Some(grant));
        let mut prefix = MessageQueueChain::new(previous);
        let delivered: Vec<_> = full
          .iter()
          .map(|m| prefix.extend_downward(m).head())
          .collect();
        assert_eq!(delivered, &links[start..end]);
        assert_eq!(prefix.head(), LastDmqMqcHead::<Runtime>::get().head());
        let selected = delivered
          .iter()
          .zip(full)
          .position(|(link, body)| Some(*link) == used && body.msg == split.msg);
        assert_eq!(selected, (number == 3).then_some(1));
        let deferred: Vec<_> = hashes
          .iter()
          .map(|h| prefix.extend_with_hashed_msg(h).head())
          .collect();
        assert_eq!(deferred, &links[end..]);
        assert_eq!(prefix.head(), head);
        let cursor = LastProcessedDownwardMessage::<Runtime>::get().unwrap();
        assert_eq!(
          (cursor.sent_at, cursor.reverse_idx),
          (2, hashes.len() as u32)
        );
        assert_eq!(
          ProcessedDownwardMessages::<Runtime>::get() as usize,
          full.len()
        );
        let pending = MessageQueue::footprint(AggregateMessageOrigin::Parent).storage;
        assert_parent_page(0, &[&split.msg, &offer[1].msg], 0);
        if end == offer.len() {
          assert_parent_page(26, &[&offer[27].msg, &split.msg, &offer[29].msg], 0);
        }
        assert_eq!(pending.count, end as u64);
        assert_eq!(
          pending.size,
          offer[..end].iter().map(|m| m.msg.len() as u64).sum::<u64>()
        );
        assert_fee_custody(
          AssetRegistry::location_to_asset(Location::parent()).unwrap(),
          0,
          0,
        );
      });
    }
  }
}

#[test]
fn deferred_split_receipts_distinguish_position_not_grant_authority() {
  crate::configs::with_split_cover(|| compare_service(Service::Plain));
  with_batch(|| compare_service(Service::Stamped));
}

#[test]
fn deferred_split_mismatch_stalls_only_the_unprocessed_fifo_suffix() {
  with_batch(|| compare_service(Service::YieldMismatch));
}

#[test]
fn same_root_use_survives_handoff_and_commits_only_with_credit() {
  with_batch(|| {
    SplitPolicy::set(SplitAdmission::ProofOnly);
    compare_service(Service::Bound);
  });
}

#[test]
fn same_root_use_rejects_incomplete_proof_and_ignores_unmatched_intake() {
  use crate::configs::close_binding::parent_batch::right;
  use polkadot_sdk::{sp_io::storage, sp_runtime::transaction_validity::InvalidTransaction};
  let signer = sr25519::Pair::from_seed(&[0; 32]);
  let key = storage_prefix(b"Dmp", b"SplitUse");
  let split = fixed_split();
  let link = MessageQueueChain::default().extend_downward(&split).head();
  let mut other = split.clone();
  other.msg = RELAY_SPLIT_PAYLOAD.to_vec();
  assert_ne!(other.msg, split.msg);
  let other_link = MessageQueueChain::default().extend_downward(&other).head();
  with_batch(|| {
    SplitPolicy::set(SplitAdmission::ProofOnly);
    for preset in crate::genesis_config_presets::preset_names() {
      let mut base = ParentChain::new(&preset, preset_genesis_storage(&[], &preset), &[]);
      base.advance(&signer, "empty before use", [], |_, _| {});
      let mut alternate = None;
      for (body, record) in [
        (&split, None),
        (&split, Some(None)),
        (&split, Some(Some(other_link))),
        (&other, Some(Some(other_link))),
        (&split, Some(Some(link))),
      ] {
        let mut chain = ParentChain {
          parent: base.parent.clone(),
          storage: base.storage.clone(),
          dmq: base.dmq.clone(),
          ..base
        };
        let entries = record
          .into_iter()
          .map(|value| (key.to_vec(), value.encode()))
          .collect();
        let data = inherent_with_entries(&chain.parent, 2, &mut chain.dmq, [body.clone()], entries);
        let authored = chain.author_with_data(&signer, data);
        let RuntimeCall::ParachainSystem(Call::set_validation_data { data, .. }) =
          &authored.block.extrinsics[0].function
        else {
          unreachable!()
        };
        if record == Some(Some(link)) {
          // Keep the accepted root fixed. Neither another complete witness for the
          // same transport head nor a partial witness can substitute for this one.
          let reduced = without_use_node(
            &data.relay_chain_state,
            data.validation_data.relay_parent_storage_root,
            link,
            link,
          );
          externalities_with_bound_code(authored.pre_state.clone()).execute_with(|| {
            Executive::initialize_block(&authored.block.header);
            let before = storage::root(crate::VERSION.state_version());
            for witness in [reduced, alternate.take().unwrap()] {
              let mut xt = authored.block.extrinsics[0].clone();
              let RuntimeCall::ParachainSystem(Call::set_validation_data { data, .. }) =
                &mut xt.function
              else {
                unreachable!()
              };
              data.relay_chain_state = witness;
              assert_eq!(
                apply_shared_candidate(xt),
                Err(InvalidTransaction::BadMandatory.into())
              );
              assert_eq!(storage::root(crate::VERSION.state_version()), before);
              assert_eq!(right(), None);
              assert_pending(0, &[]);
            }
            assert_eq!(
              apply_shared_candidate(authored.block.extrinsics[0].clone()),
              Ok(Ok(()))
            );
            assert_eq!(
              right(),
              Some(crate::configs::close_binding::parent_batch::SplitRight::Ready(link))
            );
          });
          continue;
        }
        if record == Some(Some(other_link)) && body == &split {
          alternate = Some(data.relay_chain_state.clone());
        }
        let stamped = [chain.dmq.head().as_bytes(), body.msg.as_slice()].concat();
        let unpaid = || {
          assert_eq!(right(), None);
          assert_pending(0, &[&stamped]);
          assert_fee_custody(
            AssetRegistry::location_to_asset(Location::parent()).unwrap(),
            0,
            0,
          );
        };
        chain.accept(authored, "unmatched use", |_| unpaid());
        chain.advance(&signer, "no unbound credit", [], |_, _| {
          unpaid();
          assert_parent_receipt(None, &preset, 0, 3);
        });
      }
    }
  });
}

fn check_handoff(chain: &ParentChain<'_>, link: H256, body: &[u8]) {
  use crate::configs::{
    assets_config::AssetRegistryAccount,
    close_binding::parent_batch::{SplitRight, right},
  };
  use polkadot_sdk::{
    frame_support::{
      assert_ok,
      storage::{TransactionOutcome, with_transaction},
      traits::{ServiceQueues, fungibles::Mutate},
    },
    sp_io::storage,
    sp_runtime::DispatchError,
  };
  externalities_with_bound_code(chain.storage.clone()).execute_with(|| {
    let class = AssetRegistry::location_to_asset(Location::parent()).unwrap();
    let recipient = crate::AccountId::new([9; 32]);
    let sink = <Runtime as pallet_deos_actors::Config>::FeeSink::get();
    let admin = || crate::RuntimeOrigin::signed(AssetRegistryAccount::get());
    let service = || MessageQueue::service_queues(crate::configs::MessageQueueServiceWeight::get());
    // Prepared branch from the accepted intake, not an administrative recovery path.
    assert_eq!(Assets::mint_into(class, &recipient, 1), Ok(1));
    assert_ok!(Assets::block(admin(), class, recipient.clone().into()));
    service();
    let pending = || {
      assert_eq!(right(), Some(SplitRight::Ready(link)));
      assert_eq!(
        crate::configs::retained_parent(),
        Some((link, class, body.to_vec()))
      );
      assert_eq!(
        MessageQueue::footprint(AggregateMessageOrigin::Here)
          .storage
          .count,
        1
      );
      assert_eq!(Assets::total_issuance(class), 1);
      assert_eq!(Assets::balance(class, &sink), 0);
    };
    pending();
    assert_ok!(Assets::thaw(admin(), class, recipient.clone().into()));
    let deliver = || {
      // Parent gets the first visit after thaw. Its unmatched follower yields;
      // the next service window rotates to the independent Here wakeup.
      let head = || polkadot_sdk::pallet_message_queue::ServiceHead::<Runtime>::get();
      assert_eq!(head(), Some(AggregateMessageOrigin::Parent));
      service();
      pending();
      assert_eq!(head(), Some(AggregateMessageOrigin::Here));
      service();
      assert_eq!(right(), Some(SplitRight::Credited(link)));
      assert_eq!(crate::configs::retained_parent(), None);
      assert_eq!(Assets::balance(class, &recipient), 1 + 3_000_000_000_000);
      assert_eq!(Assets::balance(class, &sink), SPLIT_FEE);
      assert_eq!(
        Assets::total_issuance(class),
        1 + 3_000_000_000_000 + SPLIT_FEE
      );
    };
    let before = storage::root(crate::VERSION.state_version());
    with_transaction(|| {
      deliver();
      TransactionOutcome::Rollback(Ok::<_, DispatchError>(()))
    })
    .unwrap();
    assert_eq!(storage::root(crate::VERSION.state_version()), before);
    pending();
    deliver();
    service();
    assert_eq!(
      MessageQueue::footprint(AggregateMessageOrigin::Parent)
        .storage
        .count,
      1
    );
    assert_eq!(
      Assets::total_issuance(class),
      1 + 3_000_000_000_000 + SPLIT_FEE
    );
  });
}

enum Service {
  Bound,
  Plain,
  Stamped,
  YieldMismatch,
}

// Compare selected authenticated values, not whole roots: block ancestry differs.
#[derive(Debug)]
struct ServiceProof {
  root: H256,
  intake: H256,
  custody: Vec<Option<Vec<u8>>>,
  events: Vec<u8>,
}

fn prove_service(chain: &ParentChain<'_>, intake: H256) -> ServiceProof {
  use polkadot_sdk::{frame_system, pallet_assets, pallet_message_queue as mq, sp_io::storage};
  let mut ext = externalities_with_bound_code(chain.storage.clone());
  let root = *chain.parent.state_root();
  assert_eq!(*ext.as_backend().root(), root);
  let class = ext.execute_with(|| AssetRegistry::location_to_asset(Location::parent()).unwrap());
  let sink = <Runtime as pallet_deos_actors::Config>::FeeSink::get();
  let origin = AggregateMessageOrigin::Parent;
  let keys = [
    pallet_assets::Asset::<Runtime>::hashed_key_for(class),
    pallet_assets::Account::<Runtime>::hashed_key_for(class, crate::AccountId::new([9; 32])),
    pallet_assets::Account::<Runtime>::hashed_key_for(class, sink),
    mq::BookStateFor::<Runtime>::hashed_key_for(origin.clone()),
    mq::Pages::<Runtime>::hashed_key_for(origin, 0u32),
    LastDmqMqcHead::<Runtime>::hashed_key().to_vec(),
  ];
  let ancestry = frame_system::BlockHash::<Runtime>::hashed_key_for(2u32);
  let event_key = storage_prefix(b"System", b"Events");
  // Read only after accept: the parent of this fresh read is the committed post-state.
  let proof = crate::tests::common::record_parent(&mut ext, || {
    for key in keys.iter().chain([&ancestry]) {
      let _ = storage::get(key);
    }
    let _ = storage::get(&event_key);
  });
  assert_eq!(proof.value(&ancestry), Some(intake.encode()));
  let custody: Vec<_> = keys.iter().map(|key| proof.value(key)).collect();
  assert!(custody[..3].iter().all(Option::is_some));
  assert_eq!(custody[4].is_some(), *chain.parent.number() == 3);
  assert!(custody[5].is_some());
  let events = proof.value(&event_key).unwrap();
  assert_eq!(events, ext.execute_with(|| System::events().encode()));
  ServiceProof {
    root,
    intake,
    custody,
    events,
  }
}

// Only proof nodes cross this boundary. The reader chooses the header and
// expected occurrence separately; neither comes from the proof producer.
fn right_witness(storage: &Storage) -> StorageProof {
  use crate::configs::close_binding::parent_batch::USE_KEY;
  use polkadot_sdk::{sp_core::Blake2Hasher, sp_trie::recorder::Recorder};
  let mut ext = externalities_with_bound_code(storage.clone());
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    let _ = polkadot_sdk::sp_io::storage::get(USE_KEY);
  });
  recorder.to_storage_proof()
}

fn selected_head(mut bytes: &[u8]) -> Option<Header> {
  use codec::DecodeAll;
  if bytes != super::credited_head::CREDITED_HEAD {
    return None;
  }
  Header::decode_all(&mut bytes).ok()
}

mod predecessor_seals;

fn accept_pair(
  chain: &mut ParentChain<'_>,
  authored: AuthoredBlock,
  service: &Service,
  matched_first: bool,
  inspect: impl FnOnce(&Block),
) {
  use polkadot_sdk::sp_consensus_aura::{
    digests::CompatibleDigestItem, sr25519::AuthoritySignature,
  };
  if !matches!(service, Service::Bound) {
    return chain.accept(authored, "unbound pair", inspect);
  }
  let parent = &chain.parent;
  let number = *authored.block.header.number();
  assert_eq!(number, parent.number() + 1);
  assert_eq!(authored.block.header.parent_hash(), &parent.hash());
  assert_eq!(
    externalities_with_bound_code(authored.pre_state.clone())
      .backend
      .root(),
    parent.state_root()
  );
  let RuntimeCall::ParachainSystem(Call::set_validation_data { data, .. }) =
    &authored.block.extrinsics[0].function
  else {
    unreachable!()
  };
  assert_eq!(data.validation_data.parent_head.0, parent.encode());
  if number > 1 {
    let mut bare = parent.clone();
    assert!(matches!(
      bare.digest_mut().pop(),
      Some(DigestItem::Seal(_, _))
    ));
    assert_ne!(bare.hash(), *authored.block.header.parent_hash());
  }
  let sealed = if number == 1 || matched_first {
    if number == 5 {
      check_sealed_credit(&authored)
    } else {
      let signature = predecessor_seals::SEALS[(number - 1) as usize];
      import_sealed(
        &authored.pre_state,
        &authored.post_state,
        &authored.inherent_data,
        || {
          let mut block = authored.block.clone();
          block
            .header
            .digest_mut()
            .push(DigestItem::aura_seal(AuthoritySignature::from(
              sr25519::Signature::from_raw(signature),
            )));
          block
        },
      )
    }
  } else {
    // The sibling diverges at intake. Never reuse signatures for the other branch.
    assert_complete_block_replays_with_aura(&authored)
  };
  let hash = parent.hash();
  chain.accept(authored, "sealed pair", |block| {
    assert_eq!(System::block_hash(number - 1), hash);
    inspect(block);
  });
  chain.parent = sealed;
}

fn check_sealed_credit(authored: &AuthoredBlock) -> Header {
  use super::credited_head::CREDITED_HEAD;
  use polkadot_sdk::{
    cumulus_pallet_aura_ext::BlockExecutor,
    frame_support::traits::ExecuteBlock,
    sp_consensus_aura::{digests::CompatibleDigestItem, sr25519::AuthorityPair},
  };
  let mut sealed = authored.block.clone();
  sealed.header = selected_head(&CREDITED_HEAD).unwrap();
  let mut bare = sealed.header.clone();
  bare.digest_mut().pop().unwrap();
  assert_eq!(bare, authored.block.header);
  assert!(selected_head(&bare.encode()).is_none());

  // Choose the other live authority from pre-state, not preset declaration order.
  let mut checks = externalities_with_bound_code(authored.pre_state.clone());
  checks.execute_with(|| {
    use polkadot_sdk::sp_consensus_aura::sr25519::AuthoritySignature;
    let authorities = polkadot_sdk::pallet_aura::Authorities::<Runtime>::get();
    assert_eq!(authorities.len(), 2);
    let slot = <DigestItem as CompatibleDigestItem<AuthoritySignature>>::as_aura_pre_digest(
      &bare.digest().logs[0],
    )
    .unwrap();
    assert_eq!(u64::from(slot), 5);
    let author =
      polkadot_sdk::pallet_aura::Pallet::<Runtime>::slot_author_index(slot).unwrap() as usize;
    let other = ["//Alice", "//Bob"]
      .map(|seed| AuthorityPair::from_string(seed, None).unwrap())
      .into_iter()
      .find(|pair| pair.public() == authorities[1 - author])
      .unwrap();
    assert_ne!(other.public(), authorities[author]);
    let mut wrong = authored.block.clone();
    wrong
      .header
      .digest_mut()
      .push(DigestItem::aura_seal(other.sign(bare.hash().as_bytes())));
    assert_eq!(wrong.header.state_root(), sealed.header.state_root());
    assert!(selected_head(&wrong.header.encode()).is_none());
    let mut lazy = wrong.into();
    let failure = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
      <BlockExecutor<Runtime, Executive> as ExecuteBlock<Block>>::verify_and_remove_seal(&mut lazy);
    }))
    .unwrap_err();
    assert_eq!(failure.downcast_ref::<&str>(), Some(&"Invalid AuRa seal"));
  });
  let imported = import_sealed(
    &authored.pre_state,
    &authored.post_state,
    &authored.inherent_data,
    || sealed,
  );
  assert_eq!(imported.encode(), CREDITED_HEAD);
  imported
}

fn check_right_witness(
  chain: &ParentChain<'_>,
  expected: Option<crate::configs::close_binding::parent_batch::SplitRight>,
  links: [H256; 2],
  sibling: &mut Option<(Header, StorageProof)>,
) {
  use crate::configs::close_binding::parent_batch::{SplitRight, USE_KEY};
  use polkadot_sdk::{
    sp_core::Blake2Hasher,
    sp_trie::{LayoutV1, TrieError, read_trie_value},
  };
  type Layout = LayoutV1<Blake2Hasher>;
  let read = |header: &Header, proof: &StorageProof| {
    read_trie_value::<Layout, _>(
      &proof.to_memory_db::<Blake2Hasher>(),
      header.state_root(),
      USE_KEY,
      None,
      None,
    )
  };
  let header = &chain.parent;
  let proof = right_witness(&chain.storage);
  let value = read(header, &proof).unwrap();
  assert_eq!(value, expected.as_ref().map(Encode::encode));
  for link in links {
    assert_eq!(
      value.as_ref() == Some(&SplitRight::Credited(link).encode()),
      expected == Some(SplitRight::Credited(link))
    );
  }
  let Some(bytes) = value else { return };
  let mut nodes = proof.clone().into_nodes();
  assert!(nodes.remove(&bytes));
  assert!(
    matches!(*read(header, &StorageProof::new(nodes)).unwrap_err(),
    TrieError::<Layout>::IncompleteDatabase(hash) if hash == BlakeTwo256::hash(&bytes))
  );
  if *header.number() == 5 {
    use super::credited_head::CREDITED_HEAD;
    let select = selected_head;
    let selected = select(&CREDITED_HEAD).unwrap();
    assert_eq!(selected.encode(), CREDITED_HEAD);
    assert!(select(&CREDITED_HEAD[..CREDITED_HEAD.len() - 1]).is_none());
    assert!(select(&[CREDITED_HEAD.as_slice(), &[0]].concat()).is_none());
    let mut different = selected.clone();
    different.set_parent_hash(H256::zero());
    assert_eq!(different.state_root(), selected.state_root());
    assert!(select(&different.encode()).is_none());
    assert_eq!(select(&header.encode()).is_some(), sibling.is_none());
    if let Some((other, witness)) = sibling {
      assert_eq!(other.number(), header.number());
      assert_ne!(other.state_root(), header.state_root());
      for (selected, swapped) in [(&*other, &proof), (header, &*witness)] {
        assert!(matches!(*read(selected, swapped).unwrap_err(),
          TrieError::<Layout>::InvalidStateRoot(root) if root == *selected.state_root()));
      }
    } else {
      assert_eq!(&selected, header);
      // A state proof alone cannot distinguish the altered ancestry.
      for candidate in [&selected, &different] {
        assert_eq!(
          read(candidate, &proof).unwrap(),
          Some(SplitRight::Credited(links[0]).encode())
        );
      }
      *sibling = Some((selected, proof));
    }
  }
}

fn compare_service(service: Service) {
  use crate::configs::close_binding::DeferHead;
  let stamped = !matches!(service, Service::Plain);
  let signer = sr25519::Pair::from_seed(&[0; 32]);
  let split = fixed_split();
  let mut relay = MessageQueueChain::default();
  let links = [(); 2].map(|_| relay.extend_downward(&split).head());
  assert_ne!(links[0], links[1]);
  let key = storage_prefix(b"Dmp", b"SplitUse");
  let queued = links.map(|link| {
    if stamped {
      [link.as_bytes(), split.msg.as_slice()].concat()
    } else {
      split.msg.clone()
    }
  });
  let bodies = queued.each_ref().map(Vec::as_slice);
  let fee_sink = <Runtime as pallet_deos_actors::Config>::FeeSink::get();
  let recipient = crate::AccountId::new([9; 32]);
  for preset in crate::genesis_config_presets::preset_names() {
    let mut baseline: Vec<ServiceProof> = Vec::new();
    let mut sibling = None;
    for authorized in links {
      assert_eq!(DeferHead::get(), None);
      let mut chain = ParentChain::new(&preset, preset_genesis_storage(&[], &preset), &[]);
      let authored = chain.author(&signer, []);
      let matched_first = authorized == links[0];
      accept_pair(&mut chain, authored, &service, matched_first, |_| {});
      if matches!(service, Service::Bound) {
        check_right_witness(&chain, None, links, &mut sibling);
      }
      let pair = [split.clone(), split.clone()];
      let data = inherent_with_entries(
        &chain.parent,
        2,
        &mut chain.dmq,
        pair.clone(),
        vec![(key.to_vec(), Some(authorized).encode())],
      );
      let authored = chain.author_with_data(&signer, data);
      accept_pair(&mut chain, authored, &service, matched_first, |block| {
        let RuntimeCall::ParachainSystem(Call::set_validation_data {
          data,
          inbound_messages_data,
        }) = &block.extrinsics[0].function
        else {
          unreachable!()
        };
        let (full, hashes) = inbound_messages_data.downward_messages.messages();
        assert_eq!(full, &pair);
        assert!(hashes.is_empty());
        let proof = RelayChainStateProof::new(
          crate::PARACHAIN_ID.into(),
          data.validation_data.relay_parent_storage_root,
          data.relay_chain_state.clone(),
        )
        .unwrap();
        let host = proof.read_abridged_host_configuration().unwrap();
        assert_eq!(
          proof
            .read_messaging_state_snapshot(&host)
            .unwrap()
            .dmq_mqc_head,
          links[1]
        );
        assert_eq!(
          proof.read_entry::<Option<H256>>(&key, None).unwrap(),
          Some(authorized)
        );
        assert_pending(0, &bodies);
        assert_fee_custody(
          AssetRegistry::location_to_asset(Location::parent()).unwrap(),
          0,
          0,
        );
      });
      let intake = chain.parent.hash();
      use crate::configs::close_binding::parent_batch::{SplitRight, USE_KEY};
      if matches!(service, Service::Bound) {
        check_right_witness(
          &chain,
          Some(SplitRight::Ready(authorized)),
          links,
          &mut sibling,
        );
        if authorized == links[0] {
          check_handoff(&chain, authorized, &split.msg);
        }
      }
      // Model refusal only after verifying the intake proof. No service-time
      // authentication: the harness suppresses the other stamp in this pair.
      let limit = if matches!(service, Service::YieldMismatch) {
        let mismatch = usize::from(authorized == links[0]);
        DeferHead::set(Some(links[mismatch]));
        mismatch
      } else if matches!(service, Service::Bound) {
        usize::from(authorized == links[0])
      } else {
        2
      };
      for n in 3..=5 {
        let authored = chain.author(&signer, []);
        accept_pair(&mut chain, authored, &service, matched_first, |_| {
          let count = (n - 2).min(limit as u32);
          let class = AssetRegistry::location_to_asset(Location::parent()).unwrap();
          let paid = u128::from(count);
          assert_eq!(Assets::balance(class, &recipient), paid * PRINCIPAL);
          assert_eq!(Assets::balance(class, &fee_sink), paid * SPLIT_FEE);
          assert_eq!(
            Assets::total_issuance(class),
            paid * (PRINCIPAL + SPLIT_FEE)
          );
          assert_parent_backing(class, 0);
          assert_eq!(crate::configs::retained_parent(), None);
          assert_eq!(
            MessageQueue::footprint(AggregateMessageOrigin::Here),
            Default::default()
          );
          match count {
            0 => assert_pending(0, &bodies),
            1 => assert_eq!(
              assert_parent_page(0, &bodies, 1),
              (1, bodies[1].len() as u32)
            ),
            _ => assert_pending(0, &[]),
          }
          let receipt = links[..limit].get((n - 3) as usize).map(|link| {
            if stamped {
              *link
            } else {
              H256::from(ROUTER_SPLIT_TOPIC)
            }
          });
          assert_parent_receipt(receipt, &preset, 0, n);
        });
        if matches!(service, Service::Bound) {
          let expected = if limit == 1 {
            SplitRight::Credited(authorized)
          } else {
            SplitRight::Ready(authorized)
          };
          check_right_witness(&chain, Some(expected), links, &mut sibling);
        }
        if matches!(service, Service::Stamped) {
          let current = prove_service(&chain, intake);
          if n == 5 {
            // The second receipt is gone, but the two payouts and drained queue remain.
            assert_eq!(current.custody, baseline[1].custody);
            assert_ne!(current.events, baseline[1].events);
          }
          if authorized == links[0] {
            baseline.push(current);
          } else {
            let other = &baseline[(n - 3) as usize];
            assert_ne!(current.intake, other.intake);
            assert_ne!(current.root, other.root);
            assert_eq!(current.custody, other.custody);
            assert_eq!(current.events, other.events);
          }
        }
      }
      if matches!(service, Service::Bound) {
        // Reoffer the old use and then claim a new matching link for the same
        // fixed allocation. Neither may replace even an unspent Ready right.
        let original = chain.storage.top[USE_KEY].clone();
        for n in 6..=8 {
          let mut message = split.clone();
          message.sent_at = n;
          let next = chain.dmq.clone().extend_downward(&message).head();
          let entries = match n {
            6 => vec![(key.to_vec(), Some(authorized).encode())],
            7 => vec![(key.to_vec(), Some(next).encode())],
            _ => vec![],
          };
          let data = inherent_with_entries(&chain.parent, n, &mut chain.dmq, [message], entries);
          let authored = chain.author_with_data(&signer, data);
          chain.accept(authored, "no replacement or replay", |_| {
            assert_parent_receipt(None, &preset, 0, n);
            let class = AssetRegistry::location_to_asset(Location::parent()).unwrap();
            assert_eq!(
              Assets::total_issuance(class),
              limit as u128 * (PRINCIPAL + SPLIT_FEE)
            );
            assert_eq!(
              MessageQueue::footprint(AggregateMessageOrigin::Parent)
                .storage
                .count,
              u64::from(n - 3) - limit as u64
            );
          });
          assert_eq!(chain.storage.top[USE_KEY], original);
        }
      }
      DeferHead::reset();
    }
  }
}
