//! Parent reserve delivery and fee refusal through consecutive complete blocks.

use super::*;
use crate::{
  AssetRegistry, Assets, MessageQueue,
  tests::{
    asset_registry_integration_tests::{assert_demo_collateral, assert_preset_assets},
    common::assert_parent_backing,
  },
};
use cumulus_primitives_parachain_inherent::MessageQueueChain;
use polkadot_sdk::{
  cumulus_pallet_parachain_system::LastDmqMqcHead,
  cumulus_primitives_core::{AggregateMessageOrigin, InboundDownwardMessage},
  frame_support::traits::{QueueFootprintQuery, fungibles::Inspect},
  pallet_message_queue::Event as QueueEvent,
  pallet_xcm::Event as XcmEvent,
  staging_xcm::{VersionedAssets, VersionedXcm, latest::prelude::*},
};

mod credited_head;
mod grant_link;
pub(super) mod overclaim;
pub(crate) mod queue_layers;
mod relay_wire;
mod router_topic;
pub(crate) use relay_wire::{RELAY_SPLIT_PAYLOAD, ROOT_FEE_RETRY_PAYLOAD};
pub(crate) use router_topic::ROUTER_SPLIT_TOPIC;

// The synthetic relay proof must retain the previous head on an empty suffix.
pub(super) fn inherent<'a>(
  parent: &Header,
  number: u32,
  dmq: &mut MessageQueueChain,
  payloads: impl IntoIterator<Item = &'a [u8]>,
) -> InherentData {
  let messages = payloads.into_iter().map(|payload| InboundDownwardMessage {
    sent_at: number,
    msg: payload.to_vec(),
  });
  inherent_with_entries(parent, number, dmq, messages, vec![])
}

fn inherent_with_entries(
  parent: &Header,
  number: u32,
  dmq: &mut MessageQueueChain,
  messages: impl IntoIterator<Item = InboundDownwardMessage>,
  additional_key_values: Vec<(Vec<u8>, Vec<u8>)>,
) -> InherentData {
  let mut data = inherent_data_for(parent, number);
  let mut context = data
    .get_data::<ParachainInherentData>(&INHERENT_IDENTIFIER)
    .unwrap()
    .unwrap();
  for message in messages {
    dmq.extend_downward(&message);
    context.downward_messages.push(message);
  }
  let (root, proof) = RelayStateSproofBuilder {
    para_id: crate::PARACHAIN_ID.into(),
    current_slot: u64::from(number).into(),
    included_para_head: Some(context.validation_data.parent_head.clone()),
    dmq_mqc_head: Some(dmq.head()),
    additional_key_values,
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

fn unpaid() -> Instruction<RuntimeCall> {
  UnpaidExecution {
    weight_limit: Unlimited,
    check_origin: Some(Location::parent()),
  }
}

fn deposit(who: &crate::AccountId) -> Instruction<RuntimeCall> {
  deposit_count(who, 1)
}

fn deposit_count(who: &crate::AccountId, count: u32) -> Instruction<RuntimeCall> {
  DepositAsset {
    assets: AllCounted(count).into(),
    beneficiary: Location::new(
      0,
      [AccountId32 {
        network: None,
        id: who.clone().into(),
      }],
    ),
  }
}

pub(super) fn reserve_deposit(who: &crate::AccountId, amount: u128) -> Xcm<RuntimeCall> {
  Xcm(vec![
    unpaid(),
    ReserveAssetDeposited(reserve(amount)),
    deposit(who),
  ])
}

// Carry the authored state, parent header and downward chain together. The
// inspector observes imported storage after native and optional guest replay.
struct ParentChain<'a> {
  preset: &'a str,
  wasm: &'a [u8],
  storage: Storage,
  parent: Header,
  dmq: MessageQueueChain,
}

impl<'a> ParentChain<'a> {
  fn new(preset: &'a str, storage: Storage, wasm: &'a [u8]) -> Self {
    Self {
      preset,
      wasm,
      parent: parent_header_for(storage.clone(), wasm, 0),
      storage,
      dmq: MessageQueueChain::default(),
    }
  }

  // Consume the pre-state. The caller selects the verified header for a
  // successor, or branches from this common intake without advancing again.
  fn author<'b>(
    &mut self,
    signer: &sr25519::Pair,
    bodies: impl IntoIterator<Item = &'b [u8]>,
  ) -> AuthoredBlock {
    let number = *self.parent.number() + 1;
    let data = inherent(&self.parent, number, &mut self.dmq, bodies);
    self.author_with_data(signer, data)
  }

  fn author_with_data(&mut self, signer: &sr25519::Pair, data: InherentData) -> AuthoredBlock {
    let number = *self.parent.number() + 1;
    author_complete_block_after_with_context(
      core::mem::take(&mut self.storage),
      self.wasm,
      &self.parent,
      number,
      UserDemand::ActorOnly,
      signer,
      0,
      &BTreeMap::new(),
      &[],
      data,
    )
  }

  fn advance_signed(
    &mut self,
    signer: &sr25519::Pair,
    incoming: Option<&[u8]>,
    nonce: crate::Nonce,
    call: RuntimeCall,
    result: polkadot_sdk::sp_runtime::DispatchResult,
    inspect: impl FnOnce(u32),
  ) {
    let number = *self.parent.number() + 1;
    let data = inherent(&self.parent, number, &mut self.dmq, incoming);
    let authored = author_complete_block_after_with_expected_dispatch(
      core::mem::take(&mut self.storage),
      self.wasm,
      &self.parent,
      number,
      UserDemand::ActorOnly,
      signer,
      nonce,
      &BTreeMap::new(),
      &[(signer, nonce, &call)],
      data,
      Some(&[result]),
    );
    if matches!(
      call,
      RuntimeCall::DeosRouter(pallet_deos_router::Call::swap { .. })
    ) && result == Err(polkadot_sdk::sp_runtime::DispatchError::Exhausted)
    {
      grant_link::check_router_rollback(&authored, signer);
    }
    self.accept(authored, "signed Parent competition", |block| {
      let payer = crate::AccountId::from(signer.public());
      let index = block.extrinsics.len() - 1;
      signed_assets::signed_receipt(&System::events(), index, &payer, &result);
      assert_eq!(System::account_nonce(&payer), nonce + 1);
      inspect(number);
    });
  }

  fn advance<'b>(
    &mut self,
    signer: &sr25519::Pair,
    case: &str,
    bodies: impl IntoIterator<Item = &'b [u8]>,
    inspect: impl FnOnce(&Block, H256),
  ) {
    let previous = self.dmq.head();
    let authored = self.author(signer, bodies);
    self.accept(authored, case, |block| inspect(block, previous));
  }

  fn accept(&mut self, authored: AuthoredBlock, case: &str, inspect: impl FnOnce(&Block)) {
    check_custody_block(&authored, self.wasm, &self.parent, self.preset, case);
    let mut post = externalities_with_bound_code(authored.post_state.clone());
    assert_eq!(post.backend.root(), authored.block.header.state_root());
    post.execute_with(|| {
      assert_eq!(LastDmqMqcHead::<Runtime>::get().head(), self.dmq.head());
      inspect(&authored.block);
    });
    self.parent = authored.block.header;
    self.storage = authored.post_state;
  }
}

// The same caller-boundary check runs in the native suite and the production guest replay.
fn replay_pending(preset: &str, storage: Storage, wasm: &[u8], batch: &[&[u8]], case: &str) {
  let signer = sr25519::Pair::from_seed(&[0; 32]);
  let mut chain = ParentChain::new(preset, storage, wasm);
  for number in 1..=3 {
    let incoming = if number == 1 { batch } else { &[] };
    chain.advance(&signer, case, incoming.iter().copied(), |_, _| {
      let id = AssetRegistry::location_to_asset(Location::parent()).unwrap();
      assert_pending(0, batch);
      assert_fee_custody(id, 0, 0);
      assert!(
        !System::events().iter().any(|r| matches!(
          r.event,
          RuntimeEvent::MessageQueue(
            QueueEvent::Processed { .. } | QueueEvent::ProcessingFailed { .. }
          ) | RuntimeEvent::PolkadotXcm(
            XcmEvent::ProcessXcmError { .. }
              | XcmEvent::AssetsTrapped { .. }
              | XcmEvent::AssetsTrapFailed { .. }
          )
        )),
        "{preset} block {number}"
      );
    });
  }
}

fn replay_unpaid_split(preset: &str, storage: Storage, wasm: &[u8]) {
  replay_pending(
    preset,
    storage,
    wasm,
    &[RELAY_SPLIT_PAYLOAD; 2],
    "unpaid split",
  );
}

fn replay_skipped_reserve(preset: &str, storage: Storage, wasm: &[u8]) {
  let recipient = crate::AccountId::new([9; 32]);
  let appendix = Xcm(vec![
    ReserveAssetDeposited(reserve(100)),
    deposit(&recipient),
  ]);
  for (name, fragment) in [
    ("skipped reserve", None),
    (
      "cleared failure",
      Some(SetErrorHandler(Xcm(vec![ClearError]))),
    ),
    ("appendix mint", Some(SetAppendix(appendix))),
  ] {
    let mut steps = vec![unpaid()];
    steps.extend(fragment);
    steps.extend([
      ClaimAsset {
        assets: reserve(100),
        ticket: Location::here(),
      },
      ReserveAssetDeposited(reserve(100)),
      deposit(&recipient),
    ]);
    let payload = VersionedXcm::from(Xcm::<RuntimeCall>(steps)).encode();
    replay_pending(preset, storage.clone(), wasm, &[&payload], name);
  }
}

fn mixed_reserve(recipient: &crate::AccountId, count: u32) -> (Location, Vec<u8>) {
  let other = Location::new(1, [Parachain(2000)]);
  let assets = vec![
    Asset::from((Location::parent(), 100u128)),
    Asset::from((other.clone(), 7u128)),
  ];
  let wire = VersionedXcm::from(Xcm::<RuntimeCall>(vec![
    unpaid(),
    ReserveAssetDeposited(assets.into()),
    deposit_count(recipient, count),
  ]))
  .encode();
  (other, wire)
}

fn replay_mixed_reserve(preset: &str, storage: Storage, wasm: &[u8]) {
  // The named presets bind Parent only. The second mint must undo the first.
  let (_, payload) = mixed_reserve(&crate::AccountId::new([9; 32]), 1);
  replay_pending(preset, storage, wasm, &[&payload], "mixed reserve");
}

fn system_mint_contract(class: u32) -> pallet_deos_actors::ActorContractOf<Runtime> {
  use pallet_deos_actors::{ActorContract, FundingSourcePolicy, OnUnfunded};
  use primitives::AssetKind;
  ActorContract {
    trigger: Trigger::at_time(1),
    cooldown_blocks: 0,
    window: None,
    steps: vec![StepOf::<Runtime> {
      precondition: None,
      task: Task::Mint {
        asset: AssetKind::Foreign(class),
        amount: AmountResolution::Fixed(1),
      },
      on_error: StepErrorPolicy::AbortCycle,
    }]
    .try_into()
    .unwrap(),
    on_unfunded: OnUnfunded::Close,
    close_when: None,
    parked_balance_activation: None,
    funding: FundingSourcePolicy::RuntimePolicy,
    auto_close_at_cycle_nonce: None,
  }
}

fn prepare_system_mint(class: u32, configured: bool) -> (ActorId, crate::AccountId) {
  use polkadot_sdk::sp_keyring::Sr25519Keyring;
  let registry = crate::configs::assets_config::AssetRegistryAccount::get();
  let actor = Actors::next_actor_id();
  let account = Actors::sovereign_account_id_system(actor);
  assert_ne!(account, registry);
  if configured {
    // Prepared authority, not a signed change to the preset.
    assert_ok!(Actors::create_system_actor(
      RuntimeOrigin::root(),
      Sr25519Keyring::Alice.to_account_id(),
      Mutability::Mutable,
      Some(system_mint_contract(class)),
    ));
  }
  (actor, account)
}

#[test]
fn system_mint_competes_with_parent_reserve_without_issuer_rights() {
  use polkadot_sdk::{
    cumulus_pallet_parachain_system::Event as ParaEvent, pallet_assets, sp_keyring::Sr25519Keyring,
  };
  use primitives::AssetKind;

  let signer = Sr25519Keyring::Alice.pair();
  let recipient = crate::AccountId::new([9; 32]);
  let wire = VersionedXcm::from(reserve_deposit(&recipient, u128::MAX)).encode();
  let registry = crate::configs::assets_config::AssetRegistryAccount::get();
  for preset in crate::genesis_config_presets::preset_names() {
    let genesis = preset_genesis_storage(&[], &preset);
    for configured in [false, true] {
      let (storage, class, actor, account) = externalities_with_bound_code(genesis.clone())
        .execute_with(|| {
          let class = assert_preset_assets(&preset);
          let (actor, account) = prepare_system_mint(class, configured);
          (current_top_storage(), class, actor, account)
        });
      let mut chain = ParentChain::new(&preset, storage, &[]);
      for number in 1..=5 {
        let incoming = (number == 3).then_some(wire.as_slice());
        chain.advance(&signer, "Parent mint competition", incoming, |_, _| {
          let details = pallet_assets::Asset::<Runtime>::get(class).unwrap();
          assert_eq!(details.owner, registry);
          assert_eq!(details.issuer, registry);
          assert_eq!(Actors::pending_signal(actor), configured && number == 2);
          let mut intake = false;
          let mut minted = false;
          for record in System::events() {
            match record.event {
              RuntimeEvent::ParachainSystem(ParaEvent::DownwardMessagesProcessed { .. }) => {
                intake = true;
              }
              RuntimeEvent::Actors(Event::MintExecuted {
                actor_id,
                asset,
                amount,
                ..
              }) if actor_id == actor => {
                assert!(intake && !minted);
                assert_eq!((asset, amount), (AssetKind::Foreign(class), 1));
                minted = true;
              }
              _ => (),
            }
          }
          assert_eq!(minted, configured && number == 3);
          let issued = u128::from(configured && number >= 3);
          let paid = !configured && number >= 4;
          let credit = if paid { u128::MAX } else { 0 };
          assert_eq!(Assets::balance(class, &account), issued);
          assert_eq!(Assets::balance(class, &recipient), credit);
          assert_eq!(details.supply, credit + issued);
          assert_parent_backing(class, 0);
          assert_parent_receipt(
            (!configured && number == 4).then(|| BlakeTwo256::hash(&wire)),
            &preset,
            u128::MAX - issued,
            number,
          );
          if number < 3 || paid {
            assert_pending(0, &[]);
          } else {
            assert_pending(0, &[&wire]);
          }
        });
      }
    }
  }
}

// Only the curve is Root-prepared. The caller must submit the swap through Executive.
fn parent_swap(
  class: u32,
  configured: bool,
  recipient: crate::AccountId,
  deadline: u32,
) -> RuntimeCall {
  use primitives::{AssetKind, ecosystem::params::PRECISION};
  let from = AssetKind::Foreign(0xF000_0001);
  let to = AssetKind::Foreign(class);
  if configured {
    assert_ok!(crate::TokenMintingCurve::create_curve(
      RuntimeOrigin::root(),
      to,
      from,
      PRECISION,
      0,
    ));
  }
  RuntimeCall::DeosRouter(pallet_deos_router::Call::swap {
    from,
    to,
    amount_in: PRECISION,
    min_amount_out: 1,
    recipient,
    deadline,
  })
}

#[test]
fn signed_router_mint_competes_only_with_a_parent_output_curve() {
  use crate::configs::{
    assets_config::AssetRegistryAccount, deos_router_config::LiquidityActorAccount,
  };
  use polkadot_sdk::{pallet_assets, sp_keyring::Sr25519Keyring};
  use primitives::{
    AssetKind,
    ecosystem::params::{PRECISION, TMC_USER_ALLOCATION},
  };

  let signer = Sr25519Keyring::Alice.pair();
  let alice = crate::AccountId::from(signer.public());
  let recipient = crate::AccountId::new([9; 32]);
  let demo = 0xF000_0001;
  for preset in crate::genesis_config_presets::preset_names() {
    let genesis = preset_genesis_storage(&[], &preset);
    let (class, output) = externalities_with_bound_code(genesis.clone()).execute_with(|| {
      let class = assert_preset_assets(&preset);
      let fee = crate::DeosRouter::calculate_router_fee(PRECISION);
      assert!(fee > 0 && fee < PRECISION);
      (class, PRECISION - fee)
    });
    let to = AssetKind::Foreign(class);
    // Hold the signed swap fixed across both sides of the remaining issue limit.
    for (configured, extra) in [(false, 1), (true, 0), (true, 1)] {
      let (storage, call) = externalities_with_bound_code(genesis.clone()).execute_with(|| {
        let call = parent_swap(class, configured, alice.clone(), 2);
        (current_top_storage(), call)
      });
      let mut chain = ParentChain::new(&preset, storage, &[]);
      let demand = u128::MAX - output + extra;
      let wire = VersionedXcm::from(reserve_deposit(&recipient, demand)).encode();
      let result = if configured {
        Ok(())
      } else {
        Err(pallet_deos_router::Error::<Runtime>::NoRouteFound.into())
      };
      let issued = if configured { output } else { 0 };
      let user = TMC_USER_ALLOCATION.mul_floor(issued);
      let check = |number| {
        let paid = number >= 2 && (!configured || extra == 0);
        let credit = if paid { demand } else { 0 };
        let details = pallet_assets::Asset::<Runtime>::get(class).unwrap();
        assert_eq!(details.issuer, AssetRegistryAccount::get());
        assert_eq!(details.supply, issued + credit);
        assert_eq!(Assets::balance(class, &recipient), credit);
        assert_eq!(Assets::balance(class, &alice), user);
        let sink = LiquidityActorAccount::get();
        assert_eq!(Assets::balance(class, &sink), issued - user);
        assert_eq!(Assets::balance(demo, &sink), issued);
        assert_eq!(Assets::total_issuance(demo), 1u128 << 60);
        assert_eq!(
          Assets::balance(demo, &alice),
          (1u128 << 60) - PRECISION * u128::from(configured)
        );
        let events = System::events();
        let mut distributions = events.iter().filter_map(|record| match &record.event {
          RuntimeEvent::TokenMintingCurve(event) => Some(event),
          _ => None,
        });
        let distribution = pallet_tmc::Event::ZapAllocationDistributed {
          token_asset: to,
          user_allocation: user,
          zap_allocation: issued - user,
          foreign_amount: issued,
        };
        assert_eq!(
          distributions.next(),
          (configured && number == 1).then_some(&distribution)
        );
        assert_eq!(distributions.next(), None);
        assert_parent_backing(class, 0);
        assert_parent_receipt(
          (paid && number == 2).then(|| BlakeTwo256::hash(&wire)),
          &preset,
          u128::MAX - issued,
          number,
        );
        if paid {
          assert_pending(0, &[]);
        } else {
          assert_pending(0, &[&wire]);
        }
      };
      chain.advance_signed(&signer, Some(&wire), 0, call, result, check);
      for _ in 0..2 {
        chain.advance(&signer, "Parent curve capacity", None, |block, _| {
          check(*block.header.number())
        });
      }
    }
  }
}

#[test]
fn signed_team_change_before_first_link_can_exhaust_pending_mixed_reserve() {
  use crate::tests::common::held;
  use polkadot_sdk::{
    frame_support::{
      storage::{TransactionOutcome, with_transaction},
      traits::ServiceQueues,
    },
    pallet_assets::{self, Call},
    sp_io::storage,
    sp_keyring::Sr25519Keyring,
    sp_runtime::{DispatchError, traits::Dispatchable},
  };
  let owner = Sr25519Keyring::Alice.pair();
  let issuer = Sr25519Keyring::Bob.pair();
  let alice = crate::AccountId::from(owner.public());
  let bob = crate::AccountId::from(issuer.public());
  let recipient = crate::AccountId::new([9; 32]);
  let demo = 0xF000_0001;
  let opening = 1u128 << 60;
  let (other, wire) = mixed_reserve(&recipient, 2);
  let link = RuntimeCall::AssetRegistry(pallet_asset_registry::Call::link_existing_asset {
    location: other.clone(),
    asset_id: demo,
  });
  let mint = |amount| {
    RuntimeCall::Assets(Call::mint {
      id: demo,
      beneficiary: bob.clone().into(),
      amount,
    })
  };
  for preset in crate::genesis_config_presets::preset_names() {
    let genesis = preset_genesis_storage(&[], &preset);
    let relay = externalities_with_bound_code(genesis.clone()).execute_with(|| {
      assert_demo_collateral();
      assert_preset_assets(&preset)
    });
    let mut chain = ParentChain::new(&preset, genesis, &[]);
    let pending = |expected_issuer: &crate::AccountId, minted: u128| {
      let class = pallet_assets::Asset::<Runtime>::get(demo).unwrap();
      assert_eq!(class.owner, alice);
      assert_eq!(&class.issuer, expected_issuer);
      assert_eq!(class.supply, opening + minted);
      assert_eq!(Assets::balance(demo, &alice), opening);
      assert_eq!(Assets::balance(demo, &bob), minted);
      assert_eq!(AssetRegistry::location_to_asset(other.clone()), None);
      assert_eq!(AssetRegistry::asset_to_location(demo), None);
      assert_eq!(Assets::total_issuance(relay), 0);
      assert_parent_backing(relay, 0);
      assert_pending(0, &[&wire]);
      assert_parent_receipt(
        None,
        &preset,
        u128::MAX - class.supply,
        System::block_number(),
      );
    };
    chain.advance_signed(
      &owner,
      Some(&wire),
      0,
      link.clone(),
      Err(DispatchError::BadOrigin),
      |_| pending(&alice, 0),
    );
    chain.advance_signed(
      &issuer,
      None,
      0,
      mint(1),
      Err(pallet_assets::Error::<Runtime>::NoPermission.into()),
      |_| pending(&alice, 0),
    );
    chain.advance_signed(
      &owner,
      None,
      1,
      RuntimeCall::Assets(Call::set_team {
        id: demo,
        issuer: bob.clone().into(),
        admin: alice.clone().into(),
        freezer: alice.clone().into(),
      }),
      Ok(()),
      |_| pending(&bob, 0),
    );

    // Fork the same signed delegation. No registry or supply override in either history.
    for room in [7u128, 6] {
      let mut fork = ParentChain {
        storage: chain.storage.clone(),
        parent: chain.parent.clone(),
        dmq: chain.dmq.clone(),
        ..chain
      };
      let amount = u128::MAX - opening - room;
      fork.advance_signed(&issuer, None, 1, mint(amount), Ok(()), |_| {
        pending(&bob, amount)
      });
      // Only a disposable post-block copy supplies Root. Do not import this as a signed block.
      externalities_with_bound_code(fork.storage).execute_with(|| {
        let before = storage::root(crate::VERSION.state_version());
        with_transaction(|| {
          let class = pallet_assets::Asset::<Runtime>::get(demo).unwrap().encode();
          assert_ok!(link.clone().dispatch(RuntimeOrigin::root()));
          assert_eq!(
            pallet_assets::Asset::<Runtime>::get(demo).unwrap().encode(),
            class
          );
          let paid = room == 7;
          let (parent_credit, demo_credit) = if paid { (100, 7) } else { (0, 0) };
          let linked = storage::root(crate::VERSION.state_version());
          assert_pending(0, &[&wire]);
          type Weights = <Runtime as polkadot_sdk::pallet_message_queue::Config>::WeightInfo;
          let overhead = crate::configs::parent_service::single_head_control::<Weights>();
          for visit in 0..2 {
            let used =
              MessageQueue::service_queues(crate::configs::MessageQueueServiceWeight::get());
            if !paid || visit == 0 {
              assert!(used.all_gt(overhead));
            }
            assert_eq!(AssetRegistry::location_to_asset(other.clone()), Some(demo));
            assert_eq!(AssetRegistry::asset_to_location(demo), Some(other.clone()));
            assert_eq!(Assets::balance(demo, &bob), amount);
            assert_eq!(Assets::balance(demo, &alice), opening);
            assert_eq!(Assets::balance(demo, &recipient), demo_credit);
            assert_eq!(Assets::balance(relay, &recipient), parent_credit);
            assert_eq!(Assets::total_issuance(demo), opening + amount + demo_credit);
            assert_eq!(Assets::total_issuance(relay), parent_credit);
            assert_eq!(held(&Location::parent(), other.clone()), 0);
            assert_parent_backing(relay, 0);
            assert_parent_receipt(paid.then(|| BlakeTwo256::hash(&wire)), &preset, room, 4);
            if paid {
              assert_pending(0, &[]);
            } else {
              assert_pending(0, &[&wire]);
              assert_eq!(storage::root(crate::VERSION.state_version()), linked);
            }
          }
          TransactionOutcome::Rollback(Ok::<_, DispatchError>(()))
        })
        .unwrap();
        assert_eq!(storage::root(crate::VERSION.state_version()), before);
        pending(&bob, amount);
      });
    }
  }
}

#[test]
fn signed_issuer_can_consume_linked_capacity_but_not_preset_parent_room() {
  use crate::tests::common::{create_test_asset, mint_tokens};
  use polkadot_sdk::{frame_support::assert_ok, pallet_assets, sp_keyring::Sr25519Keyring};
  let signer = Sr25519Keyring::Alice.pair();
  let alice = crate::AccountId::from(signer.public());
  let recipient = crate::AccountId::new([9; 32]);
  let linked = primitives::assets::TYPE_FOREIGN | 125;
  let funding = u128::MAX - 7;
  let (other, wire) = mixed_reserve(&recipient, 2);
  for preset in crate::genesis_config_presets::preset_names() {
    let genesis = preset_genesis_storage(&[], &preset);
    let relay =
      externalities_with_bound_code(genesis.clone()).execute_with(|| assert_preset_assets(&preset));
    // With an empty link the entire competing supply must enter through
    // Executive after intake, not through the prepared opening balance.
    for (id, opening) in [(relay, funding), (linked, funding), (linked, 0)] {
      let storage = externalities_with_bound_code(genesis.clone()).execute_with(|| {
        assert_ok!(create_test_asset(linked, &alice));
        if opening != 0 {
          assert_ok!(mint_tokens(linked, &alice, &alice, opening));
        }
        assert_ok!(AssetRegistry::link_existing_asset(
          RuntimeOrigin::root(),
          other.clone(),
          linked
        ));
        assert_eq!(Assets::total_issuance(linked), opening);
        current_top_storage()
      });
      let competes = id == linked;
      let mut chain = ParentChain::new(&preset, storage, &[]);
      let call = RuntimeCall::Assets(pallet_assets::Call::mint {
        id,
        beneficiary: alice.clone().into(),
        amount: funding + 1 - opening,
      });
      let expected = if competes {
        Ok(())
      } else {
        Err(pallet_assets::Error::<Runtime>::NoPermission.into())
      };
      let settle_at = if competes { 5 } else { 2 };
      let check = |number: u32| {
        let issued = funding + u128::from(competes && number < 4);
        let paid = number >= settle_at;
        assert_parent_receipt(
          (number == settle_at).then(|| BlakeTwo256::hash(&wire)),
          &preset,
          u128::MAX - issued,
          number,
        );
        assert_eq!(
          AssetRegistry::location_to_asset(other.clone()),
          Some(linked)
        );
        assert_eq!(
          AssetRegistry::location_to_asset(Location::parent()),
          Some(relay)
        );
        assert_eq!(Assets::balance(linked, &alice), issued);
        assert_eq!(Assets::balance(relay, &alice), 0);
        assert_eq!(Assets::balance(relay, &recipient), 100 * u128::from(paid));
        assert_eq!(Assets::balance(linked, &recipient), 7 * u128::from(paid));
        assert_eq!(Assets::total_issuance(relay), 100 * u128::from(paid));
        assert_eq!(
          Assets::total_issuance(linked),
          issued + 7 * u128::from(paid)
        );
        assert_parent_backing(relay, 0);
        if paid {
          assert_pending(0, &[]);
        } else {
          assert_pending(0, &[&wire]);
        }
      };
      chain.advance_signed(&signer, Some(&wire), 0, call, expected, check);
      for number in 2..=settle_at + 1 {
        if number == 4 {
          // Automatic service has already refused. The burn cannot retroactively
          // settle the page or supply a second copy of the message.
          chain.advance_signed(
            &signer,
            None,
            1,
            RuntimeCall::Assets(pallet_assets::Call::burn {
              id: linked,
              who: alice.clone().into(),
              amount: 1,
            }),
            Ok(()),
            check,
          );
        } else {
          chain.advance(&signer, "linked capacity", None, |block, _| {
            check(*block.header.number())
          });
        }
      }
    }
  }
}

#[test]
fn parent_queue_keeps_a_group_with_an_unbound_second_asset() {
  for preset in crate::genesis_config_presets::preset_names() {
    replay_mixed_reserve(&preset, preset_genesis_storage(&[], &preset), &[]);
  }
}

#[test]
fn parent_queue_keeps_a_reserve_skipped_by_an_unknown_claim() {
  for preset in crate::genesis_config_presets::preset_names() {
    replay_skipped_reserve(&preset, preset_genesis_storage(&[], &preset), &[]);
  }
}

#[test]
fn parent_queue_keeps_both_relay_splits_if_the_trader_skips_principal() {
  for preset in crate::genesis_config_presets::preset_names() {
    replay_unpaid_split(&preset, preset_genesis_storage(&[], &preset), &[]);
  }
}
#[test]
fn parent_deposit_closes_expired_policy_during_initialization() {
  check_parent_policy_expiry(&[0], &[]);
}

#[test]
fn parent_deposit_repairs_surviving_deadline_pages_during_initialization() {
  // The smaller child of 15 moves up from either side of the page boundary.
  for child in [31, 32] {
    let mut offsets = (0..34).collect::<Vec<_>>();
    offsets.swap(31, child);
    let mut repaired = offsets[..33].to_vec();
    for (slot, replacement) in [(0, 1), (1, 3), (3, 7), (7, 15), (15, 31), (child, 33)] {
      repaired[slot] = replacement;
    }
    check_parent_policy_expiry(&offsets, &repaired);
  }
}

#[test]
#[ignore = "large prepared parent: 8,193 distinct Block deadlines per preset; run serially"]
fn parent_deposit_repairs_full_depth_during_initialization() {
  // After popping the sole entry of page 256, slot 8191 is the only depth-13 leaf.
  check_leftmost_parent_expiry(8192);
}

#[test]
#[ignore = "large prepared parent: 8,225 distinct Block deadlines per preset; run serially"]
fn parent_deposit_repairs_max_read_geometry_during_initialization() {
  // Slot 8192 (right sibling) stays at the start of page 256. The tail now
  // occupies page 257 alone and replaces the left sibling at the end of page 255.
  check_leftmost_parent_expiry(8224);
}

fn check_leftmost_parent_expiry(tail: u32) {
  // In ascending order each leftmost child wins. All off-path slots stay fixed.
  let original = (0..=tail).collect::<Vec<_>>();
  let mut repaired = original[..tail as usize].to_vec();
  for level in 0..13 {
    repaired[(1 << level) - 1] = (1 << (level + 1)) - 1;
  }
  repaired[8191] = tail;
  check_parent_policy_expiry(&original, &repaired);
}

#[test]
#[ignore = "large prepared parent: 9,249 distinct Block deadlines per preset; run serially"]
fn parent_deposit_repairs_max_write_geometry_during_initialization() {
  // Swapping siblings preserves heap order but selects slot 8 over 7 at slot 3.
  // The replacement then descends left to the last slot of page 287.
  let mut original = (0..=9248).collect::<Vec<u32>>();
  original.swap(7, 8);
  let mut repaired = original[..9248].to_vec();
  let path = [
    0, 1, 3, 8, 17, 35, 71, 143, 287, 575, 1151, 2303, 4607, 9215,
  ];
  for pair in path.windows(2) {
    repaired[pair[0]] = original[pair[1]];
  }
  repaired[9215] = original[9248];
  check_parent_policy_expiry(&original, &repaired);
}

fn assert_block_index(end: u32, expected: &[u32]) {
  use pallet_deos_actors::{DeadlineIndexPages, DeadlineIndexPositions, WakeupClock, WakeupKey};

  assert_eq!(
    Actors::deadline_index_len(WakeupClock::Block),
    expected.len() as u32
  );
  for (page, offsets) in expected.chunks(32).enumerate() {
    let keys = DeadlineIndexPages::<Runtime>::get(WakeupClock::Block, page as u64).unwrap();
    assert_eq!(keys.len(), offsets.len());
    for (slot, &offset) in offsets.iter().enumerate() {
      let key = WakeupKey::Block(end + 1 + offset);
      assert_eq!(keys[slot], key);
      assert_eq!(
        DeadlineIndexPositions::<Runtime>::get(key),
        Some((32 * page + slot) as u32)
      );
    }
  }
  assert!(!DeadlineIndexPages::<Runtime>::contains_key(
    WakeupClock::Block,
    expected.len().div_ceil(32) as u64
  ));
}

fn check_parent_policy_expiry(original: &[u32], repaired: &[u32]) {
  use crate::tests::common::policy_recipient_contract;
  use pallet_deos_actors::{
    ActorBehaviorMonitors, ActorBehaviorPolicies, DeadlineHandles, DeadlineHeaders,
    DeadlineIndexPositions, DeadlinePages, ServiceNodes, WakeupKey,
  };
  use polkadot_sdk::{
    frame_system::Phase, pallet_assets::Event as AssetEvent, sp_keyring::Sr25519Keyring,
  };

  let end = <Runtime as pallet_deos_actors::Config>::MinWindowLength::get();
  let due = WakeupKey::Block(end + 1);
  let signer = Sr25519Keyring::Alice.pair();
  for preset in crate::genesis_config_presets::preset_names() {
    // Prepared parent, not a reconstruction of preceding blocks or a signed Root dispatch.
    let mut ext = externalities_with_bound_code(preset_genesis_storage(&[], &preset));
    let (storage, class, actor, recipient) = ext.execute_with(|| {
      use pallet_deos_actors::{ActiveActorLimit, Config};

      let class = assert_preset_assets(&preset);
      let count = u32::try_from(original.len()).unwrap();
      assert!(Actors::active_actor_count() + count <= ActiveActorLimit::<Runtime>::get());
      assert!(
        Actors::actor_identity_count() + count <= <Runtime as Config>::MaxActorIdentities::get()
      );
      assert!(
        Actors::system_sovereign_count() + count <= <Runtime as Config>::MaxSystemSovereigns::get()
      );
      System::set_block_number(end - 1);
      prepare_canonical_system_hash_window(end - 1);
      let actor = Actors::next_actor_id();
      for offset in original {
        assert_ok!(Actors::create_system_actor(
          RuntimeOrigin::root(),
          Sr25519Keyring::Alice.to_account_id(),
          Mutability::Mutable,
          Some(policy_recipient_contract(end + offset)),
        ));
      }
      (
        current_top_storage(),
        class,
        actor,
        Actors::sovereign_account_id_system(actor),
      )
    });
    let wire = VersionedXcm::from(Xcm::<RuntimeCall>(vec![
      unpaid(),
      ReserveAssetDeposited(reserve(100)),
      deposit(&recipient),
    ]))
    .encode();
    let mut chain = ParentChain {
      preset: &preset,
      wasm: &[],
      parent: parent_header_for(storage.clone(), &[], end - 1),
      storage,
      dmq: MessageQueueChain::default(),
    };
    assert_construction_parent_matches_state(&mut ext, &chain.parent);
    for delivered in [false, true] {
      let queued = (!delivered).then_some(wire.as_slice());
      chain.advance(&signer, "policy_expiry", queued, |block, previous| {
        assert_eq!(*block.header.number(), end + u32::from(delivered));
        assert_transport(block, previous, queued.as_slice(), end, 0);
        let pending = !delivered;
        assert_eq!(Actors::actor_identity(actor).is_some(), pending);
        assert_eq!(
          Actors::sovereign_index(&recipient),
          pending.then_some(actor)
        );
        assert_eq!(
          ActorBehaviorPolicies::<Runtime>::contains_key(actor),
          pending
        );
        assert_eq!(
          ActorBehaviorMonitors::<Runtime>::contains_key(actor),
          pending
        );
        assert!(!ServiceNodes::<Runtime>::contains_key(actor));
        assert_eq!(
          DeadlineHeaders::<Runtime>::get(due).map(|h| h.count),
          pending.then_some(1)
        );
        assert_eq!(
          DeadlineIndexPositions::<Runtime>::get(due),
          pending.then_some(0)
        );
        if pending {
          let handle = DeadlineHandles::<Runtime>::get(actor).unwrap();
          assert_eq!(handle.actor.actor_id, actor);
          assert_eq!(handle.key, due);
          let page = DeadlinePages::<Runtime>::get(due, handle.page).unwrap();
          assert_eq!(page.entries[usize::from(handle.slot)], Some(handle.actor));
        } else {
          assert!(!DeadlineHandles::<Runtime>::contains_key(actor));
        }
        assert_block_index(end, if pending { original } else { repaired });
        let amount = if delivered { 100 } else { 0 };
        assert_eq!(Assets::total_issuance(class), amount);
        assert_eq!(Assets::balance(class, &recipient), amount);
        assert_parent_backing(class, 0);
        let mut order = Vec::new();
        for record in System::events() {
          let label = match record.event {
            RuntimeEvent::ParachainSystem(
              polkadot_sdk::cumulus_pallet_parachain_system::Event::DownwardMessagesProcessed {
                dmq_head,
                ..
              },
            ) => {
              assert_eq!(record.phase, Phase::ApplyExtrinsic(0));
              assert_eq!(dmq_head, LastDmqMqcHead::<Runtime>::get().head());
              order.push("enqueue");
              continue;
            }
            RuntimeEvent::Assets(AssetEvent::IssuedCredit { asset_id, amount })
              if asset_id == class =>
            {
              assert_eq!(amount, 100);
              "issue"
            }
            RuntimeEvent::Assets(AssetEvent::Deposited {
              asset_id,
              who,
              amount,
            }) if asset_id == class => {
              assert_eq!(who, recipient);
              assert_eq!(amount, 100);
              "deposit"
            }
            RuntimeEvent::Actors(pallet_deos_actors::Event::ActorClosed { actor_id, reason })
              if actor_id == actor =>
            {
              assert_eq!(reason, pallet_deos_actors::CloseReason::WindowExpired);
              "close"
            }
            RuntimeEvent::MessageQueue(QueueEvent::Processed {
              origin,
              id,
              success,
              ..
            }) => {
              assert_eq!(origin, AggregateMessageOrigin::Parent);
              assert_eq!(id, BlakeTwo256::hash(&wire));
              assert!(success);
              "processed"
            }
            RuntimeEvent::MessageQueue(
              QueueEvent::ProcessingFailed { .. } | QueueEvent::OverweightEnqueued { .. },
            )
            | RuntimeEvent::PolkadotXcm(
              XcmEvent::ProcessXcmError { .. } | XcmEvent::AssetsTrapped { .. },
            ) => panic!("unexpected Parent failure"),
            _ => continue,
          };
          assert_eq!(record.phase, Phase::Initialization, "{label}");
          order.push(label);
        }
        if delivered {
          assert_eq!(order, ["issue", "deposit", "close", "processed"]);
        } else {
          assert_eq!(order, ["enqueue"]);
        }
      });
    }
  }
}

fn first_service(preset: &str, storage: Storage, wasm: &[u8]) {
  let relay = Location::parent();
  let recipient = crate::AccountId::new([77; 32]);
  let (id, native) = externalities_with_bound_code(storage.clone()).execute_with(|| {
    assert!(!System::account_exists(&recipient));
    (assert_preset_assets(preset), Balances::total_issuance())
  });
  let deposit = deposit(&recipient);
  let delivery = VersionedXcm::from(Xcm::<RuntimeCall>(vec![
    unpaid(),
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
  let mut chain = ParentChain::new(preset, storage, wasm);
  let messages = [(delivery, Some(true)), (paid, Some(false)), (split, None)];
  // Initialization services the previous item before this block's inherent enqueues the next.
  let mut previous = None;
  for number in 1u32..=4 {
    let next = messages.get(number as usize - 1);
    let payload = next.map(|(msg, _)| msg.as_slice());
    chain.advance(&signer, "service", payload, |_, _| {
      // Single-leg payment refusal traps its entire value. Split refusal keeps
      // both legs and the original destination together on the third page.
      let pending = payload.unwrap_or(&messages[2].0);
      assert_pending((number - 1).min(2), &[pending]);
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
      let refusals = u32::from(number >= 3);
      let refused = number == 3;
      assert_eq!(processed.as_slice(), previous.as_slice());
      assert_eq!(
        errors.as_slice(),
        refused.then_some(XcmError::TooExpensive).as_slice()
      );
      assert_eq!(
        traps.as_slice(),
        refused.then(|| ticket(crate::UNIT)).as_slice()
      );
      assert_parent_backing(id, u128::from(refusals) * crate::UNIT);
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
    previous = next.and_then(|(msg, success)| success.map(|ok| (BlakeTwo256::hash(msg), ok)));
  }
}

fn check_custody_block(
  authored: &AuthoredBlock,
  wasm: &[u8],
  parent: &Header,
  preset: &str,
  case: &str,
) {
  check_preset_block(authored, wasm, parent, preset, "parent_dmp", case);
}

// Synthetic Parent indications exercise the destination, not a funded relay sender.
// The named presets start empty: no local mint, Root call or minimum override.
fn reserve_only_claim(preset: &str, storage: Storage, wasm: &[u8], amount: u128) {
  let relay = Location::parent();
  let who = crate::AccountId::new([77; 32]);
  let assets = reserve(amount);
  let ticket = ticket(amount);
  let incoming = VersionedXcm::from(Xcm::<RuntimeCall>(vec![
    unpaid(),
    ReserveAssetDeposited(assets.clone()),
    Trap(0),
  ]))
  .encode();
  let claim = VersionedXcm::from(Xcm::<RuntimeCall>(vec![
    unpaid(),
    ClaimAsset {
      assets,
      ticket: Location::here(),
    },
    deposit(&who),
  ]))
  .encode();
  let id =
    externalities_with_bound_code(storage.clone()).execute_with(|| assert_preset_assets(preset));
  let mut chain = ParentChain::new(preset, storage, wasm);
  let signer = sr25519::Pair::from_seed(&[0; 32]);
  for payload in [Some(incoming.as_slice()), Some(claim.as_slice()), None] {
    chain.advance(&signer, "claim", payload, |block, _| {
      let number = *block.header.number();
      assert_eq!(AssetRegistry::location_to_asset(relay.clone()), Some(id));
      assert_eq!(AssetRegistry::asset_to_location(id), Some(relay.clone()));
      assert_demo_collateral();
      assert_eq!(
        Assets::total_issuance(id),
        if number == 1 { 0 } else { amount }
      );
      assert_parent_backing(id, if number == 2 { amount } else { 0 });
      assert_eq!(
        Assets::balance(id, &who),
        if number == 3 { amount } else { 0 }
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
        assert_eq!(outcomes, [true]);
        assert_eq!(claimed, [ticket]);
        assert!(errors.is_empty());
      }
    });
  }
}

#[test]
fn reserve_only_claim_delivers_at_the_issuance_boundary() {
  for preset in crate::genesis_config_presets::preset_names() {
    for amount in [100, u128::MAX / 2, u128::MAX / 2 + 1, u128::MAX] {
      let storage = preset_genesis_storage(&[], &preset);
      reserve_only_claim(&preset, storage, &[], amount);
    }
  }
}

fn assert_parent_receipt(expected: Option<H256>, preset: &str, room: u128, number: u32) {
  let mut processed = Vec::new();
  for record in System::events() {
    match record.event {
      RuntimeEvent::MessageQueue(QueueEvent::Processed {
        origin,
        success,
        id,
        ..
      }) => {
        assert_eq!(origin, AggregateMessageOrigin::Parent);
        assert!(success);
        processed.push(id);
      }
      RuntimeEvent::MessageQueue(QueueEvent::ProcessingFailed { .. })
      | RuntimeEvent::PolkadotXcm(
        XcmEvent::ProcessXcmError { .. }
        | XcmEvent::AssetsTrapped { .. }
        | XcmEvent::AssetsTrapFailed { .. },
      ) => {
        panic!("unexpected retired or trapped item for {preset}, room {room}, block {number}")
      }
      _ => (),
    }
  }
  assert_eq!(
    processed,
    expected.as_slice(),
    "{preset} block {number} room {room}"
  );
}

// Reach the boundary through earlier DMP service on an unmodified preset.
// The first transfer of the second item succeeds before issue of its second
// transfer runs out of room. A retry must retain both destinations and amounts.
fn replay_late_reserve(preset: &str, storage: Storage, wasm: &[u8], room: u128) {
  let id =
    externalities_with_bound_code(storage.clone()).execute_with(|| assert_preset_assets(preset));
  let signer = sr25519::Pair::from_seed(&[0; 32]);
  let funded = crate::AccountId::new([76; 32]);
  let first = crate::AccountId::new([77; 32]);
  let second = crate::AccountId::new([78; 32]);
  let initial = u128::MAX - room;
  let funding = VersionedXcm::from(reserve_deposit(&funded, initial)).encode();
  let pair = VersionedXcm::from(Xcm::<RuntimeCall>(vec![
    unpaid(),
    ReserveAssetDeposited(reserve(100)),
    deposit(&first),
    ReserveAssetDeposited(reserve(100)),
    deposit(&second),
  ]))
  .encode();
  let mut chain = ParentChain::new(preset, storage, wasm);
  for body in [Some(funding.as_slice()), Some(pair.as_slice()), None, None] {
    chain.advance(&signer, "late reserve", body, |block, _| {
      let number = *block.header.number();
      let paid = number >= 3 && room == 200;
      let funding_balance = if number >= 2 { initial } else { 0 };
      assert_eq!(Assets::balance(id, &funded), funding_balance);
      for who in [&first, &second] {
        assert_eq!(
          Assets::balance(id, who),
          if paid { 100 } else { 0 },
          "{preset} block {number} room {room} beneficiary {who:?}"
        );
        assert_eq!(System::account(who).sufficients, u32::from(paid));
      }
      assert_eq!(
        Assets::total_issuance(id),
        funding_balance + 200 * u128::from(paid)
      );
      assert_parent_backing(id, 0);
      if number == 1 {
        assert_pending(0, &[&funding]);
      } else if paid {
        assert_pending(1, &[]);
      } else {
        assert_pending(1, &[&pair]);
      }
      let expected = match number {
        2 => Some(BlakeTwo256::hash(&funding)),
        3 if paid => Some(BlakeTwo256::hash(&pair)),
        _ => None,
      };
      assert_parent_receipt(expected, preset, room, number);
      assert_demo_collateral();
    });
  }
}

#[test]
fn parent_late_reserve_keeps_the_complete_item_until_both_credits_fit() {
  for preset in crate::genesis_config_presets::preset_names() {
    for room in [199, 200] {
      replay_late_reserve(&preset, preset_genesis_storage(&[], &preset), &[], room);
    }
  }
}

fn replacement_metadata() -> primitives::assets::CurrencyMetadata {
  primitives::assets::CurrencyMetadata {
    name: b"Replacement".to_vec(),
    symbol: b"NEW".to_vec(),
    decimals: 12,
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
  let metadata = replacement_metadata();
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

// Isolate direct native Root calls from the signed holder and from the migration override.
fn check_root_registry_collisions(
  storage: Storage,
  id: u32,
  demo: u32,
  moved: &Location,
  queued: Option<&[u8]>,
) {
  use pallet_asset_registry::Error;
  use polkadot_sdk::{pallet_assets, sp_io::storage as io_storage, sp_runtime::DispatchError};

  externalities_with_bound_code(storage).execute_with(|| {
    let relay = Location::parent();
    let unused_id = id ^ 1;
    assert!(pallet_assets::Asset::<Runtime>::get(unused_id).is_none());
    assert_eq!(AssetRegistry::asset_to_location(unused_id), None);
    let check = || {
      assert_eq!(AssetRegistry::location_to_asset(relay.clone()), Some(id));
      assert_eq!(AssetRegistry::asset_to_location(id), Some(relay.clone()));
      assert_eq!(AssetRegistry::location_to_asset(moved.clone()), None);
      assert_demo_collateral();
      if let Some(payload) = queued {
        assert_pending(0, &[payload]);
        assert_parent_backing(id, 0);
      } else {
        assert_pending(0, &[]);
        assert_parent_backing(id, 100);
      }
    };
    check();
    let root = io_storage::root(crate::VERSION.state_version());
    let events = System::events();
    let refused = |outcome, error: DispatchError| {
      assert_eq!(outcome, Err(error));
      assert_eq!(io_storage::root(crate::VERSION.state_version()), root);
      assert_eq!(System::events(), events);
      check();
    };
    let origin = RuntimeOrigin::root;
    let register = |location, asset_id| {
      AssetRegistry::register_foreign_asset_with_id(
        origin(),
        location,
        asset_id,
        replacement_metadata(),
        1,
        true,
      )
    };
    let occupied = Error::<Runtime>::AssetAlreadyRegistered.into();
    refused(
      AssetRegistry::register_foreign_asset(
        origin(),
        relay.clone(),
        replacement_metadata(),
        1,
        true,
      ),
      occupied,
    );
    refused(register(relay.clone(), unused_id), occupied);
    refused(
      AssetRegistry::link_existing_asset(origin(), relay.clone(), demo),
      occupied,
    );
    refused(
      register(moved.clone(), id),
      Error::<Runtime>::AssetIdCollision.into(),
    );
    refused(
      AssetRegistry::link_existing_asset(origin(), moved.clone(), id),
      occupied,
    );
    refused(
      AssetRegistry::migrate_location_key(origin(), relay.clone(), moved.clone()),
      DispatchError::BadOrigin,
    );
  });
}

fn check_signed_parent_holder(wasm: &[u8]) {
  use polkadot_sdk::{
    pallet_assets, pallet_transaction_payment::Event as PaymentEvent, sp_keyring::Sr25519Keyring,
  };
  let signer = Sr25519Keyring::Alice.pair();
  let alice = crate::AccountId::from(signer.public());
  let bob = Sr25519Keyring::Bob.to_account_id();
  let relay = Location::parent();
  let moved = Location::new(1, [Parachain(7001)]);
  let demo = 0xF000_0001;
  let payload = VersionedXcm::from(Xcm::<RuntimeCall>(vec![
    unpaid(),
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
    let storage = preset_genesis_storage(wasm, &preset);
    let id =
      externalities_with_bound_code(storage.clone()).execute_with(|| assert_preset_assets(&preset));
    let mut chain = ParentChain::new(&preset, storage, wasm);
    for incoming in [Some(payload.as_slice()), None] {
      chain.advance(&signer, "funding", incoming, |_, _| {});
      if wasm.is_empty() {
        check_root_registry_collisions(chain.storage.clone(), id, demo, &moved, incoming);
      }
    }
    let ParentChain {
      storage,
      parent,
      mut dmq,
      ..
    } = chain;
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
      assert_parent_backing(id, 100);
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
      assert_parent_backing(id, 100);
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
      assert_parent_backing(id, 100);
    });
  }
}

// Each small batch fits one fresh Parent page and drains before the next enqueue.
fn assert_transport(
  block: &Block,
  previous_head: H256,
  queued: &[&[u8]],
  last_sent: u32,
  page_index: u32,
) {
  use polkadot_sdk::cumulus_pallet_parachain_system::{
    Call, LastProcessedDownwardMessage, ProcessedDownwardMessages,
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
  for (message, &body) in full.iter().zip(queued) {
    assert_eq!((message.sent_at, message.msg.as_slice()), (number, body));
    let before = prefix.head();
    prefix.extend_downward(message);
    assert_ne!(prefix.head(), before);
  }
  assert_eq!(LastDmqMqcHead::<Runtime>::get().head(), prefix.head());
  let cursor = LastProcessedDownwardMessage::<Runtime>::get().unwrap();
  assert_eq!((cursor.sent_at, cursor.reverse_idx), (last_sent, 0));
  assert_pending(page_index, queued);
}

pub(super) fn assert_pending(page_index: u32, queued: &[&[u8]]) {
  let queue = MessageQueue::footprint(AggregateMessageOrigin::Parent);
  if queued.is_empty() {
    assert_eq!(queue, Default::default());
    assert!(
      !polkadot_sdk::pallet_message_queue::Pages::<Runtime>::contains_key(
        AggregateMessageOrigin::Parent,
        page_index
      )
    );
  } else {
    let (count, size) = assert_parent_page(page_index, queued, 0);
    assert_eq!(
      (queue.storage.count, queue.storage.size),
      (u64::from(count), u64::from(size))
    );
  }
}

/// Compare the entire heap, including the processed prefix that still occupies its page.
pub(super) fn assert_parent_page(index: u32, bodies: &[&[u8]], processed: usize) -> (u32, u32) {
  use polkadot_sdk::pallet_message_queue::Pages;
  assert!(processed < bodies.len());
  let mut heap = Vec::new();
  let (mut size, mut first, mut last) = (0u32, 0u32, 0u32);
  for (i, body) in bodies.iter().enumerate() {
    last = heap.len().try_into().unwrap();
    let len = u32::try_from(body.len()).unwrap();
    (len, i < processed).encode_to(&mut heap);
    heap.extend_from_slice(body);
    if i == processed {
      first = last;
    }
    if i >= processed {
      size += len;
    }
  }
  let count = u32::try_from(bodies.len() - processed).unwrap();
  let page = Pages::<Runtime>::get(AggregateMessageOrigin::Parent, index).unwrap();
  assert_eq!(
    page.encode(),
    (count, size, processed as u32, first, last, heap).encode(),
    "page {index}"
  );
  (count, size)
}

// Remove only the distinct principal leg. This models an independently
// recoverable fee, not a way to settle any part of a pending relay split.
pub(crate) fn fee_only_payment() -> Vec<u8> {
  let VersionedXcm::V5(mut message) =
    VersionedXcm::<()>::decode_all_with_mem_and_depth_limit(&mut &RELAY_SPLIT_PAYLOAD[..]).unwrap()
  else {
    panic!("expected relay v5 program")
  };
  assert!(matches!(message.0.remove(2), ReserveAssetDeposited(_)));
  VersionedXcm::V5(message).encode()
}

enum FeeService {
  FeeRefused(u8),
  RetryPaid,
  RetryExhausted,
}
use FeeService::{FeeRefused, RetryExhausted, RetryPaid};

pub(crate) const SPLIT_FEE: u128 = 10_000_000_000;

pub(crate) fn assert_fee_custody(id: u32, fees_in: u32, credited: u32) {
  let relay = Location::parent();
  assert_eq!(AssetRegistry::location_to_asset(relay.clone()), Some(id));
  assert_eq!(AssetRegistry::asset_to_location(id), Some(relay));
  let recipient = crate::AccountId::new([9; 32]);
  let delivered = credited != 0;
  let outstanding = SPLIT_FEE * u128::from(fees_in - credited);
  let balance = crate::Assets::balance(id, &recipient);
  let supply = crate::Assets::total_issuance(id);
  assert_parent_backing(id, outstanding);
  assert_eq!(balance, SPLIT_FEE * u128::from(credited));
  assert_eq!(supply, SPLIT_FEE * u128::from(fees_in));
  assert_eq!(balance + outstanding, supply);
  assert_eq!(System::account_exists(&recipient), delivered);
  assert_eq!(
    System::account(&recipient).sufficients,
    u32::from(delivered)
  );
}

pub(super) fn receipts() -> Vec<(AggregateMessageOrigin, H256, bool)> {
  System::events()
    .into_iter()
    .filter_map(|record| match record.event {
      RuntimeEvent::MessageQueue(QueueEvent::Processed {
        origin,
        id,
        success,
        ..
      }) => Some((origin, id, success)),
      RuntimeEvent::MessageQueue(
        QueueEvent::ProcessingFailed { .. } | QueueEvent::OverweightEnqueued { .. },
      ) => panic!("split failed outside the retry contract"),
      _ => None,
    })
    .collect()
}

pub(super) fn with_batch(run: impl FnOnce()) {
  with_stamps(|| crate::configs::with_split_cover(run));
}

fn with_stamps(run: impl FnOnce()) {
  use crate::configs::close_binding::parent_batch::BatchSplits;
  struct Reset;
  impl Drop for Reset {
    fn drop(&mut self) {
      crate::configs::close_binding::DeferHead::reset();
      crate::configs::close_binding::parent_batch::SplitPolicy::reset();
      crate::configs::close_binding::parent_batch::FilterSplitMint::reset();
      crate::configs::close_binding::parent_batch::ProtectRouterSplit::reset();
      crate::configs::close_binding::parent_batch::ProtectActorSplit::reset();
      crate::configs::close_binding::parent_batch::ProtectXcmSplit::reset();
      crate::configs::close_binding::parent_batch::RefusedSplitFee::reset();
      BatchSplits::reset();
    }
  }
  assert!(crate::configs::close_binding::DeferHead::get().is_none());
  assert!(!BatchSplits::get());
  BatchSplits::set(true);
  let _reset = Reset;
  run();
}

#[test]
fn covered_parent_splits_drain_one_per_block_without_resubmission() {
  // One configuration across both presets, all blocks and both authoring and import.
  crate::configs::with_split_cover(replay_covered_splits);
}

fn replay_covered_splits() {
  let signer = sr25519::Pair::from_seed(&[0; 32]);
  let fee_sink = <Runtime as pallet_deos_actors::Config>::FeeSink::get();
  let recipient = crate::AccountId::new([9; 32]);
  let principal = 3_000_000_000_000u128;
  for preset in crate::genesis_config_presets::preset_names() {
    let mut chain = ParentChain::new(&preset, preset_genesis_storage(&[], &preset), &[]);
    for number in 1u32..=4 {
      let batch = [RELAY_SPLIT_PAYLOAD; 2];
      let bodies = if number == 1 { &batch[..] } else { &[] };
      chain.advance(&signer, "covered", bodies.iter().copied(), |_, _| {
        let id = AssetRegistry::location_to_asset(Location::parent()).unwrap();
        let paid = u128::from((number - 1).min(2));
        let queue = MessageQueue::footprint(AggregateMessageOrigin::Parent);
        assert_eq!(u128::from(queue.storage.count), 2 - paid);
        assert_eq!(Assets::balance(id, &recipient), paid * principal);
        assert_eq!(Assets::balance(id, &fee_sink), paid * SPLIT_FEE);
        assert_eq!(Assets::total_issuance(id), paid * (principal + SPLIT_FEE));
        assert_parent_backing(id, 0);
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

fn replay_fee_claims(preset: &polkadot_sdk::sp_genesis_builder::PresetId, steps: &[FeeService]) {
  let wasm = &[];
  let storage = preset_genesis_storage(wasm, preset);
  let relay = Location::parent();
  let (id, native) = externalities_with_bound_code(storage.clone()).execute_with(|| {
    let id = assert_preset_assets(preset);
    assert_fee_custody(id, 0, 0);
    (id, Balances::total_issuance())
  });
  let signer = sr25519::Pair::from_seed(&[0; 32]);
  let mut chain = ParentChain::new(preset, storage, wasm);
  let fee_ticket = ticket(SPLIT_FEE);
  let fee_body = fee_only_payment();
  let fee_id = H256::from_slice(&fee_body[fee_body.len() - 32..]);
  let retry_id = H256::from([42; 32]);
  // Copies in one batch share sent_at as well as the entire pinned body.
  let blocks = steps.iter().flat_map(|step| {
    let (body, copies) = match step {
      FeeRefused(n) => (fee_body.as_slice(), usize::from(*n)),
      RetryPaid | RetryExhausted => (ROOT_FEE_RETRY_PAYLOAD, 1),
    };
    [(Some(body), None, copies), (None, Some(step), copies)]
  });
  let mut fees_in = 0u32;
  let mut credited = 0u32;
  for (payload, service, copies) in blocks {
    let queued = payload.as_slice().repeat(copies);
    chain.advance(
      &signer,
      "fee claims",
      queued.iter().copied(),
      |block, previous_head| {
        let number = *block.header.number();
        let page = (*block.header.number() - 1) / 2;
        assert_transport(block, previous_head, &queued, 2 * page + 1, page);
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
          Some(FeeRefused(n)) => {
            fees_in += u32::from(*n);
            (
              Some((fee_id, false)),
              Some((fee_id, XcmError::TooExpensive)),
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
        let trapped = matches!(service, Some(FeeRefused(_))).then_some(fee_ticket);
        let claimed = matches!(service, Some(RetryPaid)).then_some(fee_ticket);
        assert_eq!(traps, trapped.as_slice().repeat(copies));
        assert_eq!(claims.as_slice(), claimed.as_slice());

        assert_fee_custody(id, fees_in, credited);
        assert_eq!(Balances::total_issuance(), native);
        assert_demo_collateral();
      },
    );
  }
}

fn check_fee_claims(steps: &[FeeService]) {
  for preset in crate::genesis_config_presets::preset_names() {
    replay_fee_claims(&preset, steps);
  }
}

#[test]
fn parent_fee_only_payment_can_be_claimed_once_on_both_named_presets() {
  check_fee_claims(&[FeeRefused(1), RetryPaid, RetryExhausted]);
}

#[test]
fn equal_parent_fees_preserve_the_total_across_identical_retries() {
  // The repeated topic does not select an occurrence. Two credits conserve the
  // aggregate, but the fixture beneficiary is not evidence of entitlement to either.
  check_fee_claims(&[
    FeeRefused(1),
    FeeRefused(1),
    RetryPaid,
    RetryPaid,
    RetryExhausted,
  ]);
  check_fee_claims(&[FeeRefused(2), RetryPaid, RetryPaid, RetryExhausted]);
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
  check_wasm_presets(&wasm, |id, guest| {
    first_service(id, guest.clone(), &wasm);
    replay_unpaid_split(id, guest, &wasm);
  });
}

#[cfg(not(feature = "benchmark-authority-scaffolding"))]
#[test]
#[ignore = "requires DEOS_DIAGNOSTIC_WASM and DEOS_DIAGNOSTIC_WASM_SHA256"]
fn parent_custody_refusals_wasm() {
  let wasm = hash_bound_diagnostic_wasm();
  check_wasm_presets(&wasm, |preset, guest| {
    replay_skipped_reserve(preset, guest.clone(), &wasm);
    replay_mixed_reserve(preset, guest.clone(), &wasm);
    for room in [199, 200] {
      replay_late_reserve(preset, guest.clone(), &wasm, room);
    }
    for amount in [u128::MAX / 2, u128::MAX / 2 + 1, u128::MAX] {
      reserve_only_claim(preset, guest.clone(), &wasm, amount);
      println!("parent_claim preset={preset} amount={amount} retained=false");
    }
  });
  // Both native genesis states above were byte-checked against the guest.
  check_signed_parent_holder(&wasm);
}
