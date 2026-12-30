//! Signed issuer, ballot and transfer controls on native presets and explicit Wasm artifacts.

use super::*;
use polkadot_sdk::{
  frame_system::{Event as SystemEvent, Phase},
  pallet_assets::{self, Call, Event as AssetEvent},
  pallet_transaction_payment::Event as PaymentEvent,
  sp_io::hashing::sha2_256,
  sp_runtime::{ArithmeticError, TokenError},
};

pub(super) fn signed_receipt<'a>(
  records: &'a [polkadot_sdk::frame_system::EventRecord<RuntimeEvent, H256>],
  index: usize,
  payer: &crate::AccountId,
  expected: &polkadot_sdk::sp_runtime::DispatchResult,
) -> (Vec<&'a RuntimeEvent>, crate::Balance) {
  let phase = Phase::ApplyExtrinsic(u32::try_from(index).unwrap());
  let events = records
    .iter()
    .filter(|record| record.phase == phase)
    .map(|record| &record.event)
    .collect::<Vec<_>>();
  let outcome = match events.last().copied() {
    Some(RuntimeEvent::System(SystemEvent::ExtrinsicSuccess { .. })) => Some(Ok(())),
    Some(RuntimeEvent::System(SystemEvent::ExtrinsicFailed { dispatch_error, .. })) => {
      Some(Err(*dispatch_error))
    }
    _ => None,
  };
  assert_eq!(outcome.as_ref(), Some(expected), "signed dispatch {index}");
  let fees = events
    .iter()
    .filter_map(|event| match event {
      RuntimeEvent::TransactionPayment(PaymentEvent::TransactionFeePaid {
        who,
        actual_fee,
        tip,
      }) => {
        assert_eq!(who, payer);
        assert_eq!(*tip, 0);
        Some(*actual_fee)
      }
      _ => None,
    })
    .collect::<Vec<_>>();
  assert_eq!(fees.len(), 1, "fee event for signed call {index}");
  assert!(fees[0] > 0);
  (events, fees[0])
}

#[test]
fn preset_issuer_rights_do_not_follow_demo_ownership() {
  for preset in crate::genesis_config_presets::preset_names() {
    check_issuer_rights(&preset, preset_genesis_storage(&[], &preset), &[]);
  }
}

fn check_issuer_rights(preset: &str, storage: Storage, wasm: &[u8]) {
  use crate::configs::{
    assets_config::AssetRegistryAccount, governance_config::RuntimeVetoVotePowerProvider,
  };
  use pallet_governance::VetoVotePowerProvider;
  use polkadot_sdk::sp_keyring::Sr25519Keyring;

  let signer = Sr25519Keyring::Alice.pair();
  let alice = crate::AccountId::from(signer.public());
  let veto = primitives::ecosystem::protocol_tokens::VETO_ASSET_ID;
  let demo = 0xF000_0001;
  let registry = AssetRegistryAccount::get();
  assert_ne!(registry, alice);
  let set_team = |id| {
    RuntimeCall::Assets(Call::set_team {
      id,
      issuer: alice.clone().into(),
      admin: alice.clone().into(),
      freezer: alice.clone().into(),
    })
  };
  let mint = |id, amount| {
    RuntimeCall::Assets(Call::mint {
      id,
      amount,
      beneficiary: alice.clone().into(),
    })
  };
  let id = externalities_with_bound_code(storage.clone()).execute_with(|| {
    let id = super::super::asset_registry_integration_tests::assert_preset_assets(preset);
    assert_no_preset_curve_actor_or_pool_output(id);
    id
  });
  let calls = [
    set_team(id),
    mint(id, u128::MAX - 199),
    set_team(veto),
    mint(veto, u128::from(u64::MAX / 7) + 2),
    mint(demo, 1),
  ];
  let signed = calls
    .iter()
    .enumerate()
    .map(|(i, call)| (&signer, u32::try_from(i).unwrap(), call))
    .collect::<Vec<_>>();
  let denied = Err(pallet_assets::Error::<Runtime>::NoPermission.into());
  let results = [denied, denied, denied, denied, Ok(())];
  let parent = parent_header_for(storage.clone(), wasm, 0);
  let authored = author_complete_block_after_with_expected_dispatch(
    storage,
    wasm,
    &parent,
    1,
    UserDemand::ActorOnly,
    &signer,
    0,
    &BTreeMap::new(),
    &signed,
    inherent_data_for(&parent, 1),
    Some(&results),
  );
  check_preset_block(&authored, wasm, &parent, preset, "signed_preset", "issuer");
  let start = authored.block.extrinsics.len() - calls.len();
  externalities_with_bound_code(authored.post_state).execute_with(|| {
    let events = System::events();
    for (offset, expected) in results.iter().enumerate() {
      let _ = signed_receipt(&events, start + offset, &alice, expected);
    }
    assert_no_preset_curve_actor_or_pool_output(id);
    for protected in [id, veto] {
      let class = pallet_assets::Asset::<Runtime>::get(protected).unwrap();
      assert_eq!(class.owner, registry);
      assert_eq!(class.issuer, registry);
      assert_eq!(class.supply, 0);
      assert_eq!(Assets::maybe_balance(protected, &alice), None);
    }
    assert_eq!(RuntimeVetoVotePowerProvider::total_issuance(0), 0);
    assert_eq!(Assets::balance(demo, &alice), (1u128 << 60) + 1);
    assert_eq!(Assets::total_supply(demo), (1u128 << 60) + 1);
    assert_eq!(System::account_nonce(&alice), 5);
  });
}

fn assert_preset_veto_writers(veto: u32) {
  assert_eq!(Assets::total_supply(veto), 0);
  assert_eq!(crate::AssetRegistry::asset_to_location(veto), None);
  assert_ne!(veto & primitives::MASK_TYPE, primitives::TYPE_FOREIGN);
  assert_no_preset_curve_actor_or_pool_output(veto);
}

fn assert_no_preset_curve_actor_or_pool_output(class: u32) {
  use crate::configs::actor_config::ActorsPalletId;
  use polkadot_sdk::sp_runtime::traits::AccountIdConversion;
  use primitives::AssetKind;

  let native = crate::configs::staking_config::NativeStakingAssetId::get();
  assert_ne!(crate::Staking::staked_asset_id(native).unwrap(), class);
  assert_ne!(class, native);
  assert!(
    polkadot_sdk::pallet_asset_conversion::Pools::<Runtime>::iter_values()
      .all(|pool| pool.lp_token != class)
  );
  for token in [AssetKind::Local(class), AssetKind::Foreign(class)] {
    assert!(!pallet_tmc::TokenCurves::<Runtime>::contains_key(token));
  }
  let control: crate::AccountId = ActorsPalletId::get().into_account_truncating();
  assert_eq!(
    Actors::actor_identity_count(),
    REFERENCE_SYSTEM_ACTOR_IDENTITIES
  );
  let mut active = 0;
  for id in 0..u64::from(REFERENCE_SYSTEM_ACTOR_IDENTITIES) {
    let identity = Actors::actor_identity(id).unwrap();
    assert_eq!(identity.actor_class.actor_type(), ActorType::System);
    assert_eq!(identity.owner, control);
    if let Some(contract) = Actors::actor_contract(id) {
      active += 1;
      for step in &contract.steps {
        if let Task::Mint { asset, .. } = &step.task {
          assert_ne!(asset.ledger_key(), AssetKind::Local(class).ledger_key());
        }
      }
    }
  }
  assert_eq!(active, Actors::active_actor_count());
}

#[test]
fn preset_veto_writers_and_zero_power_ballots() {
  for preset in crate::genesis_config_presets::preset_names() {
    check_veto_ballots(&preset, preset_genesis_storage(&[], &preset), &[]);
  }
}

fn check_veto_ballots(preset: &str, mut storage: Storage, wasm: &[u8]) {
  use crate::{Governance, configs::governance_config::StrategicRuntimeUpgradePayload};
  use pallet_governance::{Call as GovCall, ProposalPayloadKind, ProposalVoteKind};
  use polkadot_sdk::{sp_keyring::Sr25519Keyring, sp_runtime::DispatchError};
  use primitives::AssetKind;

  let signer = Sr25519Keyring::Alice.pair();
  let alice = crate::AccountId::from(signer.public());
  let veto = primitives::ecosystem::protocol_tokens::VETO_ASSET_ID;
  let domain = 0;
  let item_id = 134;
  let payload_kind = ProposalPayloadKind::L1RootAction;
  let bytes = StrategicRuntimeUpgradePayload {
    code_hash: H256::repeat_byte(22),
  }
  .encode();
  let payload_hash = BlakeTwo256::hash(&bytes);
  let vote = |vote| {
    RuntimeCall::Governance(GovCall::cast_vote {
      domain,
      item_id,
      vote,
    })
  };
  let mut parent = parent_header_for(storage.clone(), wasm, 0);
  let actor_id = primitives::ecosystem::actor_ids::FEE_SINK_ACTORS_ID;
  let contract = externalities_with_bound_code(storage.clone()).execute_with(|| {
    assert_preset_veto_writers(veto);
    let mut contract = Actors::actor_contract(actor_id).unwrap();
    contract.steps = vec![StepOf::<Runtime> {
      precondition: None,
      task: Task::Mint {
        asset: AssetKind::Local(veto),
        amount: AmountResolution::Fixed(u128::from(u64::MAX / 7) + 2),
      },
      on_error: StepErrorPolicy::AbortCycle,
    }]
    .try_into()
    .unwrap();
    contract
  });
  let denied = Err(DispatchError::BadOrigin);
  let calls = [
    (
      RuntimeCall::Actors(pallet_deos_actors::Call::create_system_actor {
        owner: alice.clone(),
        mutability: Mutability::Mutable,
        contract: Some(contract.clone()),
      }),
      denied,
    ),
    (
      RuntimeCall::Actors(pallet_deos_actors::Call::update_contract { actor_id, contract }),
      Err(pallet_deos_actors::Error::<Runtime>::NotOwner.into()),
    ),
    (
      RuntimeCall::TokenMintingCurve(pallet_tmc::Call::create_curve {
        token_asset: AssetKind::Local(veto),
        foreign_asset: AssetKind::Foreign(0xF000_0001),
        initial_price: 1,
        slope: 0,
      }),
      denied,
    ),
    (
      RuntimeCall::Staking(pallet_staking::Call::register_staking_asset { asset_id: veto }),
      denied,
    ),
    (
      RuntimeCall::Staking(pallet_staking::Call::stake {
        asset_id: 0,
        amount: 1_000,
      }),
      Ok(()),
    ),
    (
      RuntimeCall::Preimage(polkadot_sdk::pallet_preimage::Call::note_preimage {
        bytes: bytes.clone(),
      }),
      Ok(()),
    ),
    (
      RuntimeCall::Governance(GovCall::prepare_payload_admission_witness {
        domain,
        payload_kind,
        payload_hash,
        payload: bytes.clone().try_into().unwrap(),
      }),
      Ok(()),
    ),
    (
      RuntimeCall::Governance(GovCall::submit_signed_proposal {
        domain,
        item_id,
        cadence_mode: pallet_governance::ProposalCadenceMode::Ordinary,
        payload_kind,
        payload_hash,
      }),
      Ok(()),
    ),
    (vote(ProposalVoteKind::Pass), Ok(())),
    (vote(ProposalVoteKind::Veto), Ok(())),
  ];
  for (index, (call, expected)) in calls.iter().enumerate() {
    let nonce = u32::try_from(index).unwrap();
    let number = nonce + 1;
    let authored = author_complete_block_after_with_expected_dispatch(
      storage,
      wasm,
      &parent,
      number,
      UserDemand::ActorOnly,
      &signer,
      nonce,
      &BTreeMap::new(),
      &[(&signer, nonce, call)],
      inherent_data_for(&parent, number),
      Some(std::slice::from_ref(expected)),
    );
    check_preset_block(&authored, wasm, &parent, preset, "signed_preset", "veto");
    let signed_index = authored.block.extrinsics.len() - 1;
    parent = authored.block.header;
    storage = authored.post_state;
    externalities_with_bound_code(storage.clone()).execute_with(|| {
      let records = System::events();
      let (events, _) = signed_receipt(&records, signed_index, &alice, expected);
      assert_eq!(System::account_nonce(&alice), number);
      assert_preset_veto_writers(veto);
      assert_eq!(Governance::vote_power_custody(&alice, veto), None);
      assert_eq!(
        Governance::proposal_urgent_authorized_at(domain, item_id),
        None
      );
      assert!(System::authorized_upgrade().is_none());
      if let RuntimeCall::Governance(GovCall::cast_vote { vote, .. }) = call {
        assert_eq!(
          Governance::proposal_author(domain, item_id),
          Some(alice.clone())
        );
        let votes = Governance::proposal_votes(domain, item_id).unwrap();
        let pass = *vote == ProposalVoteKind::Pass;
        assert_eq!(votes.passes.len(), usize::from(pass));
        assert_eq!(votes.vetoes.len(), usize::from(!pass));
        let ballot = if pass {
          &votes.passes[0]
        } else {
          &votes.vetoes[0]
        };
        assert_eq!(ballot.account, alice);
        assert_eq!((ballot.weight, ballot.raw_power), (0, 0));
        assert_eq!(ballot.exact_backing, None);
        let recorded = events
          .into_iter()
          .filter(|event| {
            matches!(
              event,
              RuntimeEvent::Governance(pallet_governance::Event::ProposalVoteCast { .. })
            )
          })
          .collect::<Vec<_>>();
        assert_eq!(
          recorded,
          [&RuntimeEvent::Governance(
            pallet_governance::Event::ProposalVoteCast {
              domain,
              item_id,
              account: alice.clone(),
              vote: *vote,
              replaced_vote: (!pass).then_some(ProposalVoteKind::Pass),
              vote_epoch: number,
              aye_count: 0,
              nay_count: 0,
              veto_count: u32::from(!pass),
              pass_count: u32::from(pass),
            }
          )]
        );
      }
    });
  }
}

#[cfg(not(feature = "benchmark-authority-scaffolding"))]
#[test]
#[ignore = "requires DEOS_PRODUCTION_WASM with the pinned production digest"]
fn preset_issuer_and_veto_ballots_wasm() {
  assert!(
    !cfg!(feature = "try-runtime"),
    "use default runtime features"
  );
  let wasm = production_wasm();
  check_wasm_presets(&wasm, |preset, storage| {
    check_issuer_rights(preset, storage.clone(), &wasm);
    check_veto_ballots(preset, storage, &wasm);
  });
}

#[test]
fn prepared_supply_growth_changes_signed_pass_authorization() {
  for preset in crate::genesis_config_presets::preset_names() {
    check_prepared_supply_growth(&preset, &preset_genesis_storage(&[], &preset), &[]);
  }
}

// Neither preset has a funded Veto writer. The proposal, direct mints and Alice's
// ballot belong to a synthetic parent. Only Bob's signed Pass is in the block.
fn check_prepared_supply_growth(preset: &str, genesis: &Storage, wasm: &[u8]) {
  use crate::{
    Governance, Preimage,
    configs::governance_config::{
      StrategicRuntimeUpgradePayload, governance_vote_power_custody_account,
    },
  };
  use pallet_governance::{self as g, ProposalVoteKind, U256};
  use polkadot_sdk::{frame_support::traits::fungibles::Mutate, sp_keyring::Sr25519Keyring};

  let signer = Sr25519Keyring::Bob.pair();
  let [alice, bob, charlie] = [
    Sr25519Keyring::Alice,
    Sr25519Keyring::Bob,
    Sr25519Keyring::Charlie,
  ]
  .map(|key| key.to_account_id());
  let asset = primitives::ecosystem::protocol_tokens::VETO_ASSET_ID;
  let (domain, item_id) = (0, 134);
  let cap = u64::MAX / 7;
  let high = u128::from(cap - 1);
  let supply = u128::from(cap) + 2;
  let code_hash = H256::repeat_byte(22);
  let pass = RuntimeCall::Governance(g::Call::cast_vote {
    domain,
    item_id,
    vote: ProposalVoteKind::Pass,
  });
  for (case, grow_after, frozen) in [
    ("growth_before_alice", false, cap - 3),
    ("growth_after_alice", true, cap - 1),
  ] {
    let mut ext = externalities_with_bound_code(genesis.clone());
    let (storage, ordinary) = ext.execute_with(|| {
      System::set_block_number(1);
      assert_eq!(Assets::total_supply(asset), 0);
      let payload = StrategicRuntimeUpgradePayload { code_hash }.encode();
      let hash = BlakeTwo256::hash(&payload);
      assert_ok!(Preimage::note_preimage(
        RuntimeOrigin::signed(alice.clone()),
        payload
      ));
      assert_ok!(Governance::submit_proposal(
        RuntimeOrigin::root(),
        domain,
        item_id,
        alice.clone(),
        g::ProposalCadenceMode::Ordinary,
        g::ProposalPayloadKind::L1RootAction,
        hash,
      ));
      let ordinary = Governance::proposal_timing(domain, item_id)
        .unwrap()
        .ordinary_primary_close_epoch;
      assert_ok!(Assets::mint_into(asset, &alice, high));
      assert_ok!(Assets::mint_into(asset, &bob, 1));
      let grow = || {
        assert_ok!(Assets::mint_into(asset, &bob, 1));
        assert_ok!(Assets::mint_into(asset, &charlie, 1));
      };
      if !grow_after {
        grow();
      }
      assert_ok!(Governance::cast_vote(
        RuntimeOrigin::signed(alice.clone()),
        domain,
        item_id,
        ProposalVoteKind::Pass
      ));
      if grow_after {
        grow();
      }
      let votes = Governance::proposal_votes(domain, item_id).unwrap();
      assert_eq!(votes.passes.len(), 1);
      assert_eq!(votes.passes[0].account, alice);
      assert_eq!(votes.passes[0].raw_power, frozen);
      assert_eq!(votes.passes[0].exact_backing, None);
      assert_eq!(Assets::total_supply(asset), supply);
      assert_eq!(Assets::balance(asset, &bob), 2);
      assert_eq!(Assets::balance(asset, &charlie), 1);
      assert_eq!(
        Governance::proposal_scheduled_maturity_epoch(domain, item_id),
        Some(ordinary)
      );
      assert!(System::authorized_upgrade().is_none());
      assert_eq!(System::account_nonce(&bob), 0);
      (current_top_storage(), ordinary)
    });
    let parent = parent_header_for(storage.clone(), wasm, 1);
    let authored = author_complete_block_after_with_expected_dispatch(
      storage,
      wasm,
      &parent,
      2,
      UserDemand::ActorOnly,
      &signer,
      0,
      &BTreeMap::new(),
      &[(&signer, 0, &pass)],
      inherent_data_for(&parent, 2),
      Some(&[Ok(())]),
    );
    let index = authored.block.extrinsics.len() - 1;
    let header = assert_complete_block_replays_with_aura(&authored);
    assert_eq!(*header.parent_hash(), parent.hash());
    #[cfg(not(feature = "benchmark-authority-scaffolding"))]
    if !wasm.is_empty() {
      let sealed = Block {
        header,
        extrinsics: authored.block.extrinsics,
      };
      guest::Guest::new(wasm).check_signed_block(
        &preset.to_owned(),
        (
          authored.pre_state,
          authored.post_state.clone(),
          &parent,
          sealed,
          authored.inherent_data,
        ),
        index.try_into().unwrap(),
        &bob,
        0,
        &format!("prepared_signed_pass case={case}"),
      );
    }
    externalities_with_bound_code(authored.post_state).execute_with(|| {
      let records = System::events();
      let (events, _) = signed_receipt(&records, index, &bob, &Ok(()));
      assert_eq!(System::account_nonce(&bob), 1);
      assert_eq!(Assets::total_supply(asset), supply);
      assert_eq!(
        Assets::balance(asset, &governance_vote_power_custody_account()),
        supply - 1
      );
      for (holder, amount) in [(&alice, high), (&bob, 2)] {
        assert_eq!(Assets::balance(asset, holder), 0);
        assert_eq!(
          Governance::vote_power_custody(holder, asset)
            .unwrap()
            .amount,
          amount
        );
      }
      assert_eq!(Assets::balance(asset, &charlie), 1);
      assert!(Governance::vote_power_custody(&charlie, asset).is_none());
      let mut urgent = events.into_iter().filter(|event| {
        matches!(
          event,
          RuntimeEvent::Governance(g::Event::ProposalUrgentAuthorized { .. })
        )
      });
      let expected = RuntimeEvent::Governance(g::Event::ProposalUrgentAuthorized {
        domain,
        item_id,
        authorization_epoch: 2,
        pass_weight: U256::from(cap),
        total_protection_supply: U256::from(cap),
      });
      assert_eq!(
        urgent.next(),
        grow_after.then_some(&expected),
        "{preset} {case}"
      );
      assert!(urgent.next().is_none());
      if grow_after {
        assert_eq!(
          Governance::authorized_runtime_upgrade(),
          Some(g::AuthorizedRuntimeUpgrade {
            code_hash,
            check_version: true
          })
        );
        assert!(Governance::proposal_votes(domain, item_id).is_none());
      } else {
        assert!(System::authorized_upgrade().is_none());
        assert_eq!(
          Governance::proposal_scheduled_maturity_epoch(domain, item_id),
          Some(ordinary)
        );
        let votes = Governance::proposal_votes(domain, item_id).unwrap();
        assert_eq!(votes.passes.len(), 2);
        assert_eq!(votes.passes[1].account, bob);
        assert_eq!(votes.passes[1].raw_power, 1);
      }
    });
  }
}

// A prepared System Actor exercises signed control without enabling User creation.
// Its Root installation and initial funding precede the block under test.
fn check_signed_policy_close(preset: &str, storage: Storage, wasm: &[u8], expired_transfer: bool) {
  use pallet_deos_actors::{
    ActorBehaviorMonitors, ActorBehaviorPolicies, ActorContract, FundingSourcePolicy, OnUnfunded,
    SystemSovereignState,
  };
  use polkadot_sdk::sp_keyring::Sr25519Keyring;

  let owner = Sr25519Keyring::Alice.pair();
  let other = Sr25519Keyring::Bob.pair();
  let payers = [&other, &owner].map(|key| crate::AccountId::from(key.public()));
  let custody = 2 * crate::EXISTENTIAL_DEPOSIT;
  let (window, number, reason, credit, case) = if expired_transfer {
    let end = <Runtime as pallet_deos_actors::Config>::MinWindowLength::get();
    (
      Some(ScheduleWindow { start: 1, end }),
      end + 1,
      CloseReason::WindowExpired,
      crate::EXISTENTIAL_DEPOSIT,
      "policy_ingress",
    )
  } else {
    (
      None,
      1,
      CloseReason::OwnerInitiated,
      crate::EXISTENTIAL_DEPOSIT,
      "policy_close",
    )
  };
  let (storage, actor_id, sovereign, before, counts) = externalities_with_bound_code(storage)
    .execute_with(|| {
      System::set_block_number(number - 1);
      let actor_id = Actors::next_actor_id();
      let counts = (Actors::actor_identity_count(), Actors::active_actor_count());
      assert_ok!(Actors::create_system_actor(
        RuntimeOrigin::root(),
        payers[1].clone(),
        Mutability::Mutable,
        Some(ActorContract {
          trigger: Trigger::manual(),
          cooldown_blocks: 0,
          window,
          steps: Default::default(),
          on_unfunded: OnUnfunded::Close,
          close_when: Some(super::super::common::close_when_action_and_normal_cycle()),
          parked_balance_activation: None,
          funding: FundingSourcePolicy::RuntimePolicy,
          auto_close_at_cycle_nonce: None,
        })
      ));
      let sovereign = Actors::sovereign_account_id_system(actor_id);
      assert_eq!(Actors::sovereign_index(&sovereign), Some(actor_id));
      assert!(ActorBehaviorPolicies::<Runtime>::contains_key(actor_id));
      assert!(ActorBehaviorMonitors::<Runtime>::contains_key(actor_id));
      assert_ok!(Balances::transfer_keep_alive(
        RuntimeOrigin::signed(payers[0].clone()),
        sovereign.clone().into(),
        custody
      ));
      assert_eq!(Balances::free_balance(&sovereign), custody);
      let before = payers.each_ref().map(Balances::free_balance);
      (current_top_storage(), actor_id, sovereign, before, counts)
    });

  let close = RuntimeCall::Actors(pallet_deos_actors::Call::close_actor { actor_id });
  let transfer = RuntimeCall::Balances(polkadot_sdk::pallet_balances::Call::transfer_keep_alive {
    dest: sovereign.clone().into(),
    value: credit,
  });
  let mut calls = vec![(&other, 0, &close), (&owner, 0, &transfer)];
  let mut results = vec![
    Err(pallet_deos_actors::Error::<Runtime>::NotOwner.into()),
    Ok(()),
  ];
  if !expired_transfer {
    calls.push((&owner, 1, &close));
    results.push(Ok(()));
  }
  type W = <Runtime as pallet_deos_actors::Config>::WeightInfo;
  let required = W::close_actor().max(W::close_actor_policy_bearing());
  let parent = parent_header_for(storage.clone(), wasm, number - 1);
  let authored = author_complete_block_after_with_expected_dispatch(
    storage,
    wasm,
    &parent,
    number,
    UserDemand::ActorOnly,
    &owner,
    0,
    &BTreeMap::new(),
    &calls,
    inherent_data_for(&parent, number),
    Some(&results),
  );
  check_preset_block(&authored, wasm, &parent, preset, "signed_preset", case);
  let start = authored.block.extrinsics.len() - results.len();
  let signed = &authored.block.extrinsics[start..];
  let limits = <Runtime as polkadot_sdk::frame_system::Config>::BlockWeights::get();
  let mut charged = Weight::zero();
  let mut quotes = Vec::new();
  externalities_with_bound_code(authored.pre_state.clone()).execute_with(|| {
    for (i, xt) in signed.iter().enumerate() {
      let info = xt.get_dispatch_info();
      let len = xt.encoded_size();
      let weight =
        polkadot_sdk::frame_system::extrinsic_pre_dispatch_weight::<Runtime>(&limits, &info, len);
      charged = charged.checked_add(&weight).unwrap();
      let mut settled = info;
      if i == 1 && !expired_transfer {
        settled.extension_weight = settled.extension_weight.checked_sub(&required).unwrap();
      }
      quotes.push(crate::TransactionPayment::compute_fee(
        len.try_into().unwrap(),
        &settled,
        0,
      ));
    }
  });
  assert_eq!(authored.metrics.user_dispatch, charged);
  externalities_with_bound_code(authored.post_state.clone()).execute_with(|| {
    let events = System::events();
    let mut remaining = before;
    for (i, result) in results.iter().enumerate() {
      let payer = usize::from(i != 0);
      let (records, fee) = signed_receipt(&events, start + i, &payers[payer], result);
      remaining[payer] -= fee + if i == 1 { credit } else { 0 };
      assert_eq!(fee, quotes[i]);
      assert_eq!(
        records.contains(&&RuntimeEvent::Actors(Event::ActorClosed {
          actor_id,
          reason
        })),
        i + 1 == results.len()
      );
    }
    for (i, payer) in payers.iter().enumerate() {
      assert_eq!(
        System::account_nonce(payer),
        if i == 0 {
          1
        } else {
          (results.len() - 1) as u32
        }
      );
      assert_eq!(Balances::free_balance(payer), remaining[i]);
    }
    assert!(Actors::actor_identity(actor_id).is_none());
    assert!(Actors::actor_contract(actor_id).is_none());
    assert!(!ActorBehaviorPolicies::<Runtime>::contains_key(actor_id));
    assert!(!ActorBehaviorMonitors::<Runtime>::contains_key(actor_id));
    assert_eq!(
      (Actors::actor_identity_count(), Actors::active_actor_count()),
      counts
    );
    assert_eq!(Actors::sovereign_index(&sovereign), None);
    assert_eq!(
      Actors::system_sovereigns(actor_id),
      Some(SystemSovereignState::Vacant)
    );
    assert_eq!(Balances::free_balance(&sovereign), custody + credit);
  });
  {
    use crate::configs::address_event_ingress::AddressEventIngressExtension;
    use polkadot_sdk::sp_runtime::traits::TransactionExtension;
    let ingress =
      W::transaction_extension_ingress_base().max(W::transaction_extension_ingress_notify());
    assert_eq!(
      AddressEventIngressExtension.weight(&transfer),
      ingress.saturating_add(required)
    );
  }
  for (xt, (_, _, call)) in signed.iter().zip(&calls) {
    if matches!(call, RuntimeCall::Actors(_)) {
      assert_eq!(xt.get_dispatch_info().call_weight, required);
    }
  }
  if expired_transfer && wasm.is_empty() {
    // A discarded block must not leave the credited balance, Close or fee settlement behind.
    externalities_with_bound_code(authored.pre_state.clone()).execute_with(|| {
      let initial = current_top_storage();
      polkadot_sdk::sp_io::storage::start_transaction();
      let mut header = authored.block.header.clone();
      header
        .digest_mut()
        .logs
        .retain(|item| matches!(item, DigestItem::PreRuntime(..)));
      Executive::initialize_block(&header);
      for (index, xt) in authored.block.extrinsics.iter().enumerate() {
        let outcome = Executive::apply_extrinsic(xt.clone()).expect("valid extrinsic");
        assert_eq!(
          outcome,
          if index < start {
            Ok(())
          } else {
            results[index - start]
          }
        );
      }
      assert!(Actors::actor_identity(actor_id).is_none());
      assert_eq!(Balances::free_balance(&sovereign), custody + credit);
      polkadot_sdk::sp_io::storage::rollback_transaction();
      assert_eq!(current_top_storage().top, initial.top);
    });
  }
}

#[test]
fn signed_policy_close_preserves_custody_and_pays_declared_weight() {
  for preset in crate::genesis_config_presets::preset_names() {
    check_signed_policy_close(&preset, preset_genesis_storage(&[], &preset), &[], false);
  }
}

#[test]
fn signed_policy_close_on_expired_transfer_charges_the_ingress_owner() {
  for preset in crate::genesis_config_presets::preset_names() {
    check_signed_policy_close(&preset, preset_genesis_storage(&[], &preset), &[], true);
  }
}

#[cfg(not(feature = "benchmark-authority-scaffolding"))]
#[test]
#[ignore = "requires DEOS_PRODUCTION_WASM with the pinned production digest"]
fn signed_policy_close_wasm() {
  assert!(
    !cfg!(feature = "try-runtime"),
    "use default runtime features"
  );
  let wasm = production_wasm();
  check_wasm_presets(&wasm, |preset, storage| {
    check_signed_policy_close(preset, storage.clone(), &wasm, false);
    check_signed_policy_close(preset, storage, &wasm, true);
  });
}

#[test]
#[ignore = "requires DEOS_ASSETS_DIAGNOSTIC_WASM and DEOS_ASSETS_DIAGNOSTIC_SHA256"]
fn signed_assets_diagnostic_wasm() {
  super::super::common::ensure_artifact_profile().expect("normal artifact profile");
  assert!(
    !cfg!(feature = "try-runtime"),
    "use default runtime features"
  );
  let path = std::path::PathBuf::from(std::env::var_os("DEOS_ASSETS_DIAGNOSTIC_WASM").unwrap());
  assert!(path.is_absolute(), "select an explicit absolute Wasm path");
  let wasm = std::fs::read(&path).unwrap();
  let digest = sha2_256(&wasm)
    .iter()
    .map(|byte| format!("{byte:02x}"))
    .collect::<String>();
  assert_eq!(
    digest,
    std::env::var("DEOS_ASSETS_DIAGNOSTIC_SHA256").unwrap()
  );
  let pvf_output = std::env::var_os("DEOS_ASSETS_DIAGNOSTIC_PVF").map(std::path::PathBuf::from);
  if let Some(output) = &pvf_output {
    assert!(
      output.is_absolute(),
      "select an explicit absolute fixture path"
    );
    std::fs::create_dir(output).expect("new fixture directory");
  }
  for preset in crate::genesis_config_presets::preset_names() {
    let genesis = preset_genesis_storage(&wasm, &preset);
    check_prepared_supply_growth(&preset, &genesis, &wasm);
    let signer = sr25519::Pair::from_seed(&[66; 32]);
    let alice = crate::AccountId::from(signer.public());
    let bob = super::super::common::BOB;
    let empty = super::super::common::CHARLIE;
    let sink = crate::configs::actor_config::ActorFeeRecipient::get();
    let (ordinary, all, retained, blocked, unknown) = (4244, 4245, 4246, 4247, 4248);
    let mut ext = externalities_with_bound_code(genesis);
    let (pre_state, refs, bob_refs, payer_before, sink_before, blocked_before) =
      ext.execute_with(|| {
        assert_ok!(Balances::force_set_balance(
          RuntimeOrigin::root(),
          MultiAddress::Id(alice.clone()),
          1_000_000 * crate::EXISTENTIAL_DEPOSIT,
        ));
        for id in [ordinary, all, retained, blocked] {
          let issuer = if id == blocked { &bob } else { &alice };
          assert_ok!(Assets::force_create(
            RuntimeOrigin::root(),
            id,
            MultiAddress::Id(issuer.clone()),
            true,
            1,
          ));
          for (who, amount) in [(&alice, 100), (&bob, u128::MAX - 100)] {
            assert_ok!(Assets::mint(
              RuntimeOrigin::signed(issuer.clone()),
              id,
              MultiAddress::Id(who.clone()),
              amount,
            ));
          }
          assert_eq!(Assets::total_supply(id), u128::MAX);
        }
        assert_ok!(Assets::block(
          RuntimeOrigin::signed(bob.clone()),
          blocked,
          MultiAddress::Id(bob.clone()),
        ));
        assert!(pallet_assets::Asset::<Runtime>::get(unknown).is_none());
        assert_eq!(System::account_nonce(&alice), 0);
        (
          current_top_storage(),
          System::account(&alice).sufficients,
          System::account(&bob).sufficients,
          Balances::free_balance(&alice),
          Balances::free_balance(&sink),
          [
            pallet_assets::Account::<Runtime>::get(blocked, &alice),
            pallet_assets::Account::<Runtime>::get(blocked, &bob),
          ],
        )
      });
    let dest = || MultiAddress::Id(bob.clone());
    let mint = |id, amount| Call::mint {
      id,
      beneficiary: MultiAddress::Id(empty.clone()),
      amount,
    };
    let burn = |id| Call::burn {
      id,
      who: MultiAddress::Id(alice.clone()),
      amount: 0,
    };
    let transferred = |asset_id, amount| AssetEvent::Transferred {
      asset_id,
      from: alice.clone(),
      to: bob.clone(),
      amount,
    };
    let denied = pallet_assets::Error::<Runtime>::NoPermission.into();
    let missing = pallet_assets::Error::<Runtime>::Unknown.into();
    let cases = [
      (
        Call::transfer {
          id: ordinary,
          target: dest(),
          amount: 100,
        },
        Ok(()),
        Some(transferred(ordinary, 100)),
      ),
      (
        Call::transfer_all {
          id: all,
          dest: dest(),
          keep_alive: false,
        },
        Ok(()),
        Some(transferred(all, 100)),
      ),
      (
        Call::transfer_all {
          id: retained,
          dest: dest(),
          keep_alive: true,
        },
        Ok(()),
        Some(transferred(retained, 99)),
      ),
      (mint(all, 1), Err(ArithmeticError::Overflow.into()), None),
      (
        Call::transfer_all {
          id: blocked,
          dest: dest(),
          keep_alive: false,
        },
        Err(TokenError::Blocked.into()),
        None,
      ),
      (mint(blocked, 0), Err(denied), None),
      (burn(blocked), Err(denied), None),
      (mint(unknown, 0), Err(missing), None),
      (burn(unknown), Err(missing), None),
      (
        mint(retained, 0),
        Ok(()),
        Some(AssetEvent::Issued {
          asset_id: retained,
          owner: empty.clone(),
          amount: 0,
        }),
      ),
      (
        burn(retained),
        Ok(()),
        Some(AssetEvent::Burned {
          asset_id: retained,
          owner: alice.clone(),
          balance: 0,
        }),
      ),
    ];
    let calls = cases
      .iter()
      .map(|(call, _, _)| RuntimeCall::Assets(call.clone()))
      .collect::<Vec<_>>();
    let results = cases
      .iter()
      .map(|(_, result, _)| *result)
      .collect::<Vec<_>>();
    let signed = calls
      .iter()
      .enumerate()
      .map(|(i, call)| (&signer, u32::try_from(i).unwrap(), call))
      .collect::<Vec<_>>();
    let parent = parent_header_for(pre_state.clone(), &wasm, 0);
    let authored = author_complete_block_after_with_expected_dispatch(
      pre_state,
      &wasm,
      &parent,
      1,
      UserDemand::ActorOnly,
      &signer,
      0,
      &BTreeMap::new(),
      &signed,
      inherent_data_for(&parent, 1),
      Some(&results),
    );
    let state_root = *authored.block.header.state_root();
    assert_eq!(
      *parent_header_for(authored.post_state.clone(), &wasm, 1).state_root(),
      state_root
    );
    externalities_with_bound_code(authored.post_state.clone()).execute_with(|| {
      for (id, source, destination) in [
        (ordinary, None, u128::MAX),
        (all, None, u128::MAX),
        (retained, Some(1), u128::MAX - 1),
        (blocked, Some(100), u128::MAX - 100),
      ] {
        assert_eq!(Assets::maybe_balance(id, &alice), source);
        assert_eq!(Assets::balance(id, &bob), destination);
        assert_eq!(Assets::maybe_balance(id, &empty), None);
        assert_eq!(Assets::total_supply(id), u128::MAX);
      }
      assert!(pallet_assets::Asset::<Runtime>::get(unknown).is_none());
      assert_eq!(
        [
          pallet_assets::Account::<Runtime>::get(blocked, &alice),
          pallet_assets::Account::<Runtime>::get(blocked, &bob),
        ],
        blocked_before
      );
      assert_eq!(System::account(&alice).sufficients, refs - 2);
      assert_eq!(System::account(&bob).sufficients, bob_refs);
      assert_eq!(System::account(&empty).sufficients, 0);
      let events = System::events();
      let start = authored.block.extrinsics.len() - cases.len();
      let mut total_fee = 0;
      for (i, (_, result, expected_asset)) in cases.iter().enumerate() {
        let (events, fee) = signed_receipt(&events, start + i, &alice, result);
        let actual_assets = events
          .iter()
          .filter_map(|event| match event {
            RuntimeEvent::Assets(event) => Some(event),
            _ => None,
          })
          .collect::<Vec<_>>();
        assert_eq!(
          actual_assets,
          expected_asset.iter().collect::<Vec<_>>(),
          "asset events for signed call {i}"
        );
        total_fee += fee;
      }
      assert_eq!(
        System::account_nonce(&alice),
        u32::try_from(cases.len()).unwrap()
      );
      assert_eq!(Balances::free_balance(&alice), payer_before - total_fee);
      assert_eq!(Balances::free_balance(&sink), sink_before + total_fee);
    });
    let replay = replay_authored_block(&authored, &wasm, "signed assets");
    assert_eq!(replay.pre_state_root, *parent.state_root());
    println!(
      "signed_assets preset={preset} sha256={digest} calls={} refused={} block={:?} parent={:?} final_root={state_root:?} execution_proof={} verification_compact_proof={} ancestry=prepared",
      cases.len(),
      results.iter().filter(|result| result.is_err()).count(),
      replay.block_hash,
      replay.pre_state_root,
      replay.execution_proof.storage_proof_scale_bytes,
      replay.verification_proof.compact_proof_scale_bytes,
    );
    if let Some(output) = &pvf_output {
      pvf_fixture::export(
        output,
        &preset,
        (
          authored.pre_state,
          authored.post_state,
          &parent,
          authored.block,
          authored.inherent_data,
        ),
      )
      .expect("export the disputed signed calls with their sealed proof and typed expected result");
    }
  }
}
