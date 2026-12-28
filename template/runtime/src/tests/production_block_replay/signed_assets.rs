//! Signed Assets controls on native presets and explicitly selected diagnostic Wasm.

use super::*;
use polkadot_sdk::{
  frame_system::{Event as SystemEvent, Phase},
  pallet_assets::{self, Call, Event as AssetEvent},
  pallet_transaction_payment::Event as PaymentEvent,
  sp_io::hashing::sha2_256,
  sp_runtime::{ArithmeticError, TokenError},
};

#[test]
fn preset_issuer_rights_do_not_follow_demo_ownership() {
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
  for preset in crate::genesis_config_presets::preset_names() {
    let storage = preset_genesis_storage(&[], &preset);
    let id = externalities_with_bound_code(storage.clone()).execute_with(|| {
      super::super::asset_registry_integration_tests::assert_preset_assets(&preset)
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
    let parent = parent_header_for(storage.clone(), &[], 0);
    let authored = author_complete_block_after_with_expected_dispatch(
      storage,
      &[],
      &parent,
      1,
      UserDemand::ActorOnly,
      &signer,
      0,
      &BTreeMap::new(),
      &signed,
      inherent_data_for(&parent, 1),
      Some(&[denied, denied, denied, denied, Ok(())]),
    );
    assert_complete_block_replays_natively(&authored, &[]);
    externalities_with_bound_code(authored.post_state).execute_with(|| {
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
}

fn assert_preset_veto_writers(veto: u32) {
  use crate::configs::actor_config::ActorsPalletId;
  use polkadot_sdk::sp_runtime::traits::AccountIdConversion;
  use primitives::AssetKind;

  assert_eq!(Assets::total_supply(veto), 0);
  assert_eq!(crate::AssetRegistry::asset_to_location(veto), None);
  assert_ne!(veto & primitives::MASK_TYPE, primitives::TYPE_FOREIGN);
  assert_ne!(crate::Staking::staked_asset_id(0).unwrap(), veto);
  assert_ne!(veto, 0);
  assert!(
    polkadot_sdk::pallet_asset_conversion::Pools::<Runtime>::iter_values()
      .all(|pool| pool.lp_token != veto)
  );
  for token in [AssetKind::Local(veto), AssetKind::Foreign(veto)] {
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
          assert_ne!(asset.ledger_key(), AssetKind::Local(veto).ledger_key());
        }
      }
    }
  }
  assert_eq!(active, Actors::active_actor_count());
}

#[test]
fn preset_veto_writers_and_zero_power_ballots() {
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
  for preset in crate::genesis_config_presets::preset_names() {
    let mut storage = preset_genesis_storage(&[], &preset);
    let mut parent = parent_header_for(storage.clone(), &[], 0);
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
        &[],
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
      assert_complete_block_replays_natively(&authored, &[]);
      parent = authored.block.header;
      storage = authored.post_state;
      externalities_with_bound_code(storage.clone()).execute_with(|| {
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
        }
      });
    }
  }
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
    let signer = sr25519::Pair::from_seed(&[66; 32]);
    let alice = crate::AccountId::from(signer.public());
    let bob = super::super::common::BOB;
    let empty = super::super::common::CHARLIE;
    let sink = crate::configs::actor_config::ActorFeeRecipient::get();
    let (ordinary, all, retained, blocked, unknown) = (4244, 4245, 4246, 4247, 4248);
    let mut ext = externalities_with_bound_code(preset_genesis_storage(&wasm, &preset));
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
        let phase = Phase::ApplyExtrinsic(u32::try_from(start + i).unwrap());
        let events = events
          .iter()
          .filter(|record| record.phase == phase)
          .map(|record| &record.event)
          .collect::<Vec<_>>();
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
        match (result, events.last().unwrap()) {
          (Ok(()), RuntimeEvent::System(SystemEvent::ExtrinsicSuccess { .. })) => (),
          (
            Err(expected),
            RuntimeEvent::System(SystemEvent::ExtrinsicFailed { dispatch_error, .. }),
          ) => assert_eq!(dispatch_error, expected),
          _ => panic!("missing or incorrect Executive dispatch outcome for signed call {i}"),
        }
        let fees = events
          .iter()
          .filter_map(|event| match event {
            RuntimeEvent::TransactionPayment(PaymentEvent::TransactionFeePaid {
              who,
              actual_fee,
              tip,
            }) => {
              assert_eq!(who, &alice);
              assert_eq!(*tip, 0);
              Some(*actual_fee)
            }
            _ => None,
          })
          .collect::<Vec<_>>();
        assert_eq!(fees.len(), 1, "fee event for signed call {i}");
        assert!(fees[0] > 0);
        total_fee += fees[0];
      }
      assert_eq!(
        System::account_nonce(&alice),
        u32::try_from(cases.len()).unwrap()
      );
      assert_eq!(Balances::free_balance(&alice), payer_before - total_fee);
      assert_eq!(Balances::free_balance(&sink), sink_before + total_fee);
    });
    let replay = super::super::wasm_replay::replay_block(
      authored.pre_state.clone(),
      &wasm,
      &authored.block.encode(),
      &authored.inherent_data,
    )
    .expect("exact Wasm completes the full block and independently replays with only its proof");
    assert_eq!(replay.pre_state_root, *parent.state_root());
    assert_eq!(replay.post_state_root, state_root);
    assert_eq!(replay.block_hash, authored.block.header.hash());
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
