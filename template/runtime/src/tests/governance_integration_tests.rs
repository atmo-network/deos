use super::common::{
  ALICE, BOB, CHARLIE, actor_fee_sink_account, create_test_asset, mint_tokens, new_test_ext,
};
use crate::configs::governance_config::{
  RuntimeProposalPayloadExecutor, RuntimeProposalPayloadPreimageProvider,
  StrategicRuntimeUpgradePayload, TacticalTreasuryInvoicePayload,
};
use crate::{
  Actors, Address, Assets, Balances, DeosRouter, Executive, Governance, Preimage, Runtime,
  RuntimeCall, RuntimeEvent, RuntimeOrigin, Signature, Staking, System, TxExtension,
  UncheckedExtrinsic,
};
use codec::{Decode, Encode, MaxEncodedLen};
use pallet_governance::{ProposalPayloadExecutor, ProposalPayloadPreimageProvider};
use polkadot_sdk::frame_support::__private::metadata::v16::RuntimeMetadataV16;
use polkadot_sdk::frame_support::traits::{
  fungibles::{Inspect as FungiblesInspect, Mutate as FungiblesMutate},
  tokens::Preservation,
};
use polkadot_sdk::frame_support::{assert_noop, assert_ok};
use polkadot_sdk::frame_support::{
  dispatch::GetDispatchInfo,
  traits::{Currency, GetStorageVersion, Hooks, StorageVersion},
};
use polkadot_sdk::frame_system;
use polkadot_sdk::sp_core::{
  Pair, sr25519,
  traits::{ReadRuntimeVersion, ReadRuntimeVersionExt},
};
use polkadot_sdk::sp_externalities::Externalities;
use polkadot_sdk::sp_runtime::{
  MultiAddress, generic, traits::Hash as _, transaction_validity::TransactionSource,
};

#[cfg(not(feature = "runtime-benchmarks"))]
pub(super) mod ordinary_expiry;

struct RejectRuntimeVersionRead;
impl ReadRuntimeVersion for RejectRuntimeVersionRead {
  fn read_runtime_version(
    &self,
    _wasm_code: &[u8],
    _ext: &mut dyn Externalities,
  ) -> Result<Vec<u8>, String> {
    Err("invalid runtime code".into())
  }
}

const PROTOCOL_GOVERNANCE_DOMAIN: u32 = 0;
const TACTICAL_GOVERNANCE_DOMAIN: u32 = primitives::ecosystem::protocol_tokens::BLDR_ASSET_ID;

#[cfg(not(feature = "runtime-benchmarks"))]
#[test]
fn governance_selected_confirm_period_zero_makes_confirm_started_insertion_unreachable() {
  let period: u32 = <<Runtime as pallet_governance::Config>::ProposalConfirmPeriod as polkadot_sdk::frame_support::traits::Get<u32>>::get();
  assert_eq!(period, 0u32);
}

#[cfg(not(feature = "runtime-benchmarks"))]
#[test]
fn production_custodied_voter_death_preserves_ballot_and_natural_unlock() {
  use crate::configs::governance_config::{
    PayloadAdmissionWitnessDeposit, ProposalEnactmentDelay, ProposalOpeningFee,
    RuntimeProposalVoteWeightProvider, governance_vote_power_custody_account,
  };
  use pallet_governance::{
    ProposalCadenceMode, ProposalEnactmentOutcome, ProposalPayloadKind, ProposalPrimaryTrackOption,
    ProposalVoteContext, ProposalVoteKind, ProposalVoteWeightProvider, U256,
  };
  use polkadot_sdk::sp_core::storage::StateVersion;
  let advance = |through| {
    for block in System::block_number() + 1..=through {
      System::set_block_number(block);
      Governance::on_initialize(block);
    }
  };
  let mut ext = new_test_ext();
  ext.state_version = StateVersion::V1;
  ext.execute_with(|| {
    let custody = governance_vote_power_custody_account();
    let pool_account = Staking::pool_account_for(0);
    assert_ne!(BOB, custody);
    assert_ne!(BOB, pool_account);
    for id in pallet_deos_actors::ActorIdentities::<Runtime>::iter_keys() {
      assert_ne!(BOB, Actors::sovereign_account_id_system(id));
    }
    assert!(
      !crate::configs::actor_config::TmctolGenesisSystemActors::native_flow_anchor_accounts()
        .contains(&BOB)
    );
    assert_ok!(create_test_asset(0, &ALICE));
    assert_ok!(Staking::register_staking_asset(RuntimeOrigin::root(), 0));
    assert_ok!(mint_tokens(0, &ALICE, &BOB, 1100));
    assert_ok!(Staking::stake(RuntimeOrigin::signed(BOB), 0, 1000));
    let receipt = Staking::staked_asset_id(0).unwrap();
    for asset in [0, receipt] {
      let details = polkadot_sdk::pallet_assets::Asset::<Runtime>::get(asset).unwrap();
      assert!(details.is_sufficient);
      assert_eq!(details.min_balance, 1);
    }
    let pool = Staking::pool(0).unwrap();
    assert_eq!((pool.total_shares, pool.accounted_balance), (1000, 1000));
    assert_eq!(Assets::balance(0, &pool_account), 1000);
    assert_eq!(Assets::balance(0, &BOB), 100);
    assert_eq!(Assets::balance(receipt, &BOB), 1000);
    assert_eq!(Assets::total_issuance(0), 1100);
    assert_eq!(Assets::total_issuance(receipt), 1000);
    let refs = || {
      let account = System::account(BOB);
      (account.providers, account.consumers, account.sufficients)
    };
    assert_eq!(refs(), (1, 0, 2));
    Governance::on_initialize(1);
    let hash = note_advisory_preimage(ALICE, b"custodied voter legal death");
    let native = Balances::free_balance(BOB);
    let sink = Balances::free_balance(actor_fee_sink_account());
    prepare_payload_witness(BOB, 0, ProposalPayloadKind::Intent, hash);
    assert_eq!(
      Balances::reserved_balance(BOB),
      PayloadAdmissionWitnessDeposit::get()
    );
    assert_ok!(Governance::submit_signed_proposal(
      RuntimeOrigin::signed(BOB),
      0,
      0,
      ProposalCadenceMode::Ordinary,
      ProposalPayloadKind::Intent,
      hash,
    ));
    assert!(
      Governance::payload_admission_witness(hash, (0, ProposalPayloadKind::Intent)).is_none()
    );
    assert_eq!(Balances::reserved_balance(BOB), 0);
    assert_eq!(
      Balances::free_balance(BOB),
      native - ProposalOpeningFee::get()
    );
    assert_eq!(
      Balances::free_balance(actor_fee_sink_account()),
      sink + ProposalOpeningFee::get()
    );
    let timing = Governance::proposal_timing(0, 0).unwrap();
    let open = timing.effective_primary_open_epoch;
    let close = timing.effective_primary_close_epoch;
    let due = close + ProposalEnactmentDelay::get();
    assert_eq!((open, close, due), (43201, 144001, 187201));
    advance(open);
    let context = ProposalVoteContext {
      item_id: 0,
      current_epoch: open,
      submitted_epoch: open,
      maturity_epoch: close,
      vote_epoch: open,
    };
    let power = U256::from(7000u32);
    assert_eq!(
      RuntimeProposalVoteWeightProvider::vote_weight(0, &context, &BOB),
      power
    );
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(BOB),
      0,
      0,
      ProposalVoteKind::Aye
    ));
    let votes = Governance::proposal_votes(0, 0).unwrap();
    assert_eq!(votes.ayes.len(), 1);
    assert_eq!(
      (
        votes.ayes[0].account.clone(),
        votes.ayes[0].weight,
        votes.ayes[0].raw_power
      ),
      (BOB, power, power)
    );
    let frozen_votes = votes.encode();
    let frozen_tally = Governance::proposal_vote_tally(0, 0).unwrap().encode();
    let position = Governance::vote_power_custody(BOB, receipt).unwrap();
    assert_eq!((position.amount, position.lock_until), (1000, due));
    assert_eq!(Governance::governance_lock(BOB).unwrap().lock_until, due);
    assert_eq!(Assets::balance(receipt, &custody), 1000);
    assert_eq!(Assets::balance(receipt, &BOB), 0);
    assert_eq!(refs(), (1, 0, 1));
    let issuance = Balances::total_issuance();
    let alice_base = Assets::balance(0, &ALICE);
    assert_ok!(Assets::transfer(
      RuntimeOrigin::signed(BOB),
      0,
      ALICE.into(),
      100
    ));
    assert_eq!(Assets::balance(0, &ALICE), alice_base + 100);
    assert_eq!(Assets::total_issuance(0), 1100);
    assert_eq!(refs(), (1, 0, 0));
    assert!(!polkadot_sdk::pallet_assets::Account::<Runtime>::contains_key(0, BOB));
    assert!(!polkadot_sdk::pallet_assets::Account::<Runtime>::contains_key(receipt, BOB));
    let data = System::account(BOB).data;
    assert_eq!((data.reserved, data.frozen), (0, 0));
    assert!(polkadot_sdk::pallet_balances::Holds::<Runtime>::get(BOB).is_empty());
    assert!(polkadot_sdk::pallet_balances::Freezes::<Runtime>::get(BOB).is_empty());
    let alice_native = Balances::free_balance(ALICE);
    let drained = Balances::free_balance(BOB);
    let event_start = System::events().len();
    assert_ok!(Balances::transfer_all(
      RuntimeOrigin::signed(BOB),
      ALICE.into(),
      false
    ));
    assert_eq!(Balances::free_balance(ALICE), alice_native + drained);
    assert_eq!(Balances::total_issuance(), issuance);
    assert!(!frame_system::Account::<Runtime>::contains_key(BOB));
    assert_eq!(refs(), (0, 0, 0));
    assert!(
      System::events()[event_start..]
        .iter()
        .any(|record| record.event
          == RuntimeEvent::System(frame_system::Event::KilledAccount { account: BOB }))
    );
    assert_eq!(
      Governance::proposal_votes(0, 0).unwrap().encode(),
      frozen_votes
    );
    assert_eq!(
      Governance::proposal_vote_tally(0, 0).unwrap().encode(),
      frozen_tally
    );
    assert_eq!(
      RuntimeProposalVoteWeightProvider::vote_weight(0, &context, &BOB),
      power
    );
    let economics = || {
      (
        Staking::pool(0),
        [
          BOB,
          ALICE,
          custody.clone(),
          pool_account.clone(),
          actor_fee_sink_account(),
        ]
        .map(|account| {
          (
            System::account(&account),
            Assets::balance(0, &account),
            Assets::balance(receipt, &account),
          )
        }),
        Governance::vote_power_custody(BOB, receipt),
        Governance::governance_lock(BOB),
        Assets::total_issuance(0),
        Assets::total_issuance(receipt),
        Balances::total_issuance(),
      )
        .encode()
    };
    let invariant_ledgers = || {
      (
        [
          BOB,
          ALICE,
          custody.clone(),
          pool_account.clone(),
          actor_fee_sink_account(),
        ]
        .map(|account| (System::account(&account).data, Assets::balance(0, &account))),
        Staking::pool(0),
        Governance::governance_lock(BOB),
        Assets::total_issuance(0),
        Assets::total_issuance(receipt),
        Balances::total_issuance(),
      )
        .encode()
    };
    let original_ledgers = invariant_ledgers();
    let locked_economics = economics();
    let reject_early = || {
      let root = polkadot_sdk::sp_io::storage::root(StateVersion::V1);
      let events = System::events();
      assert_noop!(
        Governance::unlock_vote_power(RuntimeOrigin::signed(BOB), receipt),
        pallet_governance::Error::<Runtime>::VotePowerCustodyLockActive
      );
      assert_eq!(polkadot_sdk::sp_io::storage::root(StateVersion::V1), root);
      assert_eq!(System::events(), events);
      assert_eq!(economics(), locked_economics);
      assert!(!frame_system::Account::<Runtime>::contains_key(BOB));
    };
    reject_early();
    advance(close - 1);
    System::set_block_number(close);
    // Observe exact close before bounded service removes the Active item.
    assert!(pallet_governance::ActiveProposals::<Runtime>::contains_key(
      0, 0
    ));
    assert_eq!(Governance::finalized_proposal_outcome(0, 0), None);
    let events_before = System::events();
    assert_noop!(
      Governance::cast_vote(RuntimeOrigin::signed(ALICE), 0, 0, ProposalVoteKind::Nay),
      pallet_governance::Error::<Runtime>::ProposalPrimaryTrackNotOpen
    );
    assert_eq!(System::events(), events_before);
    assert_eq!(
      Governance::proposal_votes(0, 0).unwrap().encode(),
      frozen_votes
    );
    assert_eq!(economics(), locked_economics);
    Governance::on_initialize(close);
    assert_eq!(
      Governance::finalized_proposal_outcome(0, 0),
      Some(approved_outcome(
        close,
        1,
        ProposalEnactmentOutcome::NotAttempted
      ))
    );
    assert_eq!(
      Governance::proposal_winning_primary_option(0, 0),
      Some(ProposalPrimaryTrackOption::Aye)
    );
    assert!(Governance::proposal_votes(0, 0).is_none());
    assert_eq!(Governance::proposal_pending_enactment_at(0, 0), Some(due));
    assert!(Governance::finalized_proposal_ids(0).contains(&0));
    assert_eq!(
      pallet_governance::PendingEnactments::<Runtime>::get().len(),
      1
    );
    let pending = pallet_governance::PendingEnactments::<Runtime>::get();
    assert_eq!((pending[0].domain, pending[0].item_id), (0, 0));
    assert_eq!(economics(), locked_economics);
    advance(due - 1);
    reject_early();
    advance(due);
    assert_eq!(
      Governance::finalized_proposal_outcome(0, 0),
      Some(approved_outcome(
        close,
        1,
        ProposalEnactmentOutcome::AdvisoryFinalized { epoch: due }
      ))
    );
    assert!(Governance::proposal_pending_enactment_at(0, 0).is_none());
    assert!(pallet_governance::PendingEnactments::<Runtime>::get().is_empty());
    assert!(
      Governance::finalized_proposal(0, 0)
        .unwrap()
        .execution_detail
        .is_none()
    );
    assert_eq!(economics(), locked_economics);
    assert!(!frame_system::Account::<Runtime>::contains_key(BOB));
    assert_ok!(Governance::unlock_vote_power(
      RuntimeOrigin::signed(BOB),
      receipt
    ));
    assert!(Governance::vote_power_custody(BOB, receipt).is_none());
    assert_eq!(invariant_ledgers(), original_ledgers);
    assert_eq!(Assets::balance(receipt, &custody), 0);
    assert_eq!(Assets::balance(receipt, &BOB), 1000);
    assert!(frame_system::Account::<Runtime>::contains_key(BOB));
    assert_eq!(refs(), (0, 0, 1));
    assert_eq!(Balances::free_balance(BOB), 0);
    System::assert_last_event(RuntimeEvent::Governance(
      pallet_governance::Event::VotePowerCustodyReleased {
        account: BOB,
        lock_id: receipt,
        amount: 1000,
      },
    ));
    assert_eq!(Staking::pool(0).unwrap().encode(), pool.encode());
    assert_eq!(Assets::balance(0, &pool_account), 1000);
    assert_eq!(Assets::balance(0, &ALICE), alice_base + 100);
    assert_eq!(Balances::free_balance(ALICE), alice_native + drained);
    assert_eq!(
      Balances::free_balance(actor_fee_sink_account()),
      sink + ProposalOpeningFee::get()
    );
    assert_eq!(
      (
        Assets::total_issuance(0),
        Assets::total_issuance(receipt),
        Balances::total_issuance()
      ),
      (1100, 1000, issuance)
    );
    let root = polkadot_sdk::sp_io::storage::root(StateVersion::V1);
    let released_economics = economics();
    let events = System::events();
    assert_noop!(
      Governance::unlock_vote_power(RuntimeOrigin::signed(BOB), receipt),
      pallet_governance::Error::<Runtime>::VotePowerCustodyNotFound
    );
    assert_eq!(polkadot_sdk::sp_io::storage::root(StateVersion::V1), root);
    assert_eq!(economics(), released_economics);
    assert_eq!(System::events(), events);
  });
}

#[test]
fn governance_0_7_22_storage_schema_is_a_fresh_genesis_baseline() {
  new_test_ext().execute_with(|| {
    let baseline = StorageVersion::new(4);
    assert_eq!(Governance::in_code_storage_version(), baseline);
    assert_eq!(Governance::on_chain_storage_version(), baseline);
  });
}

pub(super) fn approved_outcome(
  approved_epoch: u32,
  winner_count: u32,
  enactment: pallet_governance::ProposalEnactmentOutcome<u32>,
) -> pallet_governance::FinalizedProposalOutcome<u32> {
  pallet_governance::FinalizedProposalOutcome::Approved {
    approval: pallet_governance::ProposalApproval {
      approved_epoch,
      winner_count,
    },
    enactment,
  }
}

fn submit_root_action_proposal(item_id: u32, payload_hash: crate::Hash) {
  assert_ok!(Governance::submit_proposal(
    RuntimeOrigin::root(),
    PROTOCOL_GOVERNANCE_DOMAIN,
    item_id,
    ALICE,
    pallet_governance::ProposalCadenceMode::Ordinary,
    pallet_governance::ProposalPayloadKind::L1RootAction,
    payload_hash,
  ));
}

fn advisory_preimage_bytes(summary: &[u8]) -> Vec<u8> {
  (
    Option::<crate::Hash>::None,
    summary.to_vec(),
    Option::<Vec<u8>>::None,
  )
    .encode()
}

fn note_advisory_preimage(signer: crate::AccountId, summary: &[u8]) -> crate::Hash {
  let payload = advisory_preimage_bytes(summary);
  let hash = <Runtime as frame_system::Config>::Hashing::hash(&payload);
  assert_ok!(Preimage::note_preimage(
    RuntimeOrigin::signed(signer),
    payload
  ));
  hash
}

/// Data-only packet for the two-domain Intent cleanup chronology. No signing or dispatch.
pub(super) fn same_expiry_signed_intent_packet() -> [RuntimeCall; 5] {
  use pallet_governance::{ProposalCadenceMode, ProposalPayloadKind};
  let preimage = advisory_preimage_bytes(b"same expiry domains");
  let payload_hash = <Runtime as frame_system::Config>::Hashing::hash(&preimage);
  let payload: pallet_governance::ProposalPayloadBytesOf<Runtime> = preimage
    .clone()
    .try_into()
    .expect("fixed advisory payload fits the runtime bound");
  let witness = |domain| {
    RuntimeCall::Governance(pallet_governance::Call::prepare_payload_admission_witness {
      domain,
      payload_kind: ProposalPayloadKind::Intent,
      payload_hash,
      payload: payload.clone(),
    })
  };
  let submit = |domain| {
    RuntimeCall::Governance(pallet_governance::Call::submit_signed_proposal {
      domain,
      item_id: 110,
      cadence_mode: ProposalCadenceMode::Ordinary,
      payload_kind: ProposalPayloadKind::Intent,
      payload_hash,
    })
  };
  [
    RuntimeCall::Preimage(polkadot_sdk::pallet_preimage::Call::note_preimage { bytes: preimage }),
    witness(101),
    submit(101),
    witness(102),
    submit(102),
  ]
}

#[test]
fn same_expiry_signed_intent_packet_has_exact_codec_without_state() {
  // Intentionally no Externalities: packet construction must not repair or read runtime state.
  let payload = advisory_preimage_bytes(b"same expiry domains");
  let mut expected_payload = vec![0, 19 << 2];
  expected_payload.extend_from_slice(b"same expiry domains");
  expected_payload.push(0);
  assert_eq!(payload, expected_payload);
  assert_eq!(payload.len(), 22);
  let hash = <Runtime as frame_system::Config>::Hashing::hash(&payload);
  assert_eq!(
    format!("{hash:x}"),
    "9d987885cf7efc3014333ef6cc9d88bd36c0e3c2d2e177464f1c5085a8ef0a52"
  );
  let packet = same_expiry_signed_intent_packet();
  let mut expected_note = vec![45, 0, 22 << 2];
  expected_note.extend_from_slice(&payload);
  assert_eq!(packet[0].encode(), expected_note);
  for (index, domain) in [(1usize, 101u32), (3, 102)] {
    let mut witness = vec![44, 11];
    witness.extend_from_slice(&domain.to_le_bytes());
    witness.push(3);
    witness.extend_from_slice(hash.as_bytes());
    witness.push(22 << 2);
    witness.extend_from_slice(&payload);
    assert_eq!(packet[index].encode(), witness);
    let mut submit = vec![44, 3];
    submit.extend_from_slice(&domain.to_le_bytes());
    submit.extend_from_slice(&110u32.to_le_bytes());
    submit.extend_from_slice(&[0, 3]);
    submit.extend_from_slice(hash.as_bytes());
    assert_eq!(packet[index + 1].encode(), submit);
  }
  assert_eq!(
    packet.each_ref().map(Encode::encoded_size),
    [25, 62, 44, 62, 44]
  );
}

fn invoice_cid() -> pallet_governance::CidBytesOf<Runtime> {
  let digest = cid::multihash::Multihash::<64>::wrap(0x12, &[7u8; 32]).unwrap();
  cid::Cid::new_v1(0x55, digest)
    .to_string()
    .into_bytes()
    .try_into()
    .unwrap()
}

fn invoice_treasury() -> crate::AccountId {
  Actors::sovereign_account_id_system(primitives::ecosystem::actor_ids::BLDR_TREASURY_ACTORS_ID)
}

fn note_treasury_preimage(signer: crate::AccountId) -> crate::Hash {
  let payload = TacticalTreasuryInvoicePayload {
    beneficiary: signer.clone(),
    payout_asset: TACTICAL_GOVERNANCE_DOMAIN,
    base_amount: 1,
    invoice_cid: invoice_cid(),
    treasury_account: invoice_treasury(),
  }
  .encode();
  let hash = <Runtime as frame_system::Config>::Hashing::hash(&payload);
  assert_ok!(Preimage::note_preimage(
    RuntimeOrigin::signed(signer),
    payload
  ));
  hash
}

fn prepare_payload_witness(
  signer: crate::AccountId,
  domain: u32,
  payload_kind: pallet_governance::ProposalPayloadKind,
  payload_hash: crate::Hash,
) {
  use polkadot_sdk::frame_support::traits::PreimageProvider;
  let payload = <Preimage as PreimageProvider<crate::Hash>>::get_preimage(&payload_hash)
    .expect("witness preparation requires the exact noted payload bytes");
  let payload = pallet_governance::ProposalPayloadBytesOf::<Runtime>::try_from(payload)
    .expect("runtime test payload must fit the Governance call bound");
  assert_ok!(Governance::prepare_payload_admission_witness(
    RuntimeOrigin::signed(signer),
    domain,
    payload_kind,
    payload_hash,
    payload,
  ));
}

fn signed_extrinsic(
  signer: &sr25519::Pair,
  nonce: crate::Nonce,
  call: RuntimeCall,
) -> UncheckedExtrinsic {
  let now = System::block_number();
  if !Actors::block_resource_state().is_some_and(|state| state.ensure_block(now).is_ok()) {
    let _ = Actors::on_initialize(now);
  }
  let tx_ext = TxExtension::new((
    polkadot_sdk::frame_system::AuthorizeCall::<Runtime>::new(),
    polkadot_sdk::frame_system::CheckNonZeroSender::<Runtime>::new(),
    polkadot_sdk::frame_system::CheckSpecVersion::<Runtime>::new(),
    polkadot_sdk::frame_system::CheckTxVersion::<Runtime>::new(),
    polkadot_sdk::frame_system::CheckGenesis::<Runtime>::new(),
    polkadot_sdk::frame_system::CheckEra::<Runtime>::from(generic::Era::Immortal),
    polkadot_sdk::frame_system::CheckNonce::<Runtime>::from(nonce),
    polkadot_sdk::frame_system::CheckWeight::<Runtime>::new(),
    (
      crate::configs::resource_meter::BlockResourceMeterExtension,
      crate::configs::address_event_ingress::AddressEventIngressExtension,
    ),
    polkadot_sdk::pallet_transaction_payment::ChargeTransactionPayment::<Runtime>::from(0),
    polkadot_sdk::frame_metadata_hash_extension::CheckMetadataHash::<Runtime>::new(false),
  ));
  let payload =
    generic::SignedPayload::new(call.clone(), tx_ext.clone()).expect("signed payload must encode");
  let signature = payload.using_encoded(|encoded| signer.sign(encoded));
  UncheckedExtrinsic::new_signed(
    call,
    Address::Id(crate::AccountId::from(signer.public())),
    Signature::Sr25519(signature),
    tx_ext,
  )
}

fn service_pending_enactment(domain: u32, item_id: u32) {
  let enactment_epoch =
    pallet_governance::ProposalPendingEnactmentAt::<Runtime>::get(domain, item_id)
      .expect("proposal must schedule pending enactment");
  pallet_governance::LastProcessedEpoch::<Runtime>::put(enactment_epoch.saturating_sub(1));
  System::set_block_number(enactment_epoch);
  Governance::on_initialize(enactment_epoch);
}

fn ordinary_primary_open_epoch() -> u32 {
  crate::configs::governance_config::ProposalLeadInPeriod::get().saturating_add(1)
}

fn ordinary_enactment_epoch(approved_epoch: u32) -> u32 {
  approved_epoch.saturating_add(crate::configs::governance_config::ProposalEnactmentDelay::get())
}

fn advance_to_primary_open() -> u32 {
  let primary_open_epoch = ordinary_primary_open_epoch();
  System::set_block_number(primary_open_epoch);
  primary_open_epoch
}

fn resolve_root_action_proposal(item_id: u32) {
  let winners = polkadot_sdk::frame_support::BoundedVec::try_from(vec![ALICE])
    .expect("proposal winners must fit runtime bound");
  assert_ok!(Governance::resolve_proposal(
    RuntimeOrigin::root(),
    PROTOCOL_GOVERNANCE_DOMAIN,
    item_id,
    winners,
  ));
  service_pending_enactment(PROTOCOL_GOVERNANCE_DOMAIN, item_id);
}

#[test]
fn governance_epoch_catch_up_services_one_chronological_epoch_per_runtime_block() {
  new_test_ext().execute_with(|| {
    type GovernanceWeights = crate::weights::pallet_governance::SubstrateWeight<Runtime>;
    let one_empty_epoch =
      <GovernanceWeights as pallet_governance::WeightInfo>::service_epoch_catch_up();
    let maximum_block = crate::configs::RuntimeBlockWeights::get().max_block;
    // Declared coefficients only: pending service now adds to every historical branch.
    // Physical qualification of the changed owners remains a separate gate.
    let pending =
      <GovernanceWeights as pallet_governance::WeightInfo>::service_pending_enactments(4);
    for branch in [
      one_empty_epoch.saturating_add(pending).saturating_add(
        <GovernanceWeights as pallet_governance::WeightInfo>::service_maturing_proposals(3),
      ),
      one_empty_epoch.saturating_add(pending),
      one_empty_epoch.saturating_add(pending).saturating_add(
        <GovernanceWeights as pallet_governance::WeightInfo>::service_finalized_proposal_outcomes(
          1024,
        ),
      ),
      one_empty_epoch.saturating_add(pending).saturating_add(
        <GovernanceWeights as pallet_governance::WeightInfo>::service_expiring_accounts(512),
      ),
    ] {
      assert!(
        branch.all_lte(maximum_block),
        "governance epoch service branch {branch:?} exceeds {maximum_block:?}"
      );
    }

    System::set_block_number(20);
    Governance::on_initialize(20);
    assert_eq!(pallet_governance::LastProcessedEpoch::<Runtime>::get(), 1);
    for expected in 2..=20 {
      Governance::on_initialize(20);
      assert_eq!(
        pallet_governance::LastProcessedEpoch::<Runtime>::get(),
        expected
      );
    }
  });
}

#[test]
fn governance_payload_execution_authority_inventory_is_closed() {
  new_test_ext().execute_with(|| {
    let cases = [
      (
        PROTOCOL_GOVERNANCE_DOMAIN,
        90,
        pallet_governance::ProposalPayloadKind::L1RootAction,
        pallet_governance::ProposalExecutionAuthority::Root,
      ),
      (
        TACTICAL_GOVERNANCE_DOMAIN,
        91,
        pallet_governance::ProposalPayloadKind::L2TreasurySpend,
        pallet_governance::ProposalExecutionAuthority::DomainTreasury,
      ),
      (
        TACTICAL_GOVERNANCE_DOMAIN,
        92,
        pallet_governance::ProposalPayloadKind::L2ParameterChange,
        pallet_governance::ProposalExecutionAuthority::DomainParameters,
      ),
      (
        PROTOCOL_GOVERNANCE_DOMAIN,
        93,
        pallet_governance::ProposalPayloadKind::Intent,
        pallet_governance::ProposalExecutionAuthority::NonExecutable,
      ),
      (
        TACTICAL_GOVERNANCE_DOMAIN,
        94,
        pallet_governance::ProposalPayloadKind::L2SignalToL1,
        pallet_governance::ProposalExecutionAuthority::NonExecutable,
      ),
    ];
    for (domain, item_id, payload_kind, authority) in cases {
      System::set_block_number(item_id - 89);
      assert_ok!(Governance::submit_proposal(
        RuntimeOrigin::root(),
        domain,
        item_id,
        ALICE,
        pallet_governance::ProposalCadenceMode::Ordinary,
        payload_kind,
        crate::Hash::repeat_byte(item_id as u8),
      ));
      assert_eq!(
        Governance::proposal_execution_authority(domain, item_id),
        Some(authority),
      );
    }
  });
}

#[test]
fn governance_executor_preflight_never_reads_rejected_byte_values() {
  use pallet_governance::{ProposalExecutionFailureReason as Failure, ProposalPayloadKind as Kind};
  use polkadot_sdk::frame_support::storage::StoragePrefixedMap;
  use polkadot_sdk::{pallet_preimage, sp_core::Blake2Hasher, sp_trie::recorder::Recorder};
  let value_prefix = pallet_preimage::PreimageFor::<Runtime>::final_prefix();
  let root = || polkadot_sdk::sp_io::storage::root(polkadot_sdk::sp_runtime::StateVersion::V1);
  let record = |ext: &mut polkadot_sdk::sp_io::TestExternalities, domain, kind, hash| {
    let recorder = Recorder::<Blake2Hasher>::default();
    let error = ext.execute_with_recorder(recorder.clone(), || {
      RuntimeProposalPayloadExecutor::execute(domain, 100, kind, hash).err()
    });
    let keys = recorder
      .recorded_keys()
      .into_values()
      .flat_map(|keys| keys.into_keys())
      .map(|key| key.as_ref().to_vec())
      .collect::<std::collections::BTreeSet<_>>();
    (error, keys)
  };
  for (kind, domain) in [
    (Kind::L1RootAction, PROTOCOL_GOVERNANCE_DOMAIN),
    (Kind::L2ParameterChange, PROTOCOL_GOVERNANCE_DOMAIN),
    (Kind::L2TreasurySpend, TACTICAL_GOVERNANCE_DOMAIN),
  ] {
    for wrong_domain in [false, true] {
      let mut ext = new_test_ext();
      let (hash, before) = ext.execute_with(|| {
        let ceiling =
          RuntimeProposalPayloadPreimageProvider::payload_length_ceiling(domain, kind).unwrap();
        let bytes = vec![0; ceiling as usize + 1];
        let hash = <Runtime as frame_system::Config>::Hashing::hash(&bytes);
        assert_ok!(Preimage::note_preimage(RuntimeOrigin::signed(ALICE), bytes));
        (hash, root())
      });
      ext.commit_all().unwrap();
      let selected_domain = if wrong_domain {
        if domain == PROTOCOL_GOVERNANCE_DOMAIN {
          TACTICAL_GOVERNANCE_DOMAIN
        } else {
          PROTOCOL_GOVERNANCE_DOMAIN
        }
      } else {
        domain
      };
      let (error, keys) = record(&mut ext, selected_domain, kind, hash);
      assert_eq!(
        error,
        Some(if wrong_domain {
          Failure::UnsupportedDomain
        } else {
          Failure::InvalidPreimage
        })
      );
      assert!(keys.contains(&pallet_preimage::RequestStatusFor::<Runtime>::hashed_key_for(hash)));
      assert!(
        keys.iter().all(|key| !key.starts_with(&value_prefix)),
        "preflight must not read rejected preimage value: kind={kind:?}, wrong_domain={wrong_domain}"
      );
      ext.execute_with(|| assert_eq!(root(), before));
    }
  }
  for kind in [Kind::L1RootAction, Kind::Intent, Kind::L2SignalToL1] {
    let mut ext = new_test_ext();
    let (hash, before) = ext.execute_with(|| {
      let bytes = vec![0; pallet_preimage::MAX_SIZE as usize];
      let hash = <Runtime as frame_system::Config>::Hashing::hash(&bytes);
      assert_ok!(Preimage::note_preimage(RuntimeOrigin::signed(ALICE), bytes));
      (hash, root())
    });
    ext.commit_all().unwrap();
    let (error, keys) = record(&mut ext, PROTOCOL_GOVERNANCE_DOMAIN, kind, hash);
    assert_eq!(
      error,
      Some(if kind == Kind::L1RootAction {
        Failure::InvalidPreimage
      } else {
        Failure::UnsupportedCall
      })
    );
    assert!(keys.iter().all(|key| !key.starts_with(&value_prefix)));
    ext.execute_with(|| assert_eq!(root(), before));
  }
  for requested in [false, true] {
    for (kind, domain) in [
      (Kind::L1RootAction, PROTOCOL_GOVERNANCE_DOMAIN),
      (Kind::L1RootAction, TACTICAL_GOVERNANCE_DOMAIN),
      (Kind::Intent, PROTOCOL_GOVERNANCE_DOMAIN),
    ] {
      let mut ext = new_test_ext();
      let hash = crate::Hash::repeat_byte(77);
      let before = ext.execute_with(|| {
        if requested {
          assert_ok!(Preimage::request_preimage(RuntimeOrigin::root(), hash));
        }
        root()
      });
      ext.commit_all().unwrap();
      let (error, keys) = record(&mut ext, domain, kind, hash);
      assert_eq!(error, Some(Failure::MissingPreimage));
      assert!(keys.iter().all(|key| !key.starts_with(&value_prefix)));
      ext.execute_with(|| assert_eq!(root(), before));
    }
  }
  let mut ext = new_test_ext();
  let target = crate::Hash::repeat_byte(7);
  let hash = ext.execute_with(|| {
    let bytes = StrategicRuntimeUpgradePayload { code_hash: target }.encode();
    let hash = <Runtime as frame_system::Config>::Hashing::hash(&bytes);
    assert_ok!(Preimage::note_preimage(RuntimeOrigin::signed(ALICE), bytes));
    hash
  });
  ext.commit_all().unwrap();
  let (error, keys) = record(
    &mut ext,
    PROTOCOL_GOVERNANCE_DOMAIN,
    Kind::L1RootAction,
    hash,
  );
  assert_eq!(error, None);
  assert!(
    keys.contains(&pallet_preimage::PreimageFor::<Runtime>::hashed_key_for((
      hash,
      StrategicRuntimeUpgradePayload::max_encoded_len() as u32
    )))
  );
  ext.execute_with(|| assert_eq!(System::authorized_upgrade().unwrap().code_hash(), &target));
}

#[test]
fn l1_root_action_admission_and_enactment_share_exact_decoder() {
  use pallet_governance::{
    ProposalExecutionDetail as Detail, ProposalExecutionFailureReason as Failure,
    ProposalPayloadKind as Kind, ProposalPreimageAdmissionError as Admission,
  };
  for case in 0..4 {
    new_test_ext().execute_with(|| {
      let previous = crate::Hash::repeat_byte(9);
      let target = crate::Hash::repeat_byte(7);
      assert_ok!(System::authorize_upgrade(RuntimeOrigin::root(), previous));
      let mut bytes = StrategicRuntimeUpgradePayload { code_hash: target }.encode();
      match case {
        0 => {}
        1 => bytes.push(0),
        2 => {
          bytes.pop();
        }
        3 => bytes.clear(),
        _ => unreachable!(),
      }
      let hash = <Runtime as frame_system::Config>::Hashing::hash(&bytes);
      let validated = RuntimeProposalPayloadPreimageProvider::validate_for_witness(
        PROTOCOL_GOVERNANCE_DOMAIN,
        Kind::L1RootAction,
        &hash,
        &bytes,
      );
      if case == 0 {
        assert!(validated.is_ok());
        assert_eq!(
          RuntimeProposalPayloadPreimageProvider::validate_for_witness(
            TACTICAL_GOVERNANCE_DOMAIN,
            Kind::L1RootAction,
            &hash,
            &bytes,
          ),
          Err(Admission::Incompatible)
        );
      } else {
        assert_eq!(
          validated,
          Err(if case == 1 {
            Admission::Oversized
          } else {
            Admission::Invalid
          })
        );
      }
      assert_ok!(Preimage::note_preimage(RuntimeOrigin::signed(ALICE), bytes));
      submit_root_action_proposal(100, hash);
      let root = || polkadot_sdk::sp_io::storage::root(polkadot_sdk::sp_runtime::StateVersion::V1);
      let before_root = root();
      if case == 0 {
        assert!(matches!(
          RuntimeProposalPayloadExecutor::execute(
            TACTICAL_GOVERNANCE_DOMAIN,
            100,
            Kind::L1RootAction,
            hash,
          ),
          Err(Failure::UnsupportedDomain)
        ));
      } else {
        assert!(
          matches!(
            RuntimeProposalPayloadExecutor::execute(
              PROTOCOL_GOVERNANCE_DOMAIN,
              100,
              Kind::L1RootAction,
              hash,
            ),
            Err(Failure::InvalidPreimage)
          ),
          "malformed Root case={case} must not replace upgrade authorization"
        );
      }
      assert_eq!(root(), before_root);
      let sink = System::account(&actor_fee_sink_account());
      resolve_root_action_proposal(100);
      let detail = Governance::proposal_execution_detail(PROTOCOL_GOVERNANCE_DOMAIN, 100);
      if case == 0 {
        assert_eq!(
          detail,
          Some(Detail::Succeeded(
            pallet_governance::ProposalExecutionSuccessDetail::RuntimeUpgradeAuthorized {
              code_hash: target
            },
          ))
        );
        assert_eq!(System::authorized_upgrade().unwrap().code_hash(), &target);
      } else {
        assert_eq!(detail, Some(Detail::Failed(Failure::InvalidPreimage)));
        assert_eq!(System::authorized_upgrade().unwrap().code_hash(), &previous);
      }
      assert_eq!(System::account(&actor_fee_sink_account()), sink);
    });
  }
}

#[test]
fn l1_root_action_authorize_upgrade_executes_from_governance_preimage() {
  new_test_ext().execute_with(|| {
    let approved_epoch = 1;
    let executed_epoch = ordinary_enactment_epoch(approved_epoch);
    let code_hash = crate::Hash::repeat_byte(7);
    assert_noop!(
      crate::System::authorize_upgrade(RuntimeOrigin::signed(ALICE), code_hash),
      polkadot_sdk::sp_runtime::DispatchError::BadOrigin
    );
    let payload = StrategicRuntimeUpgradePayload { code_hash };
    let encoded_payload = payload.encode();
    let payload_hash = <Runtime as frame_system::Config>::Hashing::hash(&encoded_payload);
    assert_ok!(Preimage::note_preimage(
      RuntimeOrigin::signed(ALICE),
      encoded_payload,
    ));
    submit_root_action_proposal(100, payload_hash);
    resolve_root_action_proposal(100);
    assert_eq!(
      Governance::finalized_proposal_outcome(PROTOCOL_GOVERNANCE_DOMAIN, 100),
      Some(approved_outcome(
        approved_epoch,
        1,
        pallet_governance::ProposalEnactmentOutcome::Enacted {
          epoch: executed_epoch
        },
      ))
    );
    let authorized_upgrade = crate::System::authorized_upgrade();
    assert!(authorized_upgrade.is_some());
    assert_eq!(authorized_upgrade.unwrap().code_hash(), &code_hash);
    assert_eq!(
      Governance::authorized_runtime_upgrade(),
      Some(pallet_governance::AuthorizedRuntimeUpgrade {
        code_hash,
        check_version: true,
      })
    );
    assert_eq!(
      Governance::proposal_execution_detail(PROTOCOL_GOVERNANCE_DOMAIN, 100),
      Some(pallet_governance::ProposalExecutionDetail::Succeeded(
        pallet_governance::ProposalExecutionSuccessDetail::RuntimeUpgradeAuthorized { code_hash },
      ))
    );
    assert!(System::events().iter().any(|record| {
      record.event
        == RuntimeEvent::Governance(pallet_governance::Event::ProposalExecuted {
          domain: PROTOCOL_GOVERNANCE_DOMAIN,
          item_id: 100,
          approved_epoch,
          executed_epoch,
          authority: pallet_governance::ProposalExecutionAuthority::Root,
          payload_kind: pallet_governance::ProposalPayloadKind::L1RootAction,
        })
    }));
    assert!(System::events().iter().any(|record| {
      record.event
        == RuntimeEvent::Governance(pallet_governance::Event::ProposalRuntimeUpgradeAuthorized {
          domain: PROTOCOL_GOVERNANCE_DOMAIN,
          item_id: 100,
          approved_epoch,
          executed_epoch,
          code_hash,
        })
    }));
  });
}

#[test]
fn signed_witnessed_enactment_executes_only_the_bytes_committed_by_proposal_hash() {
  new_test_ext().execute_with(|| {
    assert_ok!(create_test_asset(0, &ALICE));
    assert_ok!(mint_tokens(0, &ALICE, &BOB, 1_000));
    assert_ok!(Staking::register_staking_asset(RuntimeOrigin::root(), 0));
    assert_ok!(Staking::stake(RuntimeOrigin::signed(BOB), 0, 500));

    let committed_code_hash = crate::Hash::repeat_byte(41);
    let competing_code_hash = crate::Hash::repeat_byte(42);
    let committed_bytes = StrategicRuntimeUpgradePayload {
      code_hash: committed_code_hash,
    }
    .encode();
    let competing_bytes = StrategicRuntimeUpgradePayload {
      code_hash: competing_code_hash,
    }
    .encode();
    let committed_payload_hash = <Runtime as frame_system::Config>::Hashing::hash(&committed_bytes);
    let competing_payload_hash = <Runtime as frame_system::Config>::Hashing::hash(&competing_bytes);
    assert_ne!(committed_payload_hash, competing_payload_hash);
    assert_ok!(Preimage::note_preimage(
      RuntimeOrigin::signed(BOB),
      committed_bytes,
    ));
    assert_ok!(Preimage::note_preimage(
      RuntimeOrigin::signed(BOB),
      competing_bytes,
    ));
    prepare_payload_witness(
      BOB,
      PROTOCOL_GOVERNANCE_DOMAIN,
      pallet_governance::ProposalPayloadKind::L1RootAction,
      committed_payload_hash,
    );
    assert_ok!(Governance::submit_signed_proposal(
      RuntimeOrigin::signed(BOB),
      PROTOCOL_GOVERNANCE_DOMAIN,
      111,
      pallet_governance::ProposalCadenceMode::Ordinary,
      pallet_governance::ProposalPayloadKind::L1RootAction,
      committed_payload_hash,
    ));
    assert_eq!(
      Governance::proposal_metadata(PROTOCOL_GOVERNANCE_DOMAIN, 111)
        .expect("signed proposal metadata must exist")
        .payload_hash,
      committed_payload_hash
    );

    resolve_root_action_proposal(111);

    let authorized_upgrade = crate::System::authorized_upgrade()
      .expect("the payload selected by the proposal hash must authorize an upgrade");
    assert_eq!(authorized_upgrade.code_hash(), &committed_code_hash);
    assert_ne!(authorized_upgrade.code_hash(), &competing_code_hash);
  });
}

#[test]
fn strategic_signed_ingress_requires_primary_power_not_veto_power() {
  new_test_ext().execute_with(|| {
    let code_hash = crate::Hash::repeat_byte(29);
    let encoded_payload = StrategicRuntimeUpgradePayload { code_hash }.encode();
    let payload_hash = <Runtime as frame_system::Config>::Hashing::hash(&encoded_payload);
    assert_ok!(Preimage::note_preimage(
      RuntimeOrigin::signed(ALICE),
      encoded_payload,
    ));
    prepare_payload_witness(
      ALICE,
      PROTOCOL_GOVERNANCE_DOMAIN,
      pallet_governance::ProposalPayloadKind::L1RootAction,
      payload_hash,
    );
    let veto_asset = primitives::ecosystem::protocol_tokens::VETO_ASSET_ID;
    assert_ok!(<Assets as FungiblesMutate<_>>::mint_into(
      veto_asset, &ALICE, 100,
    ));
    let alice_before = Balances::free_balance(ALICE);
    let events_before = System::events();
    assert_noop!(
      Governance::submit_signed_proposal(
        RuntimeOrigin::signed(ALICE),
        PROTOCOL_GOVERNANCE_DOMAIN,
        109,
        pallet_governance::ProposalCadenceMode::Ordinary,
        pallet_governance::ProposalPayloadKind::L1RootAction,
        payload_hash,
      ),
      pallet_governance::Error::<Runtime>::ProposalSubmitterNotPrimaryEligible
    );
    assert_eq!(Balances::free_balance(ALICE), alice_before);
    assert_eq!(System::events(), events_before);
    assert_eq!(
      Governance::active_proposal_count(PROTOCOL_GOVERNANCE_DOMAIN),
      0
    );

    assert_ok!(create_test_asset(0, &ALICE));
    assert_ok!(mint_tokens(0, &ALICE, &BOB, 1_000));
    assert_ok!(Staking::register_staking_asset(RuntimeOrigin::root(), 0));
    assert_ok!(Staking::stake(RuntimeOrigin::signed(BOB), 0, 500));
    let bob_before = Balances::free_balance(BOB);
    let fee_sink_before = Balances::free_balance(actor_fee_sink_account());
    assert_ok!(Governance::submit_signed_proposal(
      RuntimeOrigin::signed(BOB),
      PROTOCOL_GOVERNANCE_DOMAIN,
      109,
      pallet_governance::ProposalCadenceMode::Ordinary,
      pallet_governance::ProposalPayloadKind::L1RootAction,
      payload_hash,
    ));
    assert_eq!(
      Governance::proposal_author(PROTOCOL_GOVERNANCE_DOMAIN, 109),
      Some(BOB)
    );
    assert_eq!(
      Balances::free_balance(BOB),
      bob_before.saturating_sub(crate::configs::governance_config::ProposalOpeningFee::get())
    );
    assert_eq!(
      Balances::free_balance(actor_fee_sink_account()),
      fee_sink_before.saturating_add(crate::configs::governance_config::ProposalOpeningFee::get())
    );
  });
}

#[test]
fn signed_l1_root_action_survives_saturated_general_capacity_and_releases_reserve() {
  new_test_ext().execute_with(|| {
    let general_limit = crate::configs::governance_config::MaxActiveProposalsPerDomain::get()
      .saturating_sub(crate::configs::governance_config::StrategicProposalReserve::get());
    let author_limit = crate::configs::governance_config::MaxActiveProposalsPerAuthor::get();
    for item_id in 0..general_limit {
      if item_id > 0 && item_id % 4 == 0 {
        System::set_block_number(System::block_number().saturating_add(1));
      }
      let author_seed = 10u8.saturating_add((item_id / author_limit) as u8);
      assert_ok!(Governance::submit_proposal(
        RuntimeOrigin::root(),
        PROTOCOL_GOVERNANCE_DOMAIN,
        item_id,
        crate::AccountId::new([author_seed; 32]),
        pallet_governance::ProposalCadenceMode::Ordinary,
        pallet_governance::ProposalPayloadKind::Intent,
        crate::Hash::repeat_byte(item_id as u8),
      ));
    }
    assert_eq!(
      Governance::active_proposal_count(PROTOCOL_GOVERNANCE_DOMAIN),
      general_limit
    );

    assert_ok!(create_test_asset(0, &ALICE));
    assert_ok!(mint_tokens(0, &ALICE, &BOB, 1_000));
    assert_ok!(Staking::register_staking_asset(RuntimeOrigin::root(), 0));
    assert_ok!(Staking::stake(RuntimeOrigin::signed(BOB), 0, 500));
    let code_hash = crate::Hash::repeat_byte(247);
    let encoded_payload = StrategicRuntimeUpgradePayload { code_hash }.encode();
    let payload_hash = <Runtime as frame_system::Config>::Hashing::hash(&encoded_payload);
    assert_ok!(Preimage::note_preimage(
      RuntimeOrigin::signed(ALICE),
      encoded_payload,
    ));
    prepare_payload_witness(
      ALICE,
      PROTOCOL_GOVERNANCE_DOMAIN,
      pallet_governance::ProposalPayloadKind::L1RootAction,
      payload_hash,
    );
    let bob_before = Balances::free_balance(BOB);
    let fee_sink_before = Balances::free_balance(actor_fee_sink_account());
    assert_ok!(Governance::submit_signed_proposal(
      RuntimeOrigin::signed(BOB),
      PROTOCOL_GOVERNANCE_DOMAIN,
      1_000,
      pallet_governance::ProposalCadenceMode::Ordinary,
      pallet_governance::ProposalPayloadKind::L1RootAction,
      payload_hash,
    ));
    assert_eq!(
      Governance::active_proposal_count(PROTOCOL_GOVERNANCE_DOMAIN),
      general_limit.saturating_add(1)
    );
    assert_eq!(
      Balances::free_balance(BOB),
      bob_before.saturating_sub(crate::configs::governance_config::ProposalOpeningFee::get())
    );
    assert_eq!(
      Balances::free_balance(actor_fee_sink_account()),
      fee_sink_before.saturating_add(crate::configs::governance_config::ProposalOpeningFee::get())
    );

    resolve_root_action_proposal(1_000);
    assert_eq!(
      Governance::active_proposal_count(PROTOCOL_GOVERNANCE_DOMAIN),
      general_limit
    );
    assert_eq!(
      Governance::authorized_runtime_upgrade(),
      Some(pallet_governance::AuthorizedRuntimeUpgrade {
        code_hash,
        check_version: true,
      })
    );
    assert!(matches!(
      Governance::finalized_proposal_outcome(PROTOCOL_GOVERNANCE_DOMAIN, 1_000),
      Some(pallet_governance::FinalizedProposalOutcome::Approved {
        enactment: pallet_governance::ProposalEnactmentOutcome::Enacted { .. },
        ..
      })
    ));

    System::set_block_number(System::block_number().saturating_add(1));
    prepare_payload_witness(
      ALICE,
      PROTOCOL_GOVERNANCE_DOMAIN,
      pallet_governance::ProposalPayloadKind::L1RootAction,
      payload_hash,
    );
    assert_ok!(Governance::submit_signed_proposal(
      RuntimeOrigin::signed(BOB),
      PROTOCOL_GOVERNANCE_DOMAIN,
      1_001,
      pallet_governance::ProposalCadenceMode::Ordinary,
      pallet_governance::ProposalPayloadKind::L1RootAction,
      payload_hash,
    ));
    assert_eq!(
      Governance::active_proposal_count(PROTOCOL_GOVERNANCE_DOMAIN),
      general_limit.saturating_add(1)
    );
  });
}

#[test]
fn authorized_runtime_upgrade_can_be_applied_by_external_origin_after_governance_authorization() {
  let mut ext = new_test_ext();
  ext.register_extension(ReadRuntimeVersionExt::new(RejectRuntimeVersionRead));
  ext.execute_with(|| {
    let invalid_code = vec![1u8, 2, 3, 4];
    let code_hash = <Runtime as frame_system::Config>::Hashing::hash(&invalid_code);
    let encoded_payload = StrategicRuntimeUpgradePayload { code_hash }.encode();
    let payload_hash = <Runtime as frame_system::Config>::Hashing::hash(&encoded_payload);
    assert_ok!(Preimage::note_preimage(
      RuntimeOrigin::signed(ALICE),
      encoded_payload,
    ));
    submit_root_action_proposal(109, payload_hash);
    resolve_root_action_proposal(109);
    assert!(crate::System::authorized_upgrade().is_some());
    assert_ok!(crate::System::apply_authorized_upgrade(
      RuntimeOrigin::signed(BOB),
      invalid_code,
    ));
    assert!(crate::System::authorized_upgrade().is_none());
    assert!(System::events().iter().any(|record| {
      matches!(
        &record.event,
        RuntimeEvent::System(frame_system::Event::RejectedInvalidAuthorizedUpgrade {
          code_hash: rejected_hash,
          ..
        }) if *rejected_hash == code_hash
      )
    }));
  });
}

#[test]
fn l2_router_fee_uses_shared_exact_decoder_without_mutating_actor_controls() {
  use pallet_governance::{
    ProposalExecutionReceipt, ProposalParameterChangeSurface as Surface,
    ProposalPayloadKind as Kind,
  };
  new_test_ext().execute_with(|| {
    System::set_block_number(1);
    assert_ok!(Actors::set_user_creation_enabled(
      RuntimeOrigin::root(),
      false
    ));
    assert_ok!(Actors::set_global_circuit_breaker(
      RuntimeOrigin::root(),
      true
    ));
    let new_fee = polkadot_sdk::sp_runtime::Perbill::from_percent(1);
    let call: RuntimeCall =
      pallet_deos_router::Call::<Runtime>::update_router_fee { new_fee }.into();
    let bytes = call.encode();
    let hash = <Runtime as frame_system::Config>::Hashing::hash(&bytes);
    assert_ok!(Preimage::note_preimage(
      RuntimeOrigin::signed(ALICE),
      bytes.clone()
    ));
    assert!(
      RuntimeProposalPayloadPreimageProvider::validate_for_witness(
        PROTOCOL_GOVERNANCE_DOMAIN,
        Kind::L2ParameterChange,
        &hash,
        &bytes,
      )
      .is_ok()
    );
    let receipt = RuntimeProposalPayloadExecutor::execute(
      PROTOCOL_GOVERNANCE_DOMAIN,
      0,
      Kind::L2ParameterChange,
      hash,
    )
    .unwrap_or_else(|reason| panic!("Router parameter execution failed: {reason:?}"));
    assert!(matches!(
      receipt,
      ProposalExecutionReceipt::ParameterChangeExecuted {
        surface: Surface::RouterFee,
      }
    ));
    assert_eq!(DeosRouter::router_fee(), new_fee);
    assert!(!Actors::user_creation_enabled());
    assert!(Actors::global_circuit_breaker());
  });
}

#[test]
fn l2_actor_controls_share_witness_and_direct_executor_allowlist() {
  use pallet_governance::{
    ProposalExecutionAuthority, ProposalExecutionReceipt,
    ProposalParameterChangeSurface as Surface, ProposalPayloadKind as Kind,
  };
  for frozen in [false, true] {
    for value in [false, true] {
      for creation in [false, true] {
        new_test_ext().execute_with(|| {
          System::set_block_number(1);
          assert_ok!(Actors::set_user_creation_enabled(
            RuntimeOrigin::root(),
            !value
          ));
          assert_ok!(Actors::set_global_circuit_breaker(
            RuntimeOrigin::root(),
            frozen
          ));
          let next_id = Actors::next_actor_id();
          let count = Actors::active_actor_count();
          let call: RuntimeCall = if creation {
            pallet_deos_actors::Call::<Runtime>::set_user_creation_enabled { enabled: value }.into()
          } else {
            pallet_deos_actors::Call::<Runtime>::set_global_circuit_breaker { paused: value }.into()
          };
          let bytes = call.encode();
          let hash = <Runtime as frame_system::Config>::Hashing::hash(&bytes);
          assert_ok!(Preimage::note_preimage(
            RuntimeOrigin::signed(ALICE),
            bytes.clone()
          ));
          let validated = RuntimeProposalPayloadPreimageProvider::validate_for_witness(
            PROTOCOL_GOVERNANCE_DOMAIN,
            Kind::L2ParameterChange,
            &hash,
            &bytes,
          )
          .expect("exact bounded protocol control is witnessable");
          assert_eq!(
            validated.execution_authority,
            ProposalExecutionAuthority::DomainParameters
          );
          let surface = if creation {
            Surface::ActorUserCreationEnabled
          } else {
            Surface::ActorGlobalCircuitBreaker
          };
          let receipt = RuntimeProposalPayloadExecutor::execute(
            PROTOCOL_GOVERNANCE_DOMAIN,
            0,
            Kind::L2ParameterChange,
            hash,
          )
          .unwrap_or_else(|reason| panic!("bounded control execution failed: {reason:?}"));
          assert!(matches!(
            receipt,
            ProposalExecutionReceipt::ParameterChangeExecuted { surface: actual }
              if actual == surface
          ));
          assert_eq!(
            Actors::user_creation_enabled(),
            if creation { value } else { !value }
          );
          assert_eq!(
            Actors::global_circuit_breaker(),
            if creation { frozen } else { value }
          );
          assert_eq!(Actors::next_actor_id(), next_id);
          assert_eq!(Actors::active_actor_count(), count);
          System::assert_last_event(RuntimeEvent::Actors(if creation {
            pallet_deos_actors::Event::UserCreationEnabledSet { enabled: value }
          } else {
            pallet_deos_actors::Event::GlobalCircuitBreakerSet { paused: value }
          }));
        });
      }
    }
  }
}

#[test]
fn l2_parameter_allowlist_refuses_wrong_domains_calls_and_nonexact_bytes_without_effects() {
  use pallet_governance::{
    ProposalExecutionFailureReason as Failure, ProposalPayloadKind as Kind,
    ProposalPreimageAdmissionError as Admission,
  };
  let control: RuntimeCall =
    pallet_deos_actors::Call::<Runtime>::set_user_creation_enabled { enabled: true }.into();
  let canonical = control.encode();
  let mut trailing = canonical.clone();
  trailing.push(0);
  let mut truncated = canonical.clone();
  truncated.pop();
  let unsupported_actor: RuntimeCall =
    pallet_deos_actors::Call::<Runtime>::set_active_actor_limit { new_limit: 1 }.into();
  let unsupported_system: RuntimeCall =
    frame_system::Call::<Runtime>::remark { remark: vec![] }.into();
  let fee_sink_debit: RuntimeCall =
    polkadot_sdk::pallet_balances::Call::<Runtime>::force_set_balance {
      who: MultiAddress::Id(actor_fee_sink_account()),
      new_free: 0,
    }
    .into();
  for (domain, bytes, admission, failure) in [
    (
      TACTICAL_GOVERNANCE_DOMAIN,
      canonical,
      Admission::Incompatible,
      Failure::UnsupportedDomain,
    ),
    (
      PROTOCOL_GOVERNANCE_DOMAIN,
      unsupported_actor.encode(),
      Admission::Incompatible,
      Failure::UnsupportedCall,
    ),
    (
      PROTOCOL_GOVERNANCE_DOMAIN,
      unsupported_system.encode(),
      Admission::Incompatible,
      Failure::UnsupportedCall,
    ),
    (
      PROTOCOL_GOVERNANCE_DOMAIN,
      trailing,
      Admission::Invalid,
      Failure::InvalidPreimage,
    ),
    (
      PROTOCOL_GOVERNANCE_DOMAIN,
      truncated,
      Admission::Invalid,
      Failure::InvalidPreimage,
    ),
    (
      PROTOCOL_GOVERNANCE_DOMAIN,
      fee_sink_debit.encode(),
      Admission::Oversized,
      Failure::InvalidPreimage,
    ),
  ] {
    new_test_ext().execute_with(|| {
      System::set_block_number(1);
      assert_ok!(Actors::set_global_circuit_breaker(
        RuntimeOrigin::root(),
        true
      ));
      let hash = <Runtime as frame_system::Config>::Hashing::hash(&bytes);
      assert_ok!(Preimage::note_preimage(
        RuntimeOrigin::signed(ALICE),
        bytes.clone()
      ));
      let before = polkadot_sdk::sp_io::storage::root(crate::VERSION.state_version());
      assert_eq!(
        RuntimeProposalPayloadPreimageProvider::validate_for_witness(
          domain,
          Kind::L2ParameterChange,
          &hash,
          &bytes
        )
        .err(),
        Some(admission)
      );
      assert_eq!(
        RuntimeProposalPayloadExecutor::execute(domain, 0, Kind::L2ParameterChange, hash).err(),
        Some(failure)
      );
      assert_eq!(
        polkadot_sdk::sp_io::storage::root(crate::VERSION.state_version()),
        before
      );
    });
  }
}

// This scenario requires the production vote-power provider; benchmarking replaces it with 1.
#[cfg(not(feature = "runtime-benchmarks"))]
#[test]
fn declared_presets_satisfy_the_governance_integrity_contract() {
  use pallet_governance::{ActiveProposals, ProposalUrgentAuthorizedAt, ProposalVotesByItem};
  use polkadot_sdk::frame_support::{StoragePrefixedMap, traits::Hooks as _};

  let presets = crate::genesis_config_presets::preset_names();
  assert!(!presets.is_empty());
  for preset in presets {
    let storage = super::production_block_replay::preset_genesis_storage(&[], &preset);
    // Check raw keys, not just decodable votes reachable through an active ID.
    for prefix in [
      ActiveProposals::<Runtime>::final_prefix(),
      ProposalVotesByItem::<Runtime>::final_prefix(),
      ProposalUrgentAuthorizedAt::<Runtime>::final_prefix(),
    ] {
      assert!(
        !storage.top.keys().any(|key| key.starts_with(&prefix)),
        "{preset:?} has pre-existing Governance state under {prefix:?}"
      );
    }
    polkadot_sdk::sp_io::TestExternalities::new(storage).execute_with(|| {
      Governance::integrity_test();
    });
  }
}

#[cfg(not(feature = "runtime-benchmarks"))]
#[test]
fn signed_l2_actor_admission_enacts_after_real_ordinary_delay_on_declared_presets() {
  exercise_signed_l2_actor_admission(false);
}

#[cfg(not(feature = "runtime-benchmarks"))]
#[test]
fn signed_l2_actor_admission_matches_complete_prefix_governance_chronology() {
  exercise_signed_l2_actor_admission(true);
}

#[cfg(not(feature = "runtime-benchmarks"))]
#[test]
fn signed_l2_actor_admission_parked_churn_is_capacity_qualified() {
  use pallet_deos_actors::AdmissionCertificateAuthorityProvider as _;
  type Authority = <Runtime as pallet_deos_actors::Config>::AdmissionCertificateAuthority;
  let available = new_test_ext().execute_with(|| {
    if Authority::current()
      .and_then(Authority::user_identity_capacity)
      .is_some()
    {
      return true;
    }
    assert_ok!(Actors::set_user_creation_enabled(
      RuntimeOrigin::root(),
      true
    ));
    assert!(Actors::machine_control_flags().user_creation_enabled);
    let next = Actors::next_actor_id();
    assert_noop!(
      Actors::create_user_actor(
        RuntimeOrigin::signed(ALICE),
        pallet_deos_actors::Mutability::Mutable,
        None
      ),
      pallet_deos_actors::Error::<Runtime>::UserAdmissionUnavailable
    );
    assert_noop!(
      Actors::create_user_actor_at_slot(
        RuntimeOrigin::signed(ALICE),
        0,
        pallet_deos_actors::Mutability::Mutable,
        None
      ),
      pallet_deos_actors::Error::<Runtime>::UserAdmissionUnavailable
    );
    assert_eq!(Actors::next_actor_id(), next);
    false
  });
  if !available {
    eprintln!(
      "CHURN UNAVAILABLE: ordinary capacity refusal checked; no chronology/churn replay executed"
    );
    return;
  }
  let pair = sr25519::Pair::from_string("//Alice", None).unwrap();
  for preset in crate::genesis_config_presets::preset_names() {
    let (storage, parent) = super::production_block_replay::signed_l2_admission_from_genesis(
      &pair,
      &preset,
      PROTOCOL_GOVERNANCE_DOMAIN,
    );
    polkadot_sdk::sp_io::TestExternalities::new(storage).execute_with(|| {
      super::production_block_replay::replay_signed_parked_user_epoch_churn(&pair, parent);
    });
    eprintln!("Signed governance/churn complete: {preset}");
  }
}

#[cfg(not(feature = "runtime-benchmarks"))]
fn exercise_signed_l2_actor_admission(prepare_one_call_per_block: bool) {
  use pallet_deos_actors::AdmissionCertificateAuthorityProvider as _;
  use pallet_governance::{ProposalEnactmentOutcome as Outcome, ProposalPayloadKind as Kind};
  type Authority = <Runtime as pallet_deos_actors::Config>::AdmissionCertificateAuthority;
  let pair = sr25519::Pair::from_string("//Alice", None).unwrap();
  let signer = crate::AccountId::from(pair.public());
  for preset in crate::genesis_config_presets::preset_names() {
    let storage = super::production_block_replay::preset_genesis_storage(&[], &preset);
    polkadot_sdk::sp_io::TestExternalities::new(storage).execute_with(|| {
      System::set_block_number(1);
      Governance::on_initialize(1);
      assert!(!Actors::user_creation_enabled());
      assert!(!Actors::global_circuit_breaker());
      let system_count = Actors::active_actor_count();
      let system_next = Actors::next_actor_id();
      assert_noop!(
        Actors::create_user_actor(
          RuntimeOrigin::signed(signer.clone()),
          pallet_deos_actors::Mutability::Mutable,
          None
        ),
        pallet_deos_actors::Error::<Runtime>::UserCreationDisabled
      );

      // Use the preset's existing asset, registration and endowment, without genesis overrides.
      let prepare_governance_block = |block| {
        if prepare_one_call_per_block {
          System::set_block_number(block);
          Governance::on_initialize(block);
        }
      };
      let mut nonce = 0;
      let mut apply = |call: RuntimeCall| {
        let capacity_refusal = matches!(&call, RuntimeCall::Actors(pallet_deos_actors::Call::create_user_actor { .. }))
          && Authority::current().and_then(Authority::user_identity_capacity).is_none();
        super::actors_integration_tests::ensure_actor_prepass_context();
        let extrinsic = signed_extrinsic(&pair, nonce, call);
        if !Actors::block_resource_state()
          .is_some_and(|state| state.ensure_block(System::block_number()).is_ok())
        {
          assert_ok!(Actors::actor_prepass(RuntimeOrigin::none()));
        }
        let result = Executive::apply_extrinsic(extrinsic);
        if capacity_refusal {
          assert_eq!(result, Ok(Err(pallet_deos_actors::Error::<Runtime>::UserAdmissionUnavailable.into())));
        } else {
          assert!(matches!(result, Ok(Ok(()))));
        }
        nonce += 1;
      };
      apply(RuntimeCall::Staking(pallet_staking::Call::stake {
        asset_id: 0,
        amount: 1_000,
      }));
      let call: RuntimeCall =
        pallet_deos_actors::Call::<Runtime>::set_user_creation_enabled { enabled: true }.into();
      let bytes = call.encode();
      let hash = <Runtime as frame_system::Config>::Hashing::hash(&bytes);
      prepare_governance_block(2);
      apply(RuntimeCall::Preimage(
        polkadot_sdk::pallet_preimage::Call::note_preimage {
          bytes: bytes.clone(),
        },
      ));
      prepare_governance_block(3);
      apply(RuntimeCall::Governance(
        pallet_governance::Call::prepare_payload_admission_witness {
          domain: PROTOCOL_GOVERNANCE_DOMAIN,
          payload_kind: Kind::L2ParameterChange,
          payload_hash: hash,
          payload: bytes.try_into().unwrap(),
        },
      ));
      prepare_governance_block(4);
      apply(RuntimeCall::Governance(
        pallet_governance::Call::submit_signed_proposal {
          domain: PROTOCOL_GOVERNANCE_DOMAIN,
          item_id: 120,
          cadence_mode: pallet_governance::ProposalCadenceMode::Ordinary,
          payload_kind: Kind::L2ParameterChange,
          payload_hash: hash,
        },
      ));
      assert_eq!(
        Governance::proposal_author(PROTOCOL_GOVERNANCE_DOMAIN, 120),
        Some(signer.clone())
      );
      let timing = Governance::proposal_timing(PROTOCOL_GOVERNANCE_DOMAIN, 120).unwrap();
      let open = timing.ordinary_primary_open_epoch;
      let close = timing.ordinary_primary_close_epoch;
      let delay = crate::configs::governance_config::ProposalEnactmentDelay::get();
      assert_eq!(delay, 43_200);
      let due = close.checked_add(delay).unwrap();
      if prepare_one_call_per_block {
        assert_eq!(close, 144_004);
        assert_eq!(due, 187_204);
      }
      for block in System::block_number() + 1..=open {
        System::set_block_number(block);
        Governance::on_initialize(block);
      }
      apply(RuntimeCall::Governance(
        pallet_governance::Call::cast_vote {
          domain: PROTOCOL_GOVERNANCE_DOMAIN,
          item_id: 120,
          vote: pallet_governance::ProposalVoteKind::Aye,
        },
      ));
      assert!(
        Governance::proposal_vote_tally(PROTOCOL_GOVERNANCE_DOMAIN, 120)
          .unwrap()
          .aye_weight
          >= 200u128.into()
      );
      for block in open + 1..due {
        System::set_block_number(block);
        Governance::on_initialize(block);
        assert!(!Actors::user_creation_enabled());
        if block >= close {
          assert_eq!(
            Governance::finalized_proposal_outcome(PROTOCOL_GOVERNANCE_DOMAIN, 120),
            Some(approved_outcome(close, 1, Outcome::NotAttempted))
          );
          assert_eq!(
            pallet_governance::ProposalPendingEnactmentAt::<Runtime>::get(
              PROTOCOL_GOVERNANCE_DOMAIN,
              120
            ),
            Some(due)
          );
          assert!(Governance::finalized_proposal_outcome_expiry_bucket(block).is_empty());
        }
      }
      System::set_block_number(due);
      Governance::on_initialize(due);
      assert!(Actors::user_creation_enabled());
      assert!(!Actors::global_circuit_breaker());
      assert_eq!(Actors::active_actor_count(), system_count);
      assert_eq!(Actors::next_actor_id(), system_next);
      assert_eq!(
        Governance::finalized_proposal_outcome(PROTOCOL_GOVERNANCE_DOMAIN, 120),
        Some(approved_outcome(close, 1, Outcome::Enacted { epoch: due }))
      );
      assert!(pallet_governance::PendingEnactments::<Runtime>::get().is_empty());
      assert!(pallet_governance::ActiveProposals::<Runtime>::iter_keys().next().is_none());
      assert!(pallet_governance::ProposalMaturityBuckets::<Runtime>::iter().all(|(_, bucket)| bucket.is_empty()));
      assert!(pallet_governance::ExpiryBuckets::<Runtime>::iter().all(|(_, bucket)| bucket.is_empty()));
      assert_eq!(pallet_governance::CurrentEpochServicePhase::<Runtime>::get(), pallet_governance::EpochServicePhase::Maturing);
      assert_eq!(pallet_governance::LastProcessedEpoch::<Runtime>::get(), due - 1);
      assert!(System::events().iter().any(|record| matches!(record.event,
        RuntimeEvent::Governance(pallet_governance::Event::ProposalParameterChangeExecuted {
          domain: PROTOCOL_GOVERNANCE_DOMAIN, item_id: 120,
          surface: pallet_governance::ProposalParameterChangeSurface::ActorUserCreationEnabled,
          executed_epoch, ..
        }) if executed_epoch == due)));
      let creation_event_start = System::events().len();
      apply(RuntimeCall::Actors(
        pallet_deos_actors::Call::create_user_actor {
          mutability: pallet_deos_actors::Mutability::Mutable,
          contract: None,
        },
      ));
      let capacity_available = Authority::current().and_then(Authority::user_identity_capacity).is_some();
      assert_eq!(Actors::next_actor_id(), system_next + u64::from(capacity_available));
      if !capacity_available {
        assert_eq!(Actors::active_actor_count(), system_count);
        assert_eq!(Actors::actor_identity(system_next), None);
        assert!(System::events()[creation_event_start..].iter().any(|record| matches!(&record.event,
          RuntimeEvent::TransactionPayment(polkadot_sdk::pallet_transaction_payment::Event::TransactionFeePaid { who, actual_fee, .. })
            if who == &signer && *actual_fee > 0)));
      }
      let retention =
        crate::configs::governance_config::FinalizedProposalOutcomeRetentionEpochs::get();
      let expiry = due + retention;
      assert_eq!(
        Governance::finalized_proposal_outcome_expiry_bucket(expiry).len(),
        1
      );
      for block in due + 1..=expiry {
        System::set_block_number(block);
        Governance::on_initialize(block);
      }
      // Chronological history cleanup may need additional opportunities, never an early deadline.
      for block in expiry + 1..=expiry + 4 {
        if Governance::finalized_proposal_outcome(PROTOCOL_GOVERNANCE_DOMAIN, 120).is_none() {
          break;
        }
        System::set_block_number(block);
        Governance::on_initialize(block);
      }
      assert!(Governance::finalized_proposal_outcome(PROTOCOL_GOVERNANCE_DOMAIN, 120).is_none());
      assert!(Governance::proposal_metadata(PROTOCOL_GOVERNANCE_DOMAIN, 120).is_none());
      assert!(Governance::recent_finalized_proposals(PROTOCOL_GOVERNANCE_DOMAIN).is_empty());
      assert!(Actors::user_creation_enabled());
      // Complete the empty successor phase left by terminal-history cleanup.
      let finish_phase_block = System::block_number() + 1;
      System::set_block_number(finish_phase_block);
      Governance::on_initialize(finish_phase_block);
      assert!(pallet_governance::PendingEnactments::<Runtime>::get().is_empty());
      assert!(pallet_governance::ProposalPendingEnactmentAt::<Runtime>::iter_keys().next().is_none());
      assert!(pallet_governance::ActiveProposals::<Runtime>::iter_keys().next().is_none());
      assert!(pallet_governance::ProposalMaturityBuckets::<Runtime>::iter().all(|(_, bucket)| bucket.is_empty()));
      assert!(pallet_governance::FinalizedProposalOutcomeExpiryBuckets::<Runtime>::iter().all(|(_, bucket)| bucket.is_empty()));
      assert!(pallet_governance::ExpiryBuckets::<Runtime>::iter().all(|(_, bucket)| bucket.is_empty()));
      assert_eq!(pallet_governance::CurrentEpochServicePhase::<Runtime>::get(), pallet_governance::EpochServicePhase::Maturing);
      let cursor_lag = System::block_number()
        .checked_sub(pallet_governance::LastProcessedEpoch::<Runtime>::get())
        .unwrap();
      let system_prefix = polkadot_sdk::sp_io::hashing::twox_128(b"System");
      let cursor_key = pallet_governance::LastProcessedEpoch::<Runtime>::hashed_key();
      let preserved_state = || {
        let mut storage = super::production_block_replay::current_top_storage();
        storage.top.retain(|key, _| !key.starts_with(&system_prefix) && key.as_slice() != cursor_key.as_slice());
        (
          storage.top,
          frame_system::Account::<Runtime>::iter().collect::<std::collections::BTreeMap<_, _>>(),
        )
      };
      let state_before = preserved_state();
      let quiet_start = System::block_number();
      for block in quiet_start + 1..=quiet_start + 32 {
        System::set_block_number(block);
        Governance::on_initialize(block);
        assert_eq!(pallet_governance::LastProcessedEpoch::<Runtime>::get(), block - cursor_lag);
        assert_eq!(preserved_state(), state_before);
      }
      println!("Construction Governance: preset={preset} prepare_one_call_per_block={prepare_one_call_per_block} due={due} quiet_start={quiet_start} quiet_blocks=32 cursor_lag={cursor_lag}");
    });
  }
}

#[cfg(not(feature = "runtime-benchmarks"))]
#[test]
fn signed_l2_breaker_freeze_and_thaw_enact_on_declared_presets_without_root_recovery() {
  exercise_signed_l2_breaker_freeze_and_thaw(false);
}

#[cfg(not(feature = "runtime-benchmarks"))]
#[test]
fn signed_l2_breaker_thaw_imports_complete_blocks_on_declared_presets() {
  exercise_signed_l2_breaker_freeze_and_thaw(true);
}

#[cfg(not(feature = "runtime-benchmarks"))]
fn exercise_signed_l2_breaker_freeze_and_thaw(complete_thaw_blocks: bool) {
  use pallet_governance::{ProposalEnactmentOutcome as Outcome, ProposalPayloadKind as Kind};
  let pair = sr25519::Pair::from_string("//Alice", None).unwrap();
  let signer = crate::AccountId::from(pair.public());
  for preset in crate::genesis_config_presets::preset_names() {
    let storage = super::production_block_replay::preset_genesis_storage(&[], &preset);
    polkadot_sdk::sp_io::TestExternalities::new(storage).execute_with(|| {
      System::set_block_number(1);
      Governance::on_initialize(1);
      assert!(!Actors::user_creation_enabled());
      assert!(!Actors::global_circuit_breaker());
      let system_count = Actors::active_actor_count();
      let system_next = Actors::next_actor_id();
      let mut nonce = 0;
      let mut apply = |call: RuntimeCall| {
        super::actors_integration_tests::ensure_actor_prepass_context();
        let extrinsic = signed_extrinsic(&pair, nonce, call);
        if !Actors::block_resource_state()
          .is_some_and(|state| state.ensure_block(System::block_number()).is_ok())
        {
          assert_ok!(Actors::actor_prepass(RuntimeOrigin::none()));
        }
        let result = Executive::apply_extrinsic(extrinsic);
        assert!(
          matches!(result, Ok(Ok(()))),
          "signed call failed: {result:?}"
        );
        nonce += 1;
      };
      apply(RuntimeCall::Staking(pallet_staking::Call::stake {
        asset_id: 0,
        amount: 1_000,
      }));
      for (item_id, paused) in [(121, true), (122, false)] {
        let before = !paused;
        assert_eq!(Actors::global_circuit_breaker(), before);
        let sink = actor_fee_sink_account();
        let fees_before = Balances::free_balance(&sink);
        let call: RuntimeCall =
          pallet_deos_actors::Call::<Runtime>::set_global_circuit_breaker { paused }.into();
        let bytes = call.encode();
        let hash = <Runtime as frame_system::Config>::Hashing::hash(&bytes);
        apply(RuntimeCall::Preimage(
          polkadot_sdk::pallet_preimage::Call::note_preimage {
            bytes: bytes.clone(),
          },
        ));
        apply(RuntimeCall::Governance(
          pallet_governance::Call::prepare_payload_admission_witness {
            domain: PROTOCOL_GOVERNANCE_DOMAIN,
            payload_kind: Kind::L2ParameterChange,
            payload_hash: hash,
            payload: bytes.try_into().unwrap(),
          },
        ));
        apply(RuntimeCall::Governance(
          pallet_governance::Call::submit_signed_proposal {
            domain: PROTOCOL_GOVERNANCE_DOMAIN,
            item_id,
            cadence_mode: pallet_governance::ProposalCadenceMode::Ordinary,
            payload_kind: Kind::L2ParameterChange,
            payload_hash: hash,
          },
        ));
        assert_eq!(Actors::global_circuit_breaker(), before);
        assert!(
          Balances::free_balance(&sink) > fees_before,
          "Governance and transaction fees remain ledger-only while the breaker is set"
        );
        assert_eq!(
          Governance::proposal_author(PROTOCOL_GOVERNANCE_DOMAIN, item_id),
          Some(signer.clone())
        );
        let timing = Governance::proposal_timing(PROTOCOL_GOVERNANCE_DOMAIN, item_id).unwrap();
        let open = timing.ordinary_primary_open_epoch;
        let close = timing.ordinary_primary_close_epoch;
        for block in System::block_number() + 1..=open {
          System::set_block_number(block);
          Governance::on_initialize(block);
          assert_eq!(Actors::global_circuit_breaker(), before);
        }
        apply(RuntimeCall::Governance(
          pallet_governance::Call::cast_vote {
            domain: PROTOCOL_GOVERNANCE_DOMAIN,
            item_id,
            vote: pallet_governance::ProposalVoteKind::Aye,
          },
        ));
        let mut approved = None;
        // Retained historical phases may delay maturity service; keep the real cursor intact.
        for block in open + 1..=close + 8 {
          System::set_block_number(block);
          Governance::on_initialize(block);
          assert_eq!(Actors::global_circuit_breaker(), before);
          assert!(!Actors::user_creation_enabled());
          if let Some(pallet_governance::FinalizedProposalOutcome::Approved {
            approval,
            enactment: Outcome::NotAttempted,
          }) = Governance::finalized_proposal_outcome(PROTOCOL_GOVERNANCE_DOMAIN, item_id)
          {
            approved = Some(approval.approved_epoch);
            break;
          }
        }
        let approved = approved.expect("ordinary maturity obtains a bounded service opportunity");
        assert!(approved >= close);
        let delay = crate::configs::governance_config::ProposalEnactmentDelay::get();
        assert_eq!(delay, 43_200);
        let due = approved.checked_add(delay).unwrap();
        assert_eq!(
          pallet_governance::ProposalPendingEnactmentAt::<Runtime>::get(
            PROTOCOL_GOVERNANCE_DOMAIN,
            item_id
          ),
          Some(due)
        );
        let native_end = if complete_thaw_blocks && !paused {
          due - 1
        } else {
          due
        };
        for block in System::block_number() + 1..native_end {
          System::set_block_number(block);
          Governance::on_initialize(block);
          assert_eq!(Actors::global_circuit_breaker(), before);
          assert!(!Actors::user_creation_enabled());
          assert_eq!(
            pallet_governance::ProposalPendingEnactmentAt::<Runtime>::get(
              PROTOCOL_GOVERNANCE_DOMAIN,
              item_id
            ),
            Some(due)
          );
        }
        if complete_thaw_blocks && !paused {
          super::production_block_replay::replay_pending_governance_thaw_blocks(
            &pair,
            due,
            PROTOCOL_GOVERNANCE_DOMAIN,
            item_id,
          );
          return;
        }
        System::set_block_number(due);
        Governance::on_initialize(due);
        assert_eq!(Actors::global_circuit_breaker(), paused);
        assert!(!Actors::user_creation_enabled());
        assert_eq!(Actors::active_actor_count(), system_count);
        assert_eq!(Actors::next_actor_id(), system_next);
        assert_eq!(
          Governance::finalized_proposal_outcome(PROTOCOL_GOVERNANCE_DOMAIN, item_id),
          Some(approved_outcome(
            approved,
            1,
            Outcome::Enacted { epoch: due }
          ))
        );
        assert!(matches!(
          Governance::proposal_execution_detail(PROTOCOL_GOVERNANCE_DOMAIN, item_id),
          Some(pallet_governance::ProposalExecutionDetail::Succeeded(
            pallet_governance::ProposalExecutionSuccessDetail::ParameterChangeExecuted {
              surface: pallet_governance::ProposalParameterChangeSurface::ActorGlobalCircuitBreaker,
            }
          ))
        ));
        assert!(pallet_governance::PendingEnactments::<Runtime>::get().is_empty());
        if paused {
          assert_noop!(
            Actors::create_user_actor(
              RuntimeOrigin::signed(signer.clone()),
              pallet_deos_actors::Mutability::Mutable,
              None
            ),
            pallet_deos_actors::Error::<Runtime>::GlobalCircuitBreakerActive
          );
        }
      }
      assert_noop!(
        Actors::create_user_actor(
          RuntimeOrigin::signed(signer.clone()),
          pallet_deos_actors::Mutability::Mutable,
          None
        ),
        pallet_deos_actors::Error::<Runtime>::UserCreationDisabled
      );
    });
  }
}

#[test]
fn l2_signed_submission_requires_primary_power_and_keeps_general_fee_admission_while_frozen() {
  use pallet_governance::{
    ProposalCapacityLane, ProposalPayloadKind as Kind, ProposalSubmissionAuthority,
  };
  new_test_ext().execute_with(|| {
    System::set_block_number(1);
    assert_ok!(Actors::set_user_creation_enabled(
      RuntimeOrigin::root(),
      false
    ));
    assert_ok!(Actors::set_global_circuit_breaker(
      RuntimeOrigin::root(),
      true
    ));
    let call: RuntimeCall =
      pallet_deos_actors::Call::<Runtime>::set_user_creation_enabled { enabled: true }.into();
    let bytes = call.encode();
    let hash = <Runtime as frame_system::Config>::Hashing::hash(&bytes);
    assert_ok!(Preimage::note_preimage(RuntimeOrigin::signed(ALICE), bytes));
    prepare_payload_witness(
      ALICE,
      PROTOCOL_GOVERNANCE_DOMAIN,
      Kind::L2ParameterChange,
      hash,
    );
    let policy = Governance::proposal_admission_policy_view(
      PROTOCOL_GOVERNANCE_DOMAIN,
      Kind::L2ParameterChange,
    );
    assert_eq!(
      policy.authority,
      ProposalSubmissionAuthority::PrimaryEligibleSigned
    );
    assert_eq!(policy.capacity_lane, ProposalCapacityLane::General);
    let fee = crate::configs::governance_config::ProposalOpeningFee::get();
    assert_eq!(policy.opening_fee, Some(fee));
    let veto_asset = primitives::ecosystem::protocol_tokens::VETO_ASSET_ID;
    assert_ok!(<Assets as FungiblesMutate<_>>::mint_into(
      veto_asset, &ALICE, 100
    ));
    assert_noop!(
      Governance::submit_signed_proposal(
        RuntimeOrigin::signed(ALICE),
        PROTOCOL_GOVERNANCE_DOMAIN,
        119,
        pallet_governance::ProposalCadenceMode::Ordinary,
        Kind::L2ParameterChange,
        hash
      ),
      pallet_governance::Error::<Runtime>::ProposalSubmitterNotPrimaryEligible
    );
    assert_ok!(create_test_asset(0, &ALICE));
    assert_ok!(mint_tokens(0, &ALICE, &BOB, 1_000));
    assert_ok!(Staking::register_staking_asset(RuntimeOrigin::root(), 0));
    assert_ok!(Staking::stake(RuntimeOrigin::signed(BOB), 0, 500));
    let payer_before = Balances::free_balance(BOB);
    let sink_before = Balances::free_balance(actor_fee_sink_account());
    assert_ok!(Governance::submit_signed_proposal(
      RuntimeOrigin::signed(BOB),
      PROTOCOL_GOVERNANCE_DOMAIN,
      119,
      pallet_governance::ProposalCadenceMode::Ordinary,
      Kind::L2ParameterChange,
      hash
    ));
    assert_eq!(Balances::free_balance(BOB), payer_before - fee);
    assert_eq!(
      Balances::free_balance(actor_fee_sink_account()),
      sink_before + fee
    );
    assert_eq!(
      Governance::proposal_author(PROTOCOL_GOVERNANCE_DOMAIN, 119),
      Some(BOB)
    );
    assert!(
      !Actors::user_creation_enabled(),
      "submission has no parameter effect"
    );
    assert!(Actors::global_circuit_breaker());
  });
}

#[test]
fn l2_parameter_change_updates_router_fee_via_governance_executor() {
  new_test_ext().execute_with(|| {
    let approved_epoch = 1;
    let executed_epoch = ordinary_enactment_epoch(approved_epoch);
    let new_fee = polkadot_sdk::sp_runtime::Perbill::from_percent(1);
    let call: crate::RuntimeCall =
      pallet_deos_router::Call::<Runtime>::update_router_fee { new_fee }.into();
    let encoded_call = call.encode();
    let payload_hash = <Runtime as frame_system::Config>::Hashing::hash(&encoded_call);
    assert_ok!(Preimage::note_preimage(
      RuntimeOrigin::signed(ALICE),
      encoded_call,
    ));
    assert_ne!(DeosRouter::router_fee(), new_fee);
    assert_ok!(Governance::submit_proposal(
      RuntimeOrigin::root(),
      PROTOCOL_GOVERNANCE_DOMAIN,
      102,
      ALICE,
      pallet_governance::ProposalCadenceMode::Ordinary,
      pallet_governance::ProposalPayloadKind::L2ParameterChange,
      payload_hash,
    ));
    resolve_root_action_proposal(102);
    assert_eq!(DeosRouter::router_fee(), new_fee);
    assert_eq!(
      Governance::finalized_proposal_outcome(PROTOCOL_GOVERNANCE_DOMAIN, 102),
      Some(approved_outcome(
        approved_epoch,
        1,
        pallet_governance::ProposalEnactmentOutcome::Enacted {
          epoch: executed_epoch
        },
      ))
    );
    assert!(System::events().iter().any(|record| {
      record.event
        == RuntimeEvent::Governance(pallet_governance::Event::ProposalParameterChangeExecuted {
          domain: PROTOCOL_GOVERNANCE_DOMAIN,
          item_id: 102,
          approved_epoch,
          executed_epoch,
          surface: pallet_governance::ProposalParameterChangeSurface::RouterFee,
        })
    }));
  });
}

#[test]
fn l2_parameter_change_rejects_router_fee_above_runtime_bound() {
  new_test_ext().execute_with(|| {
    let initial_fee = DeosRouter::router_fee();
    let new_fee = polkadot_sdk::sp_runtime::Perbill::from_percent(2);
    let call: crate::RuntimeCall =
      pallet_deos_router::Call::<Runtime>::update_router_fee { new_fee }.into();
    let encoded_call = call.encode();
    let payload_hash = <Runtime as frame_system::Config>::Hashing::hash(&encoded_call);
    assert_ok!(Preimage::note_preimage(
      RuntimeOrigin::signed(ALICE),
      encoded_call,
    ));
    assert_ok!(Governance::submit_proposal(
      RuntimeOrigin::root(),
      PROTOCOL_GOVERNANCE_DOMAIN,
      113,
      ALICE,
      pallet_governance::ProposalCadenceMode::Ordinary,
      pallet_governance::ProposalPayloadKind::L2ParameterChange,
      payload_hash,
    ));
    resolve_root_action_proposal(113);
    assert_eq!(DeosRouter::router_fee(), initial_fee);
    assert_eq!(
      Governance::proposal_execution_detail(PROTOCOL_GOVERNANCE_DOMAIN, 113),
      Some(pallet_governance::ProposalExecutionDetail::Failed(
        pallet_governance::ProposalExecutionFailureReason::DispatchFailed,
      ))
    );
  });
}

#[test]
#[cfg(not(feature = "runtime-benchmarks"))]
fn governance_reject_proposal_proves_original_active_and_absent_finalized_index() {
  use codec::Encode;
  use pallet_governance::{
    ActiveProposalIdsByDomain, ActiveProposals, FinalizedProposalIdsByDomain,
    ProposalAuthorsByItem, ProposalMaturityReservedAt,
  };
  use polkadot_sdk::{
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let mut ext = new_test_ext();
  let (old_active, old_record, old_author, _old_reservation) = ext.execute_with(|| {
    assert_ok!(Governance::submit_proposal(
      RuntimeOrigin::root(),
      TACTICAL_GOVERNANCE_DOMAIN,
      101,
      ALICE,
      pallet_governance::ProposalCadenceMode::Ordinary,
      pallet_governance::ProposalPayloadKind::L2SignalToL1,
      crate::Hash::repeat_byte(17),
    ));
    (
      ActiveProposalIdsByDomain::<Runtime>::get(TACTICAL_GOVERNANCE_DOMAIN).encode(),
      ActiveProposals::<Runtime>::get(TACTICAL_GOVERNANCE_DOMAIN, 101)
        .expect("active proposal record")
        .encode(),
      ProposalAuthorsByItem::<Runtime>::get(TACTICAL_GOVERNANCE_DOMAIN, 101)
        .expect("active proposal author")
        .encode(),
      ProposalMaturityReservedAt::<Runtime>::get(TACTICAL_GOVERNANCE_DOMAIN, 101)
        .expect("active maturity reservation")
        .encode(),
    )
  });
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let active_key = ActiveProposalIdsByDomain::<Runtime>::hashed_key_for(TACTICAL_GOVERNANCE_DOMAIN);
  let finalized_key =
    FinalizedProposalIdsByDomain::<Runtime>::hashed_key_for(TACTICAL_GOVERNANCE_DOMAIN);
  let active_record_key =
    ActiveProposals::<Runtime>::hashed_key_for(TACTICAL_GOVERNANCE_DOMAIN, 101);
  let author_key =
    ProposalAuthorsByItem::<Runtime>::hashed_key_for(TACTICAL_GOVERNANCE_DOMAIN, 101);
  let reservation_key =
    ProposalMaturityReservedAt::<Runtime>::hashed_key_for(TACTICAL_GOVERNANCE_DOMAIN, 101);
  let finalized_proposal_key = pallet_governance::FinalizedProposals::<Runtime>::hashed_key_for(
    TACTICAL_GOVERNANCE_DOMAIN,
    101,
  );
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    assert_ok!(Governance::reject_proposal(
      RuntimeOrigin::root(),
      TACTICAL_GOVERNANCE_DOMAIN,
      101,
    ));
  });
  ext.execute_with(|| {
    assert!(
      !ActiveProposalIdsByDomain::<Runtime>::get(TACTICAL_GOVERNANCE_DOMAIN).contains(&101u32)
    );
    assert!(
      FinalizedProposalIdsByDomain::<Runtime>::get(TACTICAL_GOVERNANCE_DOMAIN).contains(&101u32)
    );
    assert!(
      pallet_governance::FinalizedProposals::<Runtime>::get(TACTICAL_GOVERNANCE_DOMAIN, 101)
        .is_some()
    );
    assert!(!ActiveProposals::<Runtime>::contains_key(
      TACTICAL_GOVERNANCE_DOMAIN,
      101
    ));
    assert!(!ProposalAuthorsByItem::<Runtime>::contains_key(
      TACTICAL_GOVERNANCE_DOMAIN,
      101
    ));
    assert!(!ProposalMaturityReservedAt::<Runtime>::contains_key(
      TACTICAL_GOVERNANCE_DOMAIN,
      101
    ));
  });
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  let read = |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
  assert_eq!(read(&active_key).unwrap(), Some(old_active));
  assert_eq!(read(&finalized_key).unwrap(), None);
  assert_eq!(read(&finalized_proposal_key).unwrap(), None);
  assert_eq!(read(&active_record_key).unwrap(), Some(old_record));
  assert_eq!(read(&author_key).unwrap(), Some(old_author));
  assert!(read(&reservation_key).is_err());
}

#[test]
#[cfg(not(feature = "runtime-benchmarks"))]
fn governance_resolve_from_votes_proves_original_active_and_absent_finalized_index() {
  use codec::Encode;
  use pallet_governance::{
    ActiveProposalIdsByDomain, ActiveProposals, FinalizedProposalIdsByDomain,
    ProposalAuthorsByItem, ProposalMaturityReservedAt,
  };
  use polkadot_sdk::{
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let mut ext = new_test_ext();
  let (old_active, old_record, old_author, old_reservation) = ext.execute_with(|| {
    System::set_block_number(1);
    assert_ok!(Governance::submit_proposal(
      RuntimeOrigin::root(),
      TACTICAL_GOVERNANCE_DOMAIN,
      104,
      ALICE,
      pallet_governance::ProposalCadenceMode::Ordinary,
      pallet_governance::ProposalPayloadKind::L2SignalToL1,
      crate::Hash::repeat_byte(20),
    ));
    let maturity = Governance::proposal_scheduled_maturity_epoch(TACTICAL_GOVERNANCE_DOMAIN, 104)
      .expect("submitted proposal has maturity epoch");
    System::set_block_number(maturity.saturating_add(1));
    (
      ActiveProposalIdsByDomain::<Runtime>::get(TACTICAL_GOVERNANCE_DOMAIN).encode(),
      ActiveProposals::<Runtime>::get(TACTICAL_GOVERNANCE_DOMAIN, 104)
        .expect("active proposal record")
        .encode(),
      ProposalAuthorsByItem::<Runtime>::get(TACTICAL_GOVERNANCE_DOMAIN, 104)
        .expect("active proposal author")
        .encode(),
      ProposalMaturityReservedAt::<Runtime>::get(TACTICAL_GOVERNANCE_DOMAIN, 104)
        .expect("active maturity reservation")
        .encode(),
    )
  });
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let active_key = ActiveProposalIdsByDomain::<Runtime>::hashed_key_for(TACTICAL_GOVERNANCE_DOMAIN);
  let finalized_key =
    FinalizedProposalIdsByDomain::<Runtime>::hashed_key_for(TACTICAL_GOVERNANCE_DOMAIN);
  let active_record_key =
    ActiveProposals::<Runtime>::hashed_key_for(TACTICAL_GOVERNANCE_DOMAIN, 104);
  let author_key =
    ProposalAuthorsByItem::<Runtime>::hashed_key_for(TACTICAL_GOVERNANCE_DOMAIN, 104);
  let reservation_key =
    ProposalMaturityReservedAt::<Runtime>::hashed_key_for(TACTICAL_GOVERNANCE_DOMAIN, 104);
  let finalized_proposal_key = pallet_governance::FinalizedProposals::<Runtime>::hashed_key_for(
    TACTICAL_GOVERNANCE_DOMAIN,
    104,
  );
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    assert_ok!(Governance::resolve_proposal_from_votes(
      RuntimeOrigin::root(),
      TACTICAL_GOVERNANCE_DOMAIN,
      104,
    ));
  });
  ext.execute_with(|| {
    assert!(
      !ActiveProposalIdsByDomain::<Runtime>::get(TACTICAL_GOVERNANCE_DOMAIN).contains(&104u32)
    );
    assert!(
      FinalizedProposalIdsByDomain::<Runtime>::get(TACTICAL_GOVERNANCE_DOMAIN).contains(&104u32)
    );
    assert!(!ActiveProposals::<Runtime>::contains_key(
      TACTICAL_GOVERNANCE_DOMAIN,
      104
    ));
    assert!(!ProposalAuthorsByItem::<Runtime>::contains_key(
      TACTICAL_GOVERNANCE_DOMAIN,
      104
    ));
    assert!(!ProposalMaturityReservedAt::<Runtime>::contains_key(
      TACTICAL_GOVERNANCE_DOMAIN,
      104
    ));
  });
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  let read = |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
  assert_eq!(read(&active_key).unwrap(), Some(old_active));
  assert_eq!(read(&finalized_key).unwrap(), None);
  assert_eq!(read(&finalized_proposal_key).unwrap(), None);
  assert_eq!(read(&active_record_key).unwrap(), Some(old_record));
  assert_eq!(read(&author_key).unwrap(), Some(old_author));
  assert_eq!(read(&reservation_key).unwrap(), Some(old_reservation));
}

#[test]
#[cfg(not(feature = "runtime-benchmarks"))]
fn governance_force_resolve_proposal_proves_original_active_and_absent_finalized_index() {
  use codec::Encode;
  use pallet_governance::{
    ActiveProposalIdsByDomain, ActiveProposals, FinalizedProposalIdsByDomain,
    ProposalAuthorsByItem, ProposalMaturityReservedAt,
  };
  use polkadot_sdk::{
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let mut ext = new_test_ext();
  let (old_active, old_record, old_author, old_reservation) = ext.execute_with(|| {
    System::set_block_number(1);
    assert_ok!(Governance::submit_proposal(
      RuntimeOrigin::root(),
      TACTICAL_GOVERNANCE_DOMAIN,
      103,
      ALICE,
      pallet_governance::ProposalCadenceMode::Ordinary,
      pallet_governance::ProposalPayloadKind::L2SignalToL1,
      crate::Hash::repeat_byte(19),
    ));
    let maturity = Governance::proposal_scheduled_maturity_epoch(TACTICAL_GOVERNANCE_DOMAIN, 103)
      .expect("submitted proposal has maturity epoch");
    System::set_block_number(maturity.saturating_add(1));
    (
      ActiveProposalIdsByDomain::<Runtime>::get(TACTICAL_GOVERNANCE_DOMAIN).encode(),
      ActiveProposals::<Runtime>::get(TACTICAL_GOVERNANCE_DOMAIN, 103)
        .expect("active proposal record")
        .encode(),
      ProposalAuthorsByItem::<Runtime>::get(TACTICAL_GOVERNANCE_DOMAIN, 103)
        .expect("active proposal author")
        .encode(),
      ProposalMaturityReservedAt::<Runtime>::get(TACTICAL_GOVERNANCE_DOMAIN, 103)
        .expect("active maturity reservation")
        .encode(),
    )
  });
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let active_key = ActiveProposalIdsByDomain::<Runtime>::hashed_key_for(TACTICAL_GOVERNANCE_DOMAIN);
  let finalized_key =
    FinalizedProposalIdsByDomain::<Runtime>::hashed_key_for(TACTICAL_GOVERNANCE_DOMAIN);
  let active_record_key =
    ActiveProposals::<Runtime>::hashed_key_for(TACTICAL_GOVERNANCE_DOMAIN, 103);
  let author_key =
    ProposalAuthorsByItem::<Runtime>::hashed_key_for(TACTICAL_GOVERNANCE_DOMAIN, 103);
  let reservation_key =
    ProposalMaturityReservedAt::<Runtime>::hashed_key_for(TACTICAL_GOVERNANCE_DOMAIN, 103);
  let finalized_proposal_key = pallet_governance::FinalizedProposals::<Runtime>::hashed_key_for(
    TACTICAL_GOVERNANCE_DOMAIN,
    103,
  );
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    assert_ok!(Governance::force_resolve_proposal_from_votes(
      RuntimeOrigin::root(),
      TACTICAL_GOVERNANCE_DOMAIN,
      103,
    ));
  });
  ext.execute_with(|| {
    assert!(
      !ActiveProposalIdsByDomain::<Runtime>::get(TACTICAL_GOVERNANCE_DOMAIN).contains(&103u32)
    );
    assert!(
      FinalizedProposalIdsByDomain::<Runtime>::get(TACTICAL_GOVERNANCE_DOMAIN).contains(&103u32)
    );
    assert!(!ActiveProposals::<Runtime>::contains_key(
      TACTICAL_GOVERNANCE_DOMAIN,
      103
    ));
    assert!(!ProposalAuthorsByItem::<Runtime>::contains_key(
      TACTICAL_GOVERNANCE_DOMAIN,
      103
    ));
    assert!(!ProposalMaturityReservedAt::<Runtime>::contains_key(
      TACTICAL_GOVERNANCE_DOMAIN,
      103
    ));
  });
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  let read = |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
  assert_eq!(read(&active_key).unwrap(), Some(old_active));
  assert_eq!(read(&finalized_key).unwrap(), None);
  assert_eq!(read(&finalized_proposal_key).unwrap(), None);
  assert_eq!(read(&active_record_key).unwrap(), Some(old_record));
  assert_eq!(read(&author_key).unwrap(), Some(old_author));
  assert_eq!(read(&reservation_key).unwrap(), Some(old_reservation));
}

#[test]
#[cfg(not(feature = "runtime-benchmarks"))]
fn governance_requeue_proposal_proves_original_maturity_bucket_and_reservation() {
  use codec::Encode;
  use pallet_governance::{ProposalMaturityBuckets, ProposalMaturityReservedAt};
  use polkadot_sdk::{
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let mut ext = new_test_ext();
  let (natural_epoch, old_bucket, old_reservation) = ext.execute_with(|| {
    System::set_block_number(1);
    assert_ok!(Governance::submit_proposal(
      RuntimeOrigin::root(),
      TACTICAL_GOVERNANCE_DOMAIN,
      102,
      ALICE,
      pallet_governance::ProposalCadenceMode::Ordinary,
      pallet_governance::ProposalPayloadKind::L2SignalToL1,
      crate::Hash::repeat_byte(18),
    ));
    let natural_epoch =
      Governance::proposal_scheduled_maturity_epoch(TACTICAL_GOVERNANCE_DOMAIN, 102)
        .expect("submitted proposal has maturity epoch");
    let bucket = ProposalMaturityBuckets::<Runtime>::get(natural_epoch).encode();
    let reservation = ProposalMaturityReservedAt::<Runtime>::get(TACTICAL_GOVERNANCE_DOMAIN, 102)
      .expect("submitted proposal has reservation")
      .encode();
    System::set_block_number(natural_epoch.saturating_add(5));
    (natural_epoch, bucket, reservation)
  });
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let old_bucket_key = ProposalMaturityBuckets::<Runtime>::hashed_key_for(natural_epoch);
  let reservation_key =
    ProposalMaturityReservedAt::<Runtime>::hashed_key_for(TACTICAL_GOVERNANCE_DOMAIN, 102);
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    assert_ok!(Governance::requeue_proposal_for_auto_finalization(
      RuntimeOrigin::root(),
      TACTICAL_GOVERNANCE_DOMAIN,
      102,
    ));
  });
  let (target_epoch, new_reservation) = ext.execute_with(|| {
    let target = Governance::proposal_scheduled_maturity_epoch(TACTICAL_GOVERNANCE_DOMAIN, 102)
      .expect("requeued proposal has maturity epoch");
    assert_ne!(target, natural_epoch);
    assert!(
      !ProposalMaturityBuckets::<Runtime>::get(natural_epoch)
        .iter()
        .any(|touch| { touch.domain == TACTICAL_GOVERNANCE_DOMAIN && touch.item_id == 102 })
    );
    assert!(
      ProposalMaturityBuckets::<Runtime>::get(target)
        .iter()
        .any(|touch| { touch.domain == TACTICAL_GOVERNANCE_DOMAIN && touch.item_id == 102 })
    );
    (
      target,
      ProposalMaturityReservedAt::<Runtime>::get(TACTICAL_GOVERNANCE_DOMAIN, 102)
        .expect("requeued reservation"),
    )
  });
  assert_eq!(new_reservation, target_epoch);
  let target_bucket_key = ProposalMaturityBuckets::<Runtime>::hashed_key_for(target_epoch);
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  let read = |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
  assert_eq!(read(&old_bucket_key).unwrap(), Some(old_bucket));
  assert_eq!(read(&reservation_key).unwrap(), Some(old_reservation));
  assert_eq!(read(&target_bucket_key).unwrap(), None);
}

#[test]
#[cfg(not(feature = "runtime-benchmarks"))]
fn governance_resolve_proposal_proves_original_active_and_absent_finalized_index() {
  use codec::Encode;
  use pallet_governance::{
    ActiveProposalIdsByDomain, ActiveProposals, FinalizedProposalIdsByDomain, PendingEnactments,
    ProposalAuthorsByItem, ProposalAuthorshipTotalsByAccount, ProposalMaturityReservedAt,
    ProposalPendingEnactmentAt,
  };
  use polkadot_sdk::{
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let mut ext = new_test_ext();
  let (old_active, old_record, old_author, old_reservation, old_authorship) =
    ext.execute_with(|| {
      assert_ok!(Governance::submit_proposal(
        RuntimeOrigin::root(),
        TACTICAL_GOVERNANCE_DOMAIN,
        101,
        ALICE,
        pallet_governance::ProposalCadenceMode::Ordinary,
        pallet_governance::ProposalPayloadKind::L2SignalToL1,
        crate::Hash::repeat_byte(17),
      ));
      (
        ActiveProposalIdsByDomain::<Runtime>::get(TACTICAL_GOVERNANCE_DOMAIN).encode(),
        ActiveProposals::<Runtime>::get(TACTICAL_GOVERNANCE_DOMAIN, 101)
          .expect("active proposal record")
          .encode(),
        ProposalAuthorsByItem::<Runtime>::get(TACTICAL_GOVERNANCE_DOMAIN, 101)
          .expect("active proposal author")
          .encode(),
        ProposalMaturityReservedAt::<Runtime>::get(TACTICAL_GOVERNANCE_DOMAIN, 101)
          .expect("active maturity reservation")
          .encode(),
        ProposalAuthorshipTotalsByAccount::<Runtime>::get(TACTICAL_GOVERNANCE_DOMAIN, &ALICE)
          .encode(),
      )
    });
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let active_key = ActiveProposalIdsByDomain::<Runtime>::hashed_key_for(TACTICAL_GOVERNANCE_DOMAIN);
  let finalized_key =
    FinalizedProposalIdsByDomain::<Runtime>::hashed_key_for(TACTICAL_GOVERNANCE_DOMAIN);
  let active_record_key =
    ActiveProposals::<Runtime>::hashed_key_for(TACTICAL_GOVERNANCE_DOMAIN, 101);
  let author_key =
    ProposalAuthorsByItem::<Runtime>::hashed_key_for(TACTICAL_GOVERNANCE_DOMAIN, 101);
  let reservation_key =
    ProposalMaturityReservedAt::<Runtime>::hashed_key_for(TACTICAL_GOVERNANCE_DOMAIN, 101);
  let finalized_proposal_key = pallet_governance::FinalizedProposals::<Runtime>::hashed_key_for(
    TACTICAL_GOVERNANCE_DOMAIN,
    101,
  );
  let pending_list_key = PendingEnactments::<Runtime>::hashed_key();
  let pending_item_key =
    ProposalPendingEnactmentAt::<Runtime>::hashed_key_for(TACTICAL_GOVERNANCE_DOMAIN, 101);
  let authorship_key = ProposalAuthorshipTotalsByAccount::<Runtime>::hashed_key_for(
    TACTICAL_GOVERNANCE_DOMAIN,
    &ALICE,
  );
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    let winners =
      polkadot_sdk::frame_support::BoundedVec::try_from(vec![ALICE]).expect("proposal winners fit");
    assert_ok!(Governance::resolve_proposal(
      RuntimeOrigin::root(),
      TACTICAL_GOVERNANCE_DOMAIN,
      101,
      winners,
    ));
  });
  ext.execute_with(|| {
    assert!(
      !ActiveProposalIdsByDomain::<Runtime>::get(TACTICAL_GOVERNANCE_DOMAIN).contains(&101u32)
    );
    assert!(
      FinalizedProposalIdsByDomain::<Runtime>::get(TACTICAL_GOVERNANCE_DOMAIN).contains(&101u32)
    );
    assert!(!ActiveProposals::<Runtime>::contains_key(
      TACTICAL_GOVERNANCE_DOMAIN,
      101
    ));
    assert!(!ProposalAuthorsByItem::<Runtime>::contains_key(
      TACTICAL_GOVERNANCE_DOMAIN,
      101
    ));
    assert!(!ProposalMaturityReservedAt::<Runtime>::contains_key(
      TACTICAL_GOVERNANCE_DOMAIN,
      101
    ));
    assert_eq!(
      ProposalPendingEnactmentAt::<Runtime>::get(TACTICAL_GOVERNANCE_DOMAIN, 101),
      Some(ordinary_enactment_epoch(1))
    );
    assert_eq!(PendingEnactments::<Runtime>::get().len(), 1);
    assert_ne!(
      ProposalAuthorshipTotalsByAccount::<Runtime>::get(TACTICAL_GOVERNANCE_DOMAIN, &ALICE)
        .encode(),
      old_authorship
    );
  });
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  let read = |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
  assert_eq!(read(&active_key).unwrap(), Some(old_active));
  assert_eq!(read(&finalized_key).unwrap(), None);
  assert_eq!(read(&finalized_proposal_key).unwrap(), None);
  assert_eq!(read(&active_record_key).unwrap(), Some(old_record));
  assert_eq!(read(&author_key).unwrap(), Some(old_author));
  assert_eq!(read(&reservation_key).unwrap(), Some(old_reservation));
  assert_eq!(read(&authorship_key).unwrap(), Some(old_authorship));
  assert_eq!(read(&pending_item_key).unwrap(), None);
  assert_eq!(read(&pending_list_key).unwrap(), None);
}

#[test]
fn l2_signal_to_l1_finalizes_with_explicit_advisory_kind() {
  new_test_ext().execute_with(|| {
    let approved_epoch = 1;
    let finalized_epoch = ordinary_enactment_epoch(approved_epoch);
    let payload_hash = crate::Hash::repeat_byte(17);
    assert_ok!(Governance::submit_proposal(
      RuntimeOrigin::root(),
      TACTICAL_GOVERNANCE_DOMAIN,
      101,
      ALICE,
      pallet_governance::ProposalCadenceMode::Ordinary,
      pallet_governance::ProposalPayloadKind::L2SignalToL1,
      payload_hash,
    ));
    let winners = polkadot_sdk::frame_support::BoundedVec::try_from(vec![ALICE])
      .expect("proposal winners must fit runtime bound");
    assert_ok!(Governance::resolve_proposal(
      RuntimeOrigin::root(),
      TACTICAL_GOVERNANCE_DOMAIN,
      101,
      winners,
    ));
    service_pending_enactment(TACTICAL_GOVERNANCE_DOMAIN, 101);
    assert_eq!(
      Governance::finalized_proposal_outcome(TACTICAL_GOVERNANCE_DOMAIN, 101),
      Some(approved_outcome(
        approved_epoch,
        1,
        pallet_governance::ProposalEnactmentOutcome::AdvisoryFinalized {
          epoch: finalized_epoch,
        },
      ))
    );
    assert!(System::events().iter().any(|record| {
      record.event
        == RuntimeEvent::Governance(pallet_governance::Event::ProposalAdvisoryFinalized {
          domain: TACTICAL_GOVERNANCE_DOMAIN,
          item_id: 101,
          approved_epoch,
          finalized_epoch,
          payload_kind: pallet_governance::ProposalPayloadKind::L2SignalToL1,
        })
    }));
  });
}

fn approve_capacity_invoice(
  asset: u32,
  base: u128,
  item: u32,
  vote: pallet_governance::ProposalVoteKind,
) -> u32 {
  let payload = TacticalTreasuryInvoicePayload {
    beneficiary: BOB,
    payout_asset: asset,
    base_amount: base,
    invoice_cid: invoice_cid(),
    treasury_account: invoice_treasury(),
  };
  approve_invoice_preimage(payload.encode(), item, vote)
}

fn approve_invoice_preimage(
  bytes: Vec<u8>,
  item: u32,
  vote: pallet_governance::ProposalVoteKind,
) -> u32 {
  let hash = <Runtime as frame_system::Config>::Hashing::hash(&bytes);
  if <Preimage as polkadot_sdk::frame_support::traits::PreimageProvider<crate::Hash>>::get_preimage(
    &hash,
  )
  .is_none()
  {
    assert_ok!(Preimage::note_preimage(RuntimeOrigin::signed(ALICE), bytes));
  }
  assert_ok!(Governance::submit_proposal(
    RuntimeOrigin::root(),
    TACTICAL_GOVERNANCE_DOMAIN,
    item,
    ALICE,
    pallet_governance::ProposalCadenceMode::Ordinary,
    pallet_governance::ProposalPayloadKind::L2TreasurySpend,
    hash
  ));
  let approved = advance_to_primary_open();
  assert_ok!(Governance::cast_vote(
    RuntimeOrigin::signed(ALICE),
    TACTICAL_GOVERNANCE_DOMAIN,
    item,
    vote
  ));
  assert_ok!(Governance::resolve_proposal(
    RuntimeOrigin::root(),
    TACTICAL_GOVERNANCE_DOMAIN,
    item,
    polkadot_sdk::frame_support::BoundedVec::try_from(vec![ALICE]).unwrap()
  ));
  approved
}

#[test]
fn l2_treasury_spend_admission_and_enactment_share_exact_decoder() {
  use pallet_governance::{
    ProposalExecutionDetail as Detail, ProposalExecutionFailureReason as Failure,
    ProposalPayloadKind as Kind, ProposalPreimageAdmissionError as Admission,
  };
  for case in 0..5 {
    new_test_ext().execute_with(|| {
      let treasury = Actors::sovereign_account_id_system(
        primitives::ecosystem::actor_ids::BLDR_TREASURY_ACTORS_ID,
      );
      let asset = 0x2000_0042u32;
      assert_ok!(Assets::force_create(
        RuntimeOrigin::root(),
        asset,
        MultiAddress::Id(ALICE),
        true,
        1
      ));
      assert_ok!(<Assets as FungiblesMutate<crate::AccountId>>::mint_into(
        asset, &treasury, 300
      ));
      let mut bytes = TacticalTreasuryInvoicePayload {
        beneficiary: BOB,
        payout_asset: asset,
        base_amount: 100,
        invoice_cid: invoice_cid(),
        treasury_account: invoice_treasury(),
      }
      .encode();
      match case {
        0 => {}
        1 => bytes.push(0),
        2 => {
          bytes.pop();
        }
        3 => {
          bytes[1] = b'Q';
        }
        4 => bytes.clear(),
        _ => unreachable!(),
      }
      let hash = <Runtime as frame_system::Config>::Hashing::hash(&bytes);
      let validated = RuntimeProposalPayloadPreimageProvider::validate_for_witness(
        TACTICAL_GOVERNANCE_DOMAIN,
        Kind::L2TreasurySpend,
        &hash,
        &bytes,
      );
      if case == 0 {
        assert!(validated.is_ok());
        assert_eq!(
          RuntimeProposalPayloadPreimageProvider::validate_for_witness(
            PROTOCOL_GOVERNANCE_DOMAIN,
            Kind::L2TreasurySpend,
            &hash,
            &bytes,
          ),
          Err(Admission::Incompatible)
        );
      } else {
        assert_eq!(validated, Err(Admission::Invalid));
      }
      approve_invoice_preimage(bytes, 106, pallet_governance::ProposalVoteKind::Approve);
      let ledger = || {
        (
          Assets::balance(asset, &treasury),
          Assets::balance(asset, &BOB),
          Assets::total_issuance(asset),
          System::account(&actor_fee_sink_account()),
        )
      };
      let before = ledger();
      let root = || polkadot_sdk::sp_io::storage::root(polkadot_sdk::sp_runtime::StateVersion::V1);
      let before_root = root();
      if case == 0 {
        assert!(matches!(
          RuntimeProposalPayloadExecutor::execute(
            PROTOCOL_GOVERNANCE_DOMAIN,
            106,
            Kind::L2TreasurySpend,
            hash,
          ),
          Err(Failure::UnsupportedDomain)
        ));
        assert_eq!(root(), before_root);
      } else {
        assert!(
          matches!(
            RuntimeProposalPayloadExecutor::execute(
              TACTICAL_GOVERNANCE_DOMAIN,
              106,
              Kind::L2TreasurySpend,
              hash,
            ),
            Err(Failure::InvalidPreimage)
          ),
          "malformed case={case} must refuse before any payout"
        );
        assert_eq!(root(), before_root);
        assert_eq!(ledger(), before);
      }
      service_pending_enactment(TACTICAL_GOVERNANCE_DOMAIN, 106);
      let detail = Governance::proposal_execution_detail(TACTICAL_GOVERNANCE_DOMAIN, 106);
      if case == 0 {
        assert!(matches!(detail, Some(Detail::Succeeded(_))));
        assert_eq!(
          (
            Assets::balance(asset, &treasury),
            Assets::balance(asset, &BOB)
          ),
          (200, 100)
        );
        assert_eq!(Assets::total_issuance(asset), before.2);
        assert_eq!(System::account(&actor_fee_sink_account()), before.3);
      } else {
        assert_eq!(detail, Some(Detail::Failed(Failure::InvalidPreimage)));
        assert_eq!(ledger(), before);
      }
    });
  }
}

#[cfg(feature = "runtime-benchmarks")]
#[test]
fn invoice_vote_benchmark_executes_all_marked_cases_on_reference_host() {
  for case in 0..=4 {
    new_test_ext().execute_with(|| {
      Governance::verify_invoice_vote_benchmark(case).unwrap();
    });
  }
}

#[cfg(feature = "runtime-benchmarks")]
#[test]
fn pending_benchmark_fixtures_preserve_ordinary_delay_on_reference_host() {
  for refusal in [None, Some(false), Some(true)] {
    new_test_ext().execute_with(|| {
      let before_service = || {
        let now = System::block_number();
        let delay = <Runtime as pallet_governance::Config>::ProposalEnactmentDelay::get();
        assert_eq!(now, 1 + delay);
        let members = pallet_governance::PendingEnactments::<Runtime>::get();
        let visits = <Runtime as pallet_governance::Config>::MaxPendingEnactmentsPerBlock::get();
        let capacity = <Runtime as pallet_governance::Config>::MaxPendingEnactments::get();
        assert_eq!(
          members.len(),
          if refusal.is_some() { capacity } else { visits } as usize
        );
        let mut due_count = 0;
        for member in members {
          let record =
            pallet_governance::FinalizedProposals::<Runtime>::get(member.domain, member.item_id)
              .unwrap();
          let pallet_governance::FinalizedProposalOutcome::Approved {
            approval,
            enactment: pallet_governance::ProposalEnactmentOutcome::NotAttempted,
          } = record.outcome
          else {
            panic!("source must be approved and pending")
          };
          let due =
            Governance::proposal_pending_enactment_at(member.domain, member.item_id).unwrap();
          assert_eq!(due, approval.approved_epoch + delay);
          assert!(approval.approved_epoch <= now);
          due_count += u32::from(due <= now);
        }
        assert_eq!(due_count, visits);
      };
      pallet_governance::Pallet::<Runtime>::verify_pending_enactment_benchmark(
        refusal,
        &before_service,
      )
      .unwrap();
    });
  }
}

#[cfg(feature = "runtime-benchmarks")]
#[test]
fn pending_full_topology_prepares_a_lifted_epoch_for_the_actual_hook() {
  type W = crate::weights::pallet_governance::SubstrateWeight<Runtime>;
  let delay = <Runtime as pallet_governance::Config>::ProposalEnactmentDelay::get();
  assert!(delay > 0);
  for invalid in [delay - 1, delay] {
    new_test_ext().execute_with(|| {
      let before = polkadot_sdk::sp_io::storage::root(polkadot_sdk::sp_runtime::StateVersion::V1);
      assert!(matches!(
        Governance::prepare_full_pending_enactment_hook(invalid, false, None),
        Err(polkadot_sdk::frame_benchmarking::BenchmarkError::Skip)
      ));
      assert_eq!(
        polkadot_sdk::sp_io::storage::root(polkadot_sdk::sp_runtime::StateVersion::V1),
        before
      );
    });
  }
  new_test_ext().execute_with(|| {
    let retention =
      <Runtime as pallet_governance::Config>::FinalizedProposalOutcomeRetentionEpochs::get();
    assert!(retention > 0);
    let overflow_epoch = u32::MAX - retention + 1;
    let before = polkadot_sdk::sp_io::storage::root(polkadot_sdk::sp_runtime::StateVersion::V1);
    assert!(Governance::prepare_full_pending_enactment_hook(overflow_epoch, false, None).is_err());
    assert_eq!(
      polkadot_sdk::sp_io::storage::root(polkadot_sdk::sp_runtime::StateVersion::V1),
      before
    );
  });
  for refused in [false, true] {
    new_test_ext().execute_with(|| {
      let now = 1 + delay + 17;
      // Prepared pending-only history context, not a public history or maximal joint phase.
      pallet_governance::LastProcessedEpoch::<Runtime>::put(now);
      let verify_pending_topology = Governance::prepare_full_pending_enactment_hook(now, refused, None).unwrap();
      let capacity = <Runtime as pallet_governance::Config>::MaxPendingEnactments::get();
      let visits = <Runtime as pallet_governance::Config>::MaxPendingEnactmentsPerBlock::get();
      let members = pallet_governance::PendingEnactments::<Runtime>::get();
      assert_eq!(members.len(), capacity as usize);
      assert_eq!(System::block_number(), now);
      assert_eq!(pallet_governance::PendingEnactmentCursor::<Runtime>::get(), capacity - visits);
      assert!(!pallet_deos_actors::UserCreationEnabled::<Runtime>::get(), "preparation must not dispatch the pending effect");
      for (index, member) in members.iter().enumerate() {
        let due = if index >= (capacity - visits) as usize { now } else { now + 1 };
        let expected_approval = due - delay;
        let record = pallet_governance::FinalizedProposals::<Runtime>::get(member.domain, member.item_id).unwrap();
        assert!(matches!(record.outcome, pallet_governance::FinalizedProposalOutcome::Approved { approval, enactment: pallet_governance::ProposalEnactmentOutcome::NotAttempted } if approval.approved_epoch == expected_approval));
        assert!(expected_approval <= now);
        assert_eq!(Governance::proposal_pending_enactment_at(member.domain, member.item_id), Some(due));
      }
      let charged = Governance::on_initialize(now);
      assert_eq!(charged, <W as pallet_governance::WeightInfo>::service_pending_enactments(visits));
      assert_eq!(pallet_governance::LastProcessedEpoch::<Runtime>::get(), now);
      assert_eq!(pallet_deos_actors::UserCreationEnabled::<Runtime>::get(), !refused);
      verify_pending_topology(&[]).unwrap();
      println!("GOVERNANCE_FULL_PENDING_HOOK_SOURCE_V1 {}", serde_json::json!({
        "refused": refused, "epoch": now, "dueApprovalEpoch": now - delay,
        "capacity": capacity, "visits": visits, "preparedWithoutService": true,
        "actualHook": true, "historyAlreadyCompletedAtCurrentEpoch": true,
        "syntheticNotPublicHistoryOrJointMaximum": true,
        "notPhysicalTimingProofOrProductionPrice": true
      }));
    });
  }
}

#[test]
#[cfg(not(feature = "runtime-benchmarks"))]
fn governance_pending_enactment_service_proves_original_pending_domains() {
  use codec::Encode;
  use pallet_governance::{
    FinalizedProposalOutcomeExpiryBuckets, FinalizedProposals, PendingEnactments,
    ProposalPendingEnactmentAt,
  };
  use polkadot_sdk::{
    frame_support::{BoundedVec, traits::Hooks},
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let domain = TACTICAL_GOVERNANCE_DOMAIN;
  let item_id = 101u32;
  let mut ext = new_test_ext();
  let (due, old_pending, old_item, old_finalized) = ext.execute_with(|| {
    assert_ok!(Governance::submit_proposal(
      RuntimeOrigin::root(),
      domain,
      item_id,
      ALICE,
      pallet_governance::ProposalCadenceMode::Ordinary,
      pallet_governance::ProposalPayloadKind::L2SignalToL1,
      crate::Hash::repeat_byte(17),
    ));
    let winners = BoundedVec::try_from(vec![ALICE]).expect("proposal winners fit");
    assert_ok!(Governance::resolve_proposal(
      RuntimeOrigin::root(),
      domain,
      item_id,
      winners,
    ));
    let due = ProposalPendingEnactmentAt::<Runtime>::get(domain, item_id)
      .expect("pending enactment due epoch");
    (
      due,
      PendingEnactments::<Runtime>::get().encode(),
      ProposalPendingEnactmentAt::<Runtime>::get(domain, item_id)
        .expect("pending item")
        .encode(),
      FinalizedProposals::<Runtime>::get(domain, item_id)
        .expect("pending finalized proposal")
        .encode(),
    )
  });
  let (old_last_epoch, old_phase) = ext.execute_with(|| {
    System::set_block_number(due);
    pallet_governance::LastProcessedEpoch::<Runtime>::put(due - 1);
    pallet_governance::CurrentEpochServicePhase::<Runtime>::put(
      pallet_governance::EpochServicePhase::Maturing,
    );
    (
      pallet_governance::LastProcessedEpoch::<Runtime>::get().encode(),
      pallet_governance::CurrentEpochServicePhase::<Runtime>::get().encode(),
    )
  });
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let pending_key = PendingEnactments::<Runtime>::hashed_key();
  let item_key = ProposalPendingEnactmentAt::<Runtime>::hashed_key_for(domain, item_id);
  let finalized_key = FinalizedProposals::<Runtime>::hashed_key_for(domain, item_id);
  let last_epoch_key = pallet_governance::LastProcessedEpoch::<Runtime>::hashed_key();
  let phase_key = pallet_governance::CurrentEpochServicePhase::<Runtime>::hashed_key();
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    Governance::on_initialize(due);
  });
  let expiry = ext.execute_with(|| {
    assert!(ProposalPendingEnactmentAt::<Runtime>::get(domain, item_id).is_none());
    FinalizedProposalOutcomeExpiryBuckets::<Runtime>::iter()
      .find_map(|(epoch, bucket)| (!bucket.is_empty()).then_some(epoch))
      .expect("finalized outcome expiry bucket")
  });
  let outcome_bucket_key = FinalizedProposalOutcomeExpiryBuckets::<Runtime>::hashed_key_for(expiry);
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  let read = |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
  assert_eq!(read(&pending_key).unwrap(), Some(old_pending));
  assert_eq!(read(&item_key).unwrap(), Some(old_item));
  assert_eq!(read(&finalized_key).unwrap(), Some(old_finalized));
  assert_eq!(read(&last_epoch_key).unwrap(), Some(old_last_epoch));
  assert_eq!(read(&phase_key).unwrap(), Some(old_phase));
  assert_eq!(read(&outcome_bucket_key).unwrap(), None);
}

#[test]
#[cfg(not(feature = "runtime-benchmarks"))]
fn governance_maturing_service_proves_original_bucket_and_active_domains() {
  use codec::Encode;
  use pallet_governance::{ActiveProposalIdsByDomain, ActiveProposals, ProposalMaturityBuckets};
  use polkadot_sdk::{
    frame_support::traits::Hooks,
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let domain = TACTICAL_GOVERNANCE_DOMAIN;
  let item_id = 102u32;
  let mut ext = new_test_ext();
  let (maturity, old_bucket, old_active, old_active_ids) = ext.execute_with(|| {
    assert_ok!(Governance::submit_proposal(
      RuntimeOrigin::root(),
      domain,
      item_id,
      ALICE,
      pallet_governance::ProposalCadenceMode::Ordinary,
      pallet_governance::ProposalPayloadKind::L2SignalToL1,
      crate::Hash::repeat_byte(18),
    ));
    let maturity = Governance::proposal_scheduled_maturity_epoch(domain, item_id)
      .expect("proposal maturity epoch");
    System::set_block_number(maturity);
    pallet_governance::LastProcessedEpoch::<Runtime>::put(maturity - 1);
    pallet_governance::CurrentEpochServicePhase::<Runtime>::put(
      pallet_governance::EpochServicePhase::Maturing,
    );
    (
      maturity,
      ProposalMaturityBuckets::<Runtime>::get(maturity).encode(),
      ActiveProposals::<Runtime>::get(domain, item_id)
        .expect("active proposal record")
        .encode(),
      ActiveProposalIdsByDomain::<Runtime>::get(domain).encode(),
    )
  });
  let (old_last_epoch, old_phase) = ext.execute_with(|| {
    (
      pallet_governance::LastProcessedEpoch::<Runtime>::get().encode(),
      pallet_governance::CurrentEpochServicePhase::<Runtime>::get().encode(),
    )
  });
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let bucket_key = ProposalMaturityBuckets::<Runtime>::hashed_key_for(maturity);
  let active_key = ActiveProposals::<Runtime>::hashed_key_for(domain, item_id);
  let active_ids_key = ActiveProposalIdsByDomain::<Runtime>::hashed_key_for(domain);
  let last_epoch_key = pallet_governance::LastProcessedEpoch::<Runtime>::hashed_key();
  let phase_key = pallet_governance::CurrentEpochServicePhase::<Runtime>::hashed_key();
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    Governance::on_initialize(maturity);
  });
  ext.execute_with(|| {
    assert!(ProposalMaturityBuckets::<Runtime>::get(maturity).is_empty());
  });
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  let read = |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
  assert_eq!(read(&bucket_key).unwrap(), Some(old_bucket));
  assert_eq!(read(&active_key).unwrap(), Some(old_active));
  assert_eq!(read(&active_ids_key).unwrap(), Some(old_active_ids));
  assert_eq!(read(&last_epoch_key).unwrap(), Some(old_last_epoch));
  assert_eq!(read(&phase_key).unwrap(), Some(old_phase));
}

#[test]
#[cfg(not(feature = "runtime-benchmarks"))]
fn governance_finalized_outcome_service_proves_original_bucket_and_index_domains() {
  use codec::Encode;
  use pallet_governance::{
    FinalizedProposalIdsByDomain, FinalizedProposalOutcomeExpiryBuckets, FinalizedProposals,
    ProposalMetadataByItem, ProposalPendingEnactmentAt, ProposalPrimaryTrackOption,
    ProposalUrgentAuthorizedAt, ProposalWinningPrimaryOptionByItem,
  };
  use polkadot_sdk::{
    frame_support::{BoundedVec, traits::Hooks},
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let domain = TACTICAL_GOVERNANCE_DOMAIN;
  let item_id = 103u32;
  let mut ext = new_test_ext();
  let (expiry, old_bucket, old_ids) = ext.execute_with(|| {
    assert_ok!(Governance::submit_proposal(
      RuntimeOrigin::root(),
      domain,
      item_id,
      ALICE,
      pallet_governance::ProposalCadenceMode::Ordinary,
      pallet_governance::ProposalPayloadKind::L2SignalToL1,
      crate::Hash::repeat_byte(19),
    ));
    let winners = BoundedVec::try_from(vec![ALICE]).expect("proposal winners fit");
    assert_ok!(Governance::resolve_proposal(
      RuntimeOrigin::root(),
      domain,
      item_id,
      winners,
    ));
    let due = ProposalPendingEnactmentAt::<Runtime>::get(domain, item_id)
      .expect("pending enactment due epoch");
    System::set_block_number(due);
    Governance::on_initialize(due);
    let expiry = FinalizedProposalOutcomeExpiryBuckets::<Runtime>::iter()
      .find_map(|(epoch, bucket)| (!bucket.is_empty()).then_some(epoch))
      .expect("finalized outcome expiry bucket");
    ProposalWinningPrimaryOptionByItem::<Runtime>::insert(
      domain,
      item_id,
      ProposalPrimaryTrackOption::Aye,
    );
    ProposalUrgentAuthorizedAt::<Runtime>::insert(domain, item_id, expiry.saturating_sub(1));
    (
      expiry,
      FinalizedProposalOutcomeExpiryBuckets::<Runtime>::get(expiry).encode(),
      FinalizedProposalIdsByDomain::<Runtime>::get(domain).encode(),
    )
  });
  let (old_last_epoch, old_phase) = ext.execute_with(|| {
    System::set_block_number(expiry);
    pallet_governance::LastProcessedEpoch::<Runtime>::put(expiry - 1);
    pallet_governance::CurrentEpochServicePhase::<Runtime>::put(
      pallet_governance::EpochServicePhase::FinalizedOutcome,
    );
    (
      pallet_governance::LastProcessedEpoch::<Runtime>::get().encode(),
      pallet_governance::CurrentEpochServicePhase::<Runtime>::get().encode(),
    )
  });
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let bucket_key = FinalizedProposalOutcomeExpiryBuckets::<Runtime>::hashed_key_for(expiry);
  let ids_key = FinalizedProposalIdsByDomain::<Runtime>::hashed_key_for(domain);
  let last_epoch_key = pallet_governance::LastProcessedEpoch::<Runtime>::hashed_key();
  let phase_key = pallet_governance::CurrentEpochServicePhase::<Runtime>::hashed_key();
  let proposal_key = FinalizedProposals::<Runtime>::hashed_key_for(domain, item_id);
  let metadata_key = ProposalMetadataByItem::<Runtime>::hashed_key_for(domain, item_id);
  let option_key = ProposalWinningPrimaryOptionByItem::<Runtime>::hashed_key_for(domain, item_id);
  let urgent_key = ProposalUrgentAuthorizedAt::<Runtime>::hashed_key_for(domain, item_id);
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    Governance::on_initialize(expiry);
  });
  ext.execute_with(|| {
    assert!(FinalizedProposalOutcomeExpiryBuckets::<Runtime>::get(expiry).is_empty());
    assert!(FinalizedProposals::<Runtime>::get(domain, item_id).is_none());
    assert!(ProposalMetadataByItem::<Runtime>::get(domain, item_id).is_none());
    assert!(ProposalWinningPrimaryOptionByItem::<Runtime>::get(domain, item_id).is_none());
    assert!(ProposalUrgentAuthorizedAt::<Runtime>::get(domain, item_id).is_none());
    assert!(!FinalizedProposalIdsByDomain::<Runtime>::get(domain).contains(&item_id));
  });
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  let read = |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
  assert_eq!(read(&bucket_key).unwrap(), Some(old_bucket));
  assert_eq!(read(&ids_key).unwrap(), Some(old_ids));
  assert_eq!(read(&last_epoch_key).unwrap(), Some(old_last_epoch));
  assert_eq!(read(&phase_key).unwrap(), Some(old_phase));
  assert!(read(&proposal_key).is_err());
  assert!(read(&metadata_key).is_err());
  assert!(read(&option_key).is_err());
  assert!(read(&urgent_key).is_err());
}

#[test]
#[cfg(not(feature = "runtime-benchmarks"))]
fn governance_reward_expiry_service_proves_original_bucket_and_window_domains() {
  use codec::Encode;
  use pallet_governance::{ExpiryBuckets, WinningVoteWindows};
  use polkadot_sdk::{
    frame_support::traits::Hooks,
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let domain = 0u32;
  let mut ext = new_test_ext();
  let (expiry, old_bucket, old_window, old_last_epoch, old_phase) = ext.execute_with(|| {
    assert_ok!(Governance::record_winning_vote(
      RuntimeOrigin::root(),
      domain,
      900u32,
      BOB
    ));
    let expiry = ExpiryBuckets::<Runtime>::iter()
      .find_map(|(epoch, bucket)| (!bucket.is_empty()).then_some(epoch))
      .expect("expiry bucket");
    System::set_block_number(expiry);
    pallet_governance::LastProcessedEpoch::<Runtime>::put(expiry - 1);
    pallet_governance::CurrentEpochServicePhase::<Runtime>::put(
      pallet_governance::EpochServicePhase::RewardExpiry,
    );
    (
      expiry,
      ExpiryBuckets::<Runtime>::get(expiry).encode(),
      WinningVoteWindows::<Runtime>::get(domain, &BOB)
        .expect("winning window")
        .encode(),
      pallet_governance::LastProcessedEpoch::<Runtime>::get().encode(),
      pallet_governance::CurrentEpochServicePhase::<Runtime>::get().encode(),
    )
  });
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let bucket_key = ExpiryBuckets::<Runtime>::hashed_key_for(expiry);
  let window_key = WinningVoteWindows::<Runtime>::hashed_key_for(domain, &BOB);
  let last_epoch_key = pallet_governance::LastProcessedEpoch::<Runtime>::hashed_key();
  let phase_key = pallet_governance::CurrentEpochServicePhase::<Runtime>::hashed_key();
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    Governance::on_initialize(expiry);
  });
  ext.execute_with(|| {
    assert!(!ExpiryBuckets::<Runtime>::contains_key(expiry));
  });
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  let read = |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
  assert_eq!(read(&bucket_key).unwrap(), Some(old_bucket));
  assert_eq!(read(&window_key).unwrap(), Some(old_window));
  assert_eq!(read(&last_epoch_key).unwrap(), Some(old_last_epoch));
  assert_eq!(read(&phase_key).unwrap(), Some(old_phase));
}

#[cfg(feature = "runtime-benchmarks")]
#[test]
fn governance_cleanup_hook_proves_original_finalized_domains() {
  use polkadot_sdk::{
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let mut ext = new_test_ext();
  let (
    cleanup_domain,
    expiry,
    first,
    old_bucket,
    old_last_epoch,
    old_index,
    old_pending,
    old_pending_cursor,
    pending_touch,
    old_pending_finalized,
  ) = ext.execute_with(|| {
    let (cleanup_domain, expiry) = Governance::prepare_maximum_finalized_cleanup_hook().unwrap();
    let due = pallet_governance::FinalizedProposalOutcomeExpiryBuckets::<Runtime>::get(expiry);
    assert_eq!(due.len(), 1_024);
    let first = due[0].clone();
    let old_bucket =
      pallet_governance::FinalizedProposalOutcomeExpiryBuckets::<Runtime>::get(expiry).encode();
    let old_index =
      pallet_governance::FinalizedProposalIdsByDomain::<Runtime>::get(cleanup_domain).encode();
    pallet_governance::LastProcessedEpoch::<Runtime>::put(expiry - 1);
    let old_last_epoch = pallet_governance::LastProcessedEpoch::<Runtime>::get().encode();
    let _verify_pending_topology =
      Governance::prepare_full_pending_enactment_hook(expiry + 1, false, None).unwrap();
    let old_pending = pallet_governance::PendingEnactments::<Runtime>::get().encode();
    let old_pending_cursor = pallet_governance::PendingEnactmentCursor::<Runtime>::get().encode();
    let pending_touch = pallet_governance::PendingEnactments::<Runtime>::get()
      .last()
      .expect("pending member")
      .clone();
    let old_pending_finalized = pallet_governance::FinalizedProposals::<Runtime>::get(
      pending_touch.domain,
      pending_touch.item_id,
    )
    .expect("pending finalized proposal")
    .encode();
    (
      cleanup_domain,
      expiry,
      first,
      old_bucket,
      old_last_epoch,
      old_index,
      old_pending,
      old_pending_cursor,
      pending_touch,
      old_pending_finalized,
    )
  });
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let proposal_key =
    pallet_governance::FinalizedProposals::<Runtime>::hashed_key_for(first.domain, first.item_id);
  let metadata_key = pallet_governance::ProposalMetadataByItem::<Runtime>::hashed_key_for(
    first.domain,
    first.item_id,
  );
  let bucket_key =
    pallet_governance::FinalizedProposalOutcomeExpiryBuckets::<Runtime>::hashed_key_for(expiry);
  let last_epoch_key = pallet_governance::LastProcessedEpoch::<Runtime>::hashed_key();
  let index_key =
    pallet_governance::FinalizedProposalIdsByDomain::<Runtime>::hashed_key_for(cleanup_domain);
  let pending_key = pallet_governance::PendingEnactments::<Runtime>::hashed_key();
  let pending_cursor_key = pallet_governance::PendingEnactmentCursor::<Runtime>::hashed_key();
  let pending_finalized_key = pallet_governance::FinalizedProposals::<Runtime>::hashed_key_for(
    pending_touch.domain,
    pending_touch.item_id,
  );
  let phase_key = pallet_governance::CurrentEpochServicePhase::<Runtime>::hashed_key();
  let recorder = Recorder::<Blake2Hasher>::default();
  let now = expiry + 1;
  ext.execute_with_recorder(recorder.clone(), || {
    let _ = Governance::on_initialize(now);
  });
  ext.execute_with(|| {
    assert!(
      !pallet_governance::FinalizedProposals::<Runtime>::contains_key(first.domain, first.item_id)
    );
    assert!(
      !pallet_governance::ProposalMetadataByItem::<Runtime>::contains_key(
        first.domain,
        first.item_id
      )
    );
    assert!(
      pallet_governance::FinalizedProposalOutcomeExpiryBuckets::<Runtime>::get(expiry).is_empty()
    );
    assert!(
      pallet_governance::FinalizedProposalIdsByDomain::<Runtime>::get(cleanup_domain).len()
        < 16_384
    );
    assert_ne!(
      pallet_governance::FinalizedProposals::<Runtime>::get(
        pending_touch.domain,
        pending_touch.item_id
      )
      .map(|record| record.encode()),
      Some(old_pending_finalized.clone())
    );
  });
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  let read = |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
  assert!(read(&proposal_key).is_err());
  assert!(read(&metadata_key).is_err());
  assert_eq!(read(&bucket_key).unwrap(), Some(old_bucket));
  assert_eq!(read(&last_epoch_key).unwrap(), Some(old_last_epoch));
  assert_eq!(read(&index_key).unwrap(), Some(old_index));
  assert_eq!(read(&pending_key).unwrap(), Some(old_pending));
  assert_eq!(read(&pending_cursor_key).unwrap(), Some(old_pending_cursor));
  assert_eq!(
    read(&pending_finalized_key).unwrap(),
    Some(old_pending_finalized)
  );
  assert_eq!(read(&phase_key).unwrap(), None);
}

#[cfg(feature = "runtime-benchmarks")]
#[test]
fn pending_and_maximum_cleanup_share_one_hook_without_fixture_collision() {
  new_test_ext().execute_with(|| {
    type W = crate::weights::pallet_governance::SubstrateWeight<Runtime>;
    let (cleanup_domain, expiry) = Governance::prepare_maximum_finalized_cleanup_hook().unwrap();
    let now = expiry + 1;
    let before = pallet_governance::FinalizedProposalIdsByDomain::<Runtime>::get(cleanup_domain);
    let due = pallet_governance::FinalizedProposalOutcomeExpiryBuckets::<Runtime>::get(expiry);
    let future = pallet_governance::FinalizedProposalOutcomeExpiryBuckets::<Runtime>::iter()
      .filter(|(epoch, _)| *epoch > expiry)
      .collect::<Vec<_>>();
    assert_eq!(before.len(), 16_384);
    assert_eq!(due.len(), 1_024);
    pallet_governance::LastProcessedEpoch::<Runtime>::put(expiry - 1);
    let verify_pending_topology =
      Governance::prepare_full_pending_enactment_hook(now, false, None).unwrap();
    let members = pallet_governance::PendingEnactments::<Runtime>::get();
    assert_eq!(members.len(), 128);
    assert!(members.iter().all(|touch| touch.domain != cleanup_domain));
    let retention =
      <Runtime as pallet_governance::Config>::FinalizedProposalOutcomeRetentionEpochs::get();
    assert!(future.iter().all(|(epoch, _)| *epoch != now + retention));
    #[cfg(feature = "try-runtime")]
    assert_ok!(<Governance as polkadot_sdk::frame_support::traits::Hooks<
      crate::BlockNumber,
    >>::try_state(now));
    let charged = Governance::on_initialize(now);
    let visits = <Runtime as pallet_governance::Config>::MaxPendingEnactmentsPerBlock::get();
    let n = <Runtime as pallet_governance::Config>::MaxFinalizedProposalOutcomesPerBlock::get();
    let expected = <W as pallet_governance::WeightInfo>::service_pending_enactments(visits)
      .saturating_add(<W as pallet_governance::WeightInfo>::service_epoch_catch_up())
      .saturating_add(<W as pallet_governance::WeightInfo>::service_finalized_proposal_outcomes(n));
    assert_eq!(charged, expected);
    verify_pending_topology(&[]).unwrap();
    assert_eq!(
      pallet_governance::FinalizedProposalIdsByDomain::<Runtime>::get(cleanup_domain).as_slice(),
      &before[n as usize..]
    );
    for touch in due {
      assert!(
        !pallet_governance::FinalizedProposals::<Runtime>::contains_key(
          touch.domain,
          touch.item_id
        )
      );
      assert!(
        !pallet_governance::ProposalMetadataByItem::<Runtime>::contains_key(
          touch.domain,
          touch.item_id
        )
      );
    }
    for (epoch, bucket) in future {
      assert_eq!(
        pallet_governance::FinalizedProposalOutcomeExpiryBuckets::<Runtime>::get(epoch),
        bucket
      );
    }
    assert!(
      pallet_governance::FinalizedProposalOutcomeExpiryBuckets::<Runtime>::get(expiry).is_empty()
    );
    assert_eq!(
      pallet_governance::LastProcessedEpoch::<Runtime>::get(),
      expiry - 1
    );
    assert_eq!(
      pallet_governance::CurrentEpochServicePhase::<Runtime>::get(),
      pallet_governance::EpochServicePhase::RewardExpiry
    );
    #[cfg(feature = "try-runtime")]
    assert_ok!(<Governance as polkadot_sdk::frame_support::traits::Hooks<
      crate::BlockNumber,
    >>::try_state(now));
    println!(
      "GOVERNANCE_JOINT_PENDING_CLEANUP_HOOK_SOURCE_V1 {}",
      serde_json::json!({
        "epoch": now, "oldExpiry": expiry, "newTerminalExpiry": now + retention,
        "pendingBefore": members.len(), "pendingVisits": visits,
        "oldIndexBefore": before.len(), "oldCleanup": n,
        "distinctPendingAndCleanupDomains": true,
        "syntheticNotPublicHistoryOrJointMaximum": true,
        "notPhysicalTimingProofOrProductionPrice": true
      })
    );
  });
}

#[cfg(feature = "runtime-benchmarks")]
#[test]
fn finalized_cleanup_benchmark_verifies_reference_maximum() {
  use polkadot_sdk::frame_benchmarking::{Recording, benchmarking};
  use polkadot_sdk::frame_support::storage::StoragePrefixedMap;
  #[derive(Default)]
  struct CleanupRecording {
    starts: u32,
    counts: Option<(u32, u32, u32, u32)>,
    prefix_rows: Vec<(Vec<u8>, u32, u32, bool)>,
  }
  impl Recording for CleanupRecording {
    fn start(&mut self) {
      assert_eq!(self.starts, 0);
      self.starts += 1;
      benchmarking::set_whitelist(Vec::new());
      benchmarking::commit_db();
      benchmarking::reset_read_write_count();
    }
    fn stop(&mut self) {
      assert!(self.counts.is_none());
      // Flush actual SDK bookkeeping before verification can add diagnostic reads.
      benchmarking::commit_db();
      self.counts = Some(benchmarking::read_write_count());
      self.prefix_rows = benchmarking::get_read_and_written_keys();
    }
  }
  super::common::with_benchmarking_host(
    super::common::benchmarking_storage(new_test_ext()),
    |_| {
      assert_eq!(
        <Runtime as pallet_governance::Config>::MaxRecentFinalizedProposalsPerDomain::get(),
        16_384
      );
      assert_eq!(
        <Runtime as pallet_governance::Config>::MaxFinalizedProposalOutcomesPerBlock::get(),
        1_024
      );
      assert_eq!(
        <Runtime as pallet_governance::Config>::MaxCidBytes::get(),
        96
      );
      let mut recording = CleanupRecording::default();
      Governance::verify_maximum_finalized_cleanup_benchmark(&mut recording).unwrap();
      assert_eq!(recording.starts, 1);
      let n = <Runtime as pallet_governance::Config>::MaxFinalizedProposalOutcomesPerBlock::get();
      let (reads, _, writes, _) = recording.counts.unwrap();
      assert_eq!(reads, 2);
      assert_eq!(writes, 4 * n + 2);
      assert!(
        recording
          .prefix_rows
          .iter()
          .all(|(_, _, _, whitelisted)| !whitelisted)
      );
      // The SDK aggregates unique full-key accesses into storage-prefix rows.
      for prefix in [
        pallet_governance::FinalizedProposals::<Runtime>::final_prefix(),
        pallet_governance::ProposalMetadataByItem::<Runtime>::final_prefix(),
        pallet_governance::ProposalWinningPrimaryOptionByItem::<Runtime>::final_prefix(),
        pallet_governance::ProposalUrgentAuthorizedAt::<Runtime>::final_prefix(),
      ] {
        let family = recording
          .prefix_rows
          .iter()
          .filter(|(key, _, _, _)| key == &prefix)
          .collect::<Vec<_>>();
        assert_eq!(family.len(), 1);
        assert_eq!((family[0].1, family[0].2), (0, n));
      }
      let pending_prefix = pallet_governance::ProposalPendingEnactmentAt::<Runtime>::final_prefix();
      assert!(
        recording
          .prefix_rows
          .iter()
          .all(|(key, _, _, _)| key != &pending_prefix)
      );
      assert_eq!(recording.prefix_rows.len(), 6);
      for prefix in [
        pallet_governance::FinalizedProposalIdsByDomain::<Runtime>::final_prefix(),
        pallet_governance::FinalizedProposalOutcomeExpiryBuckets::<Runtime>::final_prefix(),
      ] {
        let row = recording
          .prefix_rows
          .iter()
          .find(|(key, _, _, _)| key == &prefix)
          .unwrap();
        assert_eq!((row.1, row.2), (1, 1));
      }
      let db = <Runtime as frame_system::Config>::DbWeight::get();
      let write_model = db.writes(u64::from(writes));
      let quarter = crate::MAXIMUM_BLOCK_WEIGHT / 4;
      assert!(write_model.ref_time() < quarter.ref_time());
      assert_eq!(write_model.proof_size(), 0);
      println!(
        "GOVERNANCE_CLEANUP_SDK_FOOTPRINT n={n} reads={reads} unique_writes={writes} write_model_ps={} quarter_ps={} physical_bound=false",
        write_model.ref_time(),
        quarter.ref_time()
      );
      let domain = TACTICAL_GOVERNANCE_DOMAIN;
      assert_eq!(
        pallet_governance::FinalizedProposalIdsByDomain::<Runtime>::get(domain).len(),
        15_360
      );
      let record = pallet_governance::FinalizedProposals::<Runtime>::get(domain, 3_024).unwrap();
      assert_eq!(
        record.encoded_size()
          + pallet_governance::FinalizedProposalOutcome::<u32>::max_encoded_len()
          - record.outcome.encoded_size(),
        pallet_governance::FinalizedProposalRecord::<
          crate::AccountId,
          u32,
          crate::Hash,
          u32,
          pallet_governance::CidBytesOf<Runtime>,
        >::max_encoded_len()
      );
    },
  );
}

#[cfg(feature = "runtime-benchmarks")]
#[test]
fn finalized_cleanup_diverse_benchmark_preserves_shared_population() {
  for n in [2, 1_024] {
    new_test_ext().execute_with(|| {
      Governance::verify_diverse_finalized_cleanup_benchmark(n).unwrap();
      let mut remaining = 0;
      for offset in 0..n {
        let domain = 101 + offset;
        let ids = pallet_governance::FinalizedProposalIdsByDomain::<Runtime>::get(domain);
        let before = 16_384 / n + u32::from(offset < 16_384 % n);
        assert_eq!(ids.len(), (before - 1) as usize);
        remaining += ids.len();
        assert!(!pallet_governance::FinalizedProposals::<Runtime>::contains_key(domain, offset));
      }
      assert_eq!(remaining, (16_384 - n) as usize);
      assert!(!pallet_governance::FinalizedProposalIdsByDomain::<Runtime>::contains_key(101 + n));
      println!(
        "GOVERNANCE_DIVERSE_BENCHMARK_SOURCE_V2 n={n} total=16384 domains={n} remaining={remaining}"
      );
    });
  }
}

#[cfg(feature = "runtime-benchmarks")]
#[test]
fn complete_cleanup_benchmark_verifies_reference_hook_phases() {
  for phase in 0..=1 {
    for n in [1, 1024] {
      new_test_ext().execute_with(|| {
        Governance::verify_complete_finalized_cleanup_benchmark(n, phase).unwrap();
      });
    }
  }
}

#[cfg(feature = "runtime-benchmarks")]
#[test]
#[ignore = "opt-in reference maximum cleanup fixture; native source conformance only"]
fn complete_diverse_cleanup_benchmark_verifies_reference_hook_phases() {
  for n in [3, 1024] {
    for phase in 0..=1 {
      new_test_ext().execute_with(|| {
        Governance::verify_complete_diverse_finalized_cleanup_benchmark(n, phase).unwrap();
        let remaining = (0..n)
          .map(|offset| {
            let ids = pallet_governance::FinalizedProposalIdsByDomain::<Runtime>::get(101 + offset);
            assert!(!ids.contains(&offset));
            ids.len()
          })
          .sum::<usize>();
        assert_eq!(remaining, 16384 - n as usize);
        assert!(!pallet_governance::FinalizedProposalIdsByDomain::<Runtime>::contains_key(101 + n));
      });
    }
  }
}

#[cfg(all(feature = "runtime-benchmarks", feature = "try-runtime"))]
#[test]
#[ignore = "opt-in joint pending/full-index prepared source; not physical pricing or history"]
fn independent_full_indices_and_pending_share_old_epoch_hook() {
  new_test_ext().execute_with(|| {
    type W = crate::weights::pallet_governance::SubstrateWeight<Runtime>;
    let (prepared_clock, expiry, check_cleanup) = Governance::prepare_independent_full_indices_cleanup_component().unwrap();
    let delay = <Runtime as pallet_governance::Config>::ProposalEnactmentDelay::get();
    let now = delay.checked_add(18).unwrap();
    assert!(prepared_clock < now);
    let check_pending = Governance::prepare_full_pending_enactment_hook(now, false, None).unwrap();
    let pending = pallet_governance::PendingEnactments::<Runtime>::get();
    let capacity = <Runtime as pallet_governance::Config>::MaxPendingEnactments::get();
    let visits = <Runtime as pallet_governance::Config>::MaxPendingEnactmentsPerBlock::get();
    let terminal_expiry = now + <Runtime as pallet_governance::Config>::FinalizedProposalOutcomeRetentionEpochs::get();
    assert_eq!((now, expiry), (43218, 17));
    assert_eq!((capacity, visits), (128, 4));
    assert_eq!(pending.len(), capacity as usize);
    assert!(pending.iter().all(|touch| ![101, 102].contains(&touch.domain)));
    assert_eq!(pallet_governance::FinalizedProposalIdsByDomain::<Runtime>::get(7).len(), 1020);
    assert_eq!(pallet_governance::FinalizedProposalOutcomeExpiryBuckets::<Runtime>::get(terminal_expiry).len(), 1020);
    assert_eq!(System::block_number(), now);
    assert_eq!(pallet_governance::LastProcessedEpoch::<Runtime>::get(), expiry - 1);
    assert_eq!(pallet_governance::CurrentEpochServicePhase::<Runtime>::get(), pallet_governance::EpochServicePhase::FinalizedOutcome);
    assert!(!pallet_deos_actors::UserCreationEnabled::<Runtime>::get());
    assert_ok!(<Governance as Hooks<crate::BlockNumber>>::try_state(now));
    let charged = Governance::on_initialize(now);
    check_cleanup().unwrap();
    check_pending(&[]).unwrap();
    assert_eq!(charged, <W as pallet_governance::WeightInfo>::service_pending_enactments(visits)
      .saturating_add(<W as pallet_governance::WeightInfo>::service_epoch_catch_up())
      .saturating_add(<W as pallet_governance::WeightInfo>::service_finalized_proposal_outcomes(2)));
    assert_eq!(pallet_governance::PendingEnactments::<Runtime>::get().len(), 124);
    assert_eq!(pallet_governance::FinalizedProposalOutcomeExpiryBuckets::<Runtime>::get(terminal_expiry).len(), 1024);
    assert!(pallet_deos_actors::UserCreationEnabled::<Runtime>::get());
    assert_ok!(<Governance as Hooks<crate::BlockNumber>>::try_state(now));
    println!("GOVERNANCE_FULL_INDICES_PENDING_SOURCE_V1 {}", serde_json::json!({
      "clock": now, "oldExpiry": expiry, "completedCursor": expiry - 1, "debt": now - (expiry - 1),
      "cleanupDomains": 2, "cleanupDue": 2, "cleanupPopulation": 32768,
      "pendingBefore": capacity, "pendingVisits": visits, "pendingAfter": 124,
      "dueApprovalEpoch": now - delay, "futureApprovalEpoch": now + 1 - delay,
      "newTerminalExpiry": terminal_expiry, "destinationBeforeAfter": [1020,1024],
      "cleanupAndPendingComponentVerifiers": true, "tryStateBeforeAfter": true,
      "actualUserCreationEffect": true,
      "preparedNotPublicHistoryJointMaximumPhysicalPriceOrPoV": true
    }));
  });
}

#[cfg(all(feature = "runtime-benchmarks", feature = "try-runtime"))]
#[test]
#[ignore = "opt-in joint refusal exact-state model; not invoked-effect rollback or physical pricing"]
fn independent_full_indices_refusal_preserves_pending_and_commits_cleanup() {
  use super::common::committed_fixture_storage;
  use polkadot_sdk::{
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, TrieConfiguration},
  };
  let mut source = new_test_ext();
  let (now, expiry, due, check_cleanup) = source.execute_with(|| {
    let (_, expiry, check_cleanup) =
      Governance::prepare_independent_full_indices_cleanup_component().unwrap();
    let now = <Runtime as pallet_governance::Config>::ProposalEnactmentDelay::get()
      .checked_add(18)
      .unwrap();
    // This verifier's standalone full-root domain excludes committed cleanup. The joint
    // complete-state model below replaces it only here, without weakening that API.
    let _pending_only_check =
      Governance::prepare_full_pending_enactment_hook(now, true, None).unwrap();
    let destination =
      now + <Runtime as pallet_governance::Config>::FinalizedProposalOutcomeRetentionEpochs::get();
    assert_eq!(
      pallet_governance::PendingEnactments::<Runtime>::get().len(),
      128
    );
    assert_eq!(
      pallet_governance::PendingEnactmentCursor::<Runtime>::get(),
      124
    );
    assert_eq!(
      pallet_governance::FinalizedProposalOutcomeExpiryBuckets::<Runtime>::get(destination).len(),
      1024
    );
    assert!(!pallet_deos_actors::UserCreationEnabled::<Runtime>::get());
    assert_ok!(<Governance as Hooks<crate::BlockNumber>>::try_state(now));
    (
      now,
      expiry,
      pallet_governance::FinalizedProposalOutcomeExpiryBuckets::<Runtime>::get(expiry),
      check_cleanup,
    )
  });
  let before = committed_fixture_storage(source);
  let mut expected = before.clone();
  assert_eq!(due.len(), 2);
  for touch in due {
    assert!([101, 102].contains(&touch.domain));
    let index_key =
      pallet_governance::FinalizedProposalIdsByDomain::<Runtime>::hashed_key_for(touch.domain);
    let mut ids = Vec::<u32>::decode(&mut &expected.top[&index_key][..]).unwrap();
    assert_eq!(ids.len(), 16384);
    assert_eq!(ids.remove(0), touch.item_id);
    expected.top.insert(index_key, ids.encode());
    assert!(
      expected
        .top
        .remove(
          &pallet_governance::FinalizedProposals::<Runtime>::hashed_key_for(
            touch.domain,
            touch.item_id
          )
        )
        .is_some()
    );
    // This selected NoVotes source has no retained metadata/winning/urgency values.
    for key in [
      pallet_governance::ProposalMetadataByItem::<Runtime>::hashed_key_for(
        touch.domain,
        touch.item_id,
      ),
      pallet_governance::ProposalWinningPrimaryOptionByItem::<Runtime>::hashed_key_for(
        touch.domain,
        touch.item_id,
      ),
      pallet_governance::ProposalUrgentAuthorizedAt::<Runtime>::hashed_key_for(
        touch.domain,
        touch.item_id,
      ),
    ] {
      assert!(!expected.top.contains_key(&key));
    }
  }
  assert!(
    expected
      .top
      .remove(&pallet_governance::FinalizedProposalOutcomeExpiryBuckets::<
        Runtime,
      >::hashed_key_for(expiry))
      .is_some()
  );
  expected.top.insert(
    pallet_governance::CurrentEpochServicePhase::<Runtime>::hashed_key().to_vec(),
    pallet_governance::EpochServicePhase::RewardExpiry.encode(),
  );
  expected.top.insert(
    pallet_governance::PendingEnactmentCursor::<Runtime>::hashed_key().to_vec(),
    0u32.encode(),
  );
  let changed = before
    .top
    .keys()
    .chain(expected.top.keys())
    .collect::<std::collections::BTreeSet<_>>()
    .into_iter()
    .filter(|key| before.top.get(*key) != expected.top.get(*key))
    .count();
  assert_eq!(changed, 7);
  type Layout = LayoutV1<Blake2Hasher>;
  let expected_root = Layout::trie_root(expected.top.clone());
  assert_ne!(
    expected_root,
    Layout::trie_root(before.top.clone()),
    "committed cleanup must not be rolled back"
  );
  let mut actual = polkadot_sdk::sp_io::TestExternalities::new(before);
  let actual_root = actual.execute_with(|| {
    let charged = Governance::on_initialize(now);
    check_cleanup().unwrap();
    assert_eq!(
      pallet_governance::PendingEnactments::<Runtime>::get().len(),
      128
    );
    assert_eq!(
      pallet_governance::PendingEnactmentCursor::<Runtime>::get(),
      0
    );
    assert_eq!(
      pallet_governance::LastProcessedEpoch::<Runtime>::get(),
      expiry - 1
    );
    assert!(!pallet_deos_actors::UserCreationEnabled::<Runtime>::get());
    assert_ok!(<Governance as Hooks<crate::BlockNumber>>::try_state(now));
    type W = crate::weights::pallet_governance::SubstrateWeight<Runtime>;
    assert_eq!(
      charged,
      <W as pallet_governance::WeightInfo>::service_pending_enactments(4)
        .saturating_add(<W as pallet_governance::WeightInfo>::service_epoch_catch_up())
        .saturating_add(
          <W as pallet_governance::WeightInfo>::service_finalized_proposal_outcomes(2)
        )
    );
    H256::from_slice(&polkadot_sdk::sp_io::storage::root(
      crate::VERSION.state_version(),
    ))
  });
  assert_eq!(actual_root, expected_root);
  let actual = committed_fixture_storage(actual);
  assert!(
    actual.top == expected.top,
    "exact combined-state expectation, with no masked namespace"
  );
  println!(
    "GOVERNANCE_FULL_INDICES_PENDING_REFUSAL_V1 {}",
    serde_json::json!({
      "clock": now, "oldExpiry": expiry, "completedCursor": expiry - 1,
      "pendingBeforeAfter": [128,128], "pendingCursorBeforeAfter": [124,0],
      "destinationBeforeAfter": [1024,1024], "cleanupDue": 2, "cleanupPopulation": 32768,
      "exactModeledDeltaKeys": changed, "completeTopAndRootMatch": true,
      "preEffectCapacityRefusalNotInvokedEffectRollback": true,
      "preparedNotPublicHistoryMaximumPoVCpuPriceOrHostAcceptance": true
    })
  );
}

#[cfg(feature = "runtime-benchmarks")]
#[test]
fn maturity_benchmark_advertises_and_serves_the_reference_range() {
  use polkadot_sdk::frame_benchmarking::{BenchmarkParameter, Benchmarking};
  let name = b"service_maturing_proposals";
  let benchmark = <Governance as Benchmarking>::benchmarks(false)
    .into_iter()
    .find(|entry| entry.name == name)
    .unwrap();
  let limit = crate::configs::governance_config::MaxGovernanceMaturingProposalsPerBlock::get();
  assert_eq!(
    benchmark.components,
    vec![(BenchmarkParameter::n, 1, limit)]
  );
  let verify = |name: &[u8], components: &[(BenchmarkParameter, u32)]| {
    super::common::with_benchmarking_host(
      super::common::benchmarking_storage(new_test_ext()),
      |_| {
        let rows =
          <Governance as Benchmarking>::run_benchmark(name, components, &[], true, 1).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].components.as_slice(), components);
      },
    );
  };
  for n in 1..=limit {
    verify(name, &[(BenchmarkParameter::n, n)]);
  }
  let remainder = b"service_maturing_proposals_with_remainder";
  assert!(
    !<Governance as Benchmarking>::benchmarks(false)
      .iter()
      .any(|entry| entry.name == remainder)
  );
  let extra = <Governance as Benchmarking>::benchmarks(true)
    .into_iter()
    .find(|entry| entry.name == remainder)
    .unwrap();
  assert!(extra.components.is_empty());
  verify(remainder, &[]);
  let requeue = REQUEUE_LAST_SLOT.as_bytes();
  let refusal = REQUEUE_FULL.as_bytes();
  let regular = <Governance as Benchmarking>::benchmarks(false);
  assert!(regular.iter().any(|entry| entry.name == requeue));
  assert!(!regular.iter().any(|entry| entry.name == refusal));
  assert!(
    <Governance as Benchmarking>::benchmarks(true)
      .iter()
      .any(|entry| entry.name == refusal)
  );
  verify(requeue, &[]);
  verify(refusal, &[]);

  for (urgent, high) in [
    (b"cast_vote_urgent_upgrade".as_slice(), 1),
    (b"cast_vote_urgent_expiry".as_slice(), 12),
  ] {
    assert!(!regular.iter().any(|entry| entry.name == urgent));
    let extra = <Governance as Benchmarking>::benchmarks(true)
      .into_iter()
      .find(|entry| entry.name == urgent)
      .unwrap();
    assert_eq!(extra.components, vec![(BenchmarkParameter::c, 0, high)]);
    for c in 0..=high {
      let components = [(BenchmarkParameter::c, c)];
      verify(urgent, &components);
      // 255 prefix observations plus the final decision, or 256 prefix
      // observations and none on a full-target rejection. Companions precede Pass.
      crate::configs::governance_config::with_exact_unanimity(|| {
        verify(urgent, &components);
        assert_eq!(
          crate::configs::governance_config::exact_supply_calls(),
          Some(if c >= 4 { 256 } else { 1 })
        );
      });
    }
  }
}

#[cfg(feature = "runtime-benchmarks")]
const REQUEUE_LAST_SLOT: &str = "requeue_proposal_for_auto_finalization";
#[cfg(feature = "runtime-benchmarks")]
const REQUEUE_FULL: &str = "requeue_full_window_refusal";

#[cfg(feature = "runtime-benchmarks")]
fn check_requeue_body(
  row: &polkadot_sdk::frame_benchmarking::BenchmarkResult,
  moved: bool,
) -> [(u32, u32); 3] {
  use crate::configs::governance_config::MaxMaturityReservationWindow;
  use polkadot_sdk::frame_support::storage::storage_prefix;

  let window = MaxMaturityReservationWindow::get();
  assert!(row.components.is_empty());
  assert!(row.proof_size > 0);
  let prefix_counts = |storage: &[u8]| {
    let prefix = storage_prefix(b"Governance", storage);
    let (_, reads, writes, whitelisted) = row
      .keys
      .iter()
      .find(|(key, ..)| key.as_slice() == prefix)
      .expect("Governance storage prefix must be tracked");
    assert!(!whitelisted);
    (*reads, *writes)
  };
  let active = prefix_counts(b"ActiveProposals");
  let reservation = prefix_counts(b"ProposalMaturityReservedAt");
  let buckets = prefix_counts(b"ProposalMaturityBuckets");
  assert_eq!(active, (1, 0));
  assert_eq!(reservation, (1, u32::from(moved)));
  assert_eq!(buckets, (window + u32::from(moved), 2 * u32::from(moved)));
  [active, reservation, buckets]
}

#[cfg(all(
  feature = "runtime-benchmarks",
  not(feature = "benchmark-authority-scaffolding")
))]
#[test]
#[ignore = "Requires an ordinary benchmark Wasm and SHA-256; no timing evidence"]
fn requeue_matches_native_and_wasm_apis() {
  use super::common::benchmark_wasm::BenchmarkWasm;
  use polkadot_sdk::sp_genesis_builder::DEV_RUNTIME_PRESET;

  let guest = BenchmarkWasm::load("DEOS_BENCHMARK_WASM");
  let parent =
    super::production_block_replay::preset_genesis_storage(&[], &DEV_RUNTIME_PRESET.into());
  let pallet = b"pallet_governance";
  let instance = b"Governance";
  guest.check_inventory::<Governance>(
    &parent,
    pallet,
    instance,
    &[REQUEUE_LAST_SLOT],
    &[REQUEUE_FULL],
  );
  for (name, moved) in [(REQUEUE_LAST_SLOT, true), (REQUEUE_FULL, false)] {
    guest.check_componentless(&parent, pallet, instance, name, |verify, row| {
      // The move verifier reads both buckets; the refusal verifier checks the original root.
      if !verify {
        check_requeue_body(row, moved);
      }
    });
  }
  println!(
    "REQUEUE_WASM_CONFORMANCE sha256={} cases=2 verify_modes=2 timings_discarded=true",
    guest.sha256()
  );
}

#[cfg(feature = "runtime-benchmarks")]
#[test]
#[ignore = "opt-in native SDK requeue DB/proof diagnostic; no timing or Weight qualification"]
fn requeue_native_sdk_rows_without_verification() {
  use polkadot_sdk::frame_benchmarking::Benchmarking;

  for (name, moved) in [(REQUEUE_LAST_SLOT, true), (REQUEUE_FULL, false)] {
    super::common::with_benchmarking_host(
      super::common::benchmarking_storage(new_test_ext()),
      |_| {
        // The separate routing smoke verifies fixture outcomes. No verification reads belong here.
        let rows =
          <Governance as Benchmarking>::run_benchmark(name.as_bytes(), &[], &[], false, 1).unwrap();
        let [row] = rows.as_slice() else {
          panic!("expected one native SDK row for {name}")
        };
        let [active, reservation, buckets] = check_requeue_body(row, moved);
        println!(
          "GOVERNANCE_REQUEUE_NATIVE_ROW_V1 {}",
          serde_json::json!({
            "benchmark": name,
            "verify": false,
            "sdkInternalRepeats": 1,
            "callerSuppliedWhitelistEntries": 0,
            "proofIntervalBytes": row.proof_size,
            "postCommitCounters": [row.reads, row.repeat_reads, row.writes, row.repeat_writes],
            "activePrefix": active,
            "reservationPrefix": reservation,
            "bucketPrefix": buckets,
          })
        );
      },
    );
  }
}

#[cfg(feature = "runtime-benchmarks")]
#[test]
fn full_index_value_classes_metadata_is_extra_only() {
  use polkadot_sdk::frame_benchmarking::{BenchmarkParameter, Benchmarking};
  let name = b"on_initialize_full_index_value_classes";
  assert!(
    !<Governance as Benchmarking>::benchmarks(false)
      .iter()
      .any(|b| b.name == name)
  );
  let metadata = <Governance as Benchmarking>::benchmarks(true);
  let entries = metadata
    .iter()
    .filter(|b| b.name == name)
    .collect::<Vec<_>>();
  assert_eq!(entries.len(), 1);
  assert_eq!(entries[0].components, vec![(BenchmarkParameter::q, 0, 1)]);
}

#[cfg(feature = "runtime-benchmarks")]
#[test]
#[ignore = "opt-in ordinary SDK returned counters; incidental timings ignored, no Wasm or price"]
fn full_index_value_classes_sdk_return_separates_optional_verification() {
  use polkadot_sdk::frame_benchmarking::{BenchmarkParameter, Benchmarking};
  let mut returned = Vec::new();
  for verify in [false, true] {
    let observed = super::common::with_benchmarking_host(
      super::common::benchmarking_storage(new_test_ext()),
      |_| {
        // Use the real generated dispatcher/BenchmarkRecording, including final commit/wipe.
        let mut rows = <Governance as Benchmarking>::run_benchmark(
          b"on_initialize_full_index_value_classes",
          &[(BenchmarkParameter::q, 1)],
          &[vec![7; 32].into()],
          verify,
          1,
        )
        .unwrap();
        assert_eq!(rows.len(), 1);
        let row = rows.remove(0);
        assert_eq!(row.components, vec![(BenchmarkParameter::q, 1)]);
        assert!(row.proof_size >= 131080);
        let counts = (row.reads, row.repeat_reads, row.writes, row.repeat_writes);
        // Do not read, record or compare either incidental SDK timing field.
        (row.proof_size, counts)
      },
    );
    assert_eq!(
      observed.1,
      if verify {
        (32806, 4, 12, 0)
      } else {
        (7, 2, 12, 0)
      }
    );
    println!(
      "GOVERNANCE_VALUE_CLASS_SDK_RETURN_V1 {}",
      serde_json::json!({
        "verify": verify, "selectorQ": 1, "sdkInternalRepeats": 1,
        "returnedProofBytes": observed.0, "returnedCounters": observed.1,
        "ordinaryNativeDispatcherNotStopCallback": true,
        "incidentalTimingsIgnoredNotPhysicalWasmOrPrice": true
      })
    );
    returned.push(observed);
  }
  // Optional post-body verification changes returned counters, not the saved end proof.
  assert_eq!(returned[0].0, returned[1].0);
}

#[cfg(feature = "runtime-benchmarks")]
#[test]
#[ignore = "opt-in v2 value-class boundary; no clock, Wasm or pricing"]
fn full_index_value_classes_v2_records_absolute_body_before_verification() {
  use polkadot_sdk::{
    frame_benchmarking::{Recording, benchmarking},
    sp_runtime::traits::BlakeTwo256,
    sp_state_machine::Backend,
    sp_trie::{StorageProof, recorder::Recorder},
  };
  struct Boundary {
    recorder: Recorder<BlakeTwo256>,
    starts: u32,
    values: Vec<Vec<u8>>,
    proof: Option<StorageProof>,
    absolute: Option<u32>,
    counts: Option<(u32, u32, u32, u32)>,
  }
  impl Recording for Boundary {
    fn start(&mut self) {
      assert_eq!(self.starts, 0);
      self.starts += 1;
      assert!(benchmarking::get_whitelist().is_empty());
      assert_eq!(System::block_number(), 33);
      self.values = [101, 102]
        .map(|d| pallet_governance::FinalizedProposalIdsByDomain::<Runtime>::get(d).encode())
        .into();
      self.values.sort();
      self.values.dedup();
      benchmarking::commit_db();
      benchmarking::reset_read_write_count();
      assert!(self.recorder.to_storage_proof().is_empty());
      assert_eq!(benchmarking::proof_size(), Some(0));
    }
    fn stop(&mut self) {
      assert!(self.proof.is_none());
      self.proof = Some(self.recorder.to_storage_proof());
      self.absolute = benchmarking::proof_size();
      // Commit bookkeeping only after the end-of-body proof snapshot.
      benchmarking::commit_db();
      self.counts = Some(benchmarking::read_write_count());
    }
  }
  for q in [0, 1] {
    super::common::with_benchmarking_host(
      super::common::benchmarking_storage(new_test_ext()),
      |host| {
        // The selector, not the test recorder, must remove caller-supplied discounts.
        benchmarking::set_whitelist(vec![vec![7; 32].into()]);
        let mut boundary = Boundary {
          recorder: host.recorder().unwrap(),
          starts: 0,
          values: Vec::new(),
          proof: None,
          absolute: None,
          counts: None,
        };
        Governance::verify_full_index_value_classes_benchmark(q, &mut boundary).unwrap();
        assert_eq!(boundary.starts, 1);
        assert_eq!(boundary.values.len(), q as usize + 1);
        let proof = boundary.proof.unwrap();
        for value in &boundary.values {
          assert_eq!(value.len(), 65540);
          assert_eq!(proof.iter_nodes().filter(|node| *node == value).count(), 1);
        }
        let mass = (q + 1) * 65540;
        assert!(boundary.absolute.unwrap() >= mass);
        assert_eq!(boundary.counts, Some((7, 2, 12, 0)));
        assert!(host.get_whitelist().is_empty());
        println!(
          "GOVERNANCE_VALUE_CLASS_V2_BOUNDARY_V1 {}",
          serde_json::json!({
            "q": q, "starts": boundary.starts, "baseline": 0,
            "absoluteCompactBodyProofBytes": boundary.absolute, "rawBodyProofBytes": proof.encoded_size(),
            "requiredPayloadBytes": mass, "postCommitCounts": boundary.counts,
            "snapshotBeforeCommitAndVerification": true, "timerCalled": false,
            "nativeV2NotWasmOrPrice": true
          })
        );
      },
    );
  }
}

#[cfg(all(feature = "runtime-benchmarks", feature = "try-runtime"))]
#[test]
#[ignore = "opt-in matched native SDK value-class source; no timing or physical pricing"]
fn full_index_value_classes_reach_native_sdk_body_recorder() {
  use super::common::{committed_fixture_storage, with_benchmarking_host};
  use polkadot_sdk::{
    frame_benchmarking::benchmarking,
    sp_core::{Blake2Hasher, Hasher},
    sp_state_machine::Backend,
    sp_trie::{LayoutV1, StorageProof, Trie, TrieConfiguration, TrieDBBuilder},
  };
  use std::collections::BTreeSet;
  let keys =
    [101, 102].map(pallet_governance::FinalizedProposalIdsByDomain::<Runtime>::hashed_key_for);
  for distinct in [false, true] {
    let mut source = new_test_ext();
    let (now, expiry, check_hook) = source.execute_with(|| {
      let prepared = Governance::prepare_independent_full_indices_value_contrast(distinct).unwrap();
      assert_ok!(<Governance as Hooks<crate::BlockNumber>>::try_state(
        prepared.0
      ));
      prepared
    });
    let parent = committed_fixture_storage(source);
    let root = LayoutV1::<Blake2Hasher>::trie_root(parent.top.clone());
    let values = keys
      .each_ref()
      .map(|key| parent.top.get(key).unwrap().clone());
    assert!(values.iter().all(|value| value.len() == 65540));
    assert_eq!(values[0] == values[1], !distinct);
    let hashes = values
      .iter()
      .map(|value| Blake2Hasher::hash(value))
      .collect::<BTreeSet<_>>();
    assert_eq!(hashes.len(), if distinct { 2 } else { 1 });
    with_benchmarking_host(parent, |host| {
      let recorder = host.recorder().unwrap();
      assert!(host.get_whitelist().is_empty());
      assert!(recorder.to_storage_proof().is_empty());
      assert_eq!(host.proof_size(), Some(0));
      assert_eq!((System::block_number(), expiry), (33, 17));
      // Discard the context-check read so capture begins from the declared original root.
      benchmarking::commit_db();
      benchmarking::reset_read_write_count();
      assert!(recorder.to_storage_proof().is_empty());
      assert_eq!(host.proof_size(), Some(0));
      let charged = Governance::on_initialize(now);
      let proof = recorder.to_storage_proof();
      let absolute = host.proof_size().unwrap();
      let compact = proof.to_compact_proof::<Blake2Hasher>(root).unwrap();
      assert_eq!(absolute as usize, compact.encoded_size());
      for value in &values {
        assert_eq!(proof.iter_nodes().filter(|node| *node == value).count(), 1);
      }
      let (replay, replay_root) = compact.to_memory_db::<Blake2Hasher>(&root).unwrap();
      assert_eq!(replay_root, root);
      let trie = TrieDBBuilder::<LayoutV1<Blake2Hasher>>::new(&replay, &root).build();
      for (key, value) in keys.iter().zip(&values) {
        assert_eq!(trie.get(key).unwrap().as_ref(), Some(value));
      }
      let missing = StorageProof::new(
        proof
          .iter_nodes()
          .filter(|node| *node != &values[0])
          .cloned(),
      )
      .into_memory_db::<Blake2Hasher>();
      let trie = TrieDBBuilder::<LayoutV1<Blake2Hasher>>::new(&missing, &root).build();
      assert!(trie.get(&keys[0]).is_err());
      if distinct {
        assert_eq!(trie.get(&keys[1]).unwrap().as_ref(), Some(&values[1]));
      } else {
        assert!(trie.get(&keys[1]).is_err());
      }
      // Post-body commit/counters and verification are outside the captured proof scope.
      benchmarking::commit_db();
      let counters = host.read_write_count();
      check_hook().unwrap();
      assert_ok!(<Governance as Hooks<crate::BlockNumber>>::try_state(now));
      type W = crate::weights::pallet_governance::SubstrateWeight<Runtime>;
      assert_eq!(
        charged,
        <W as pallet_governance::WeightInfo>::service_pending_enactments(0)
          .saturating_add(<W as pallet_governance::WeightInfo>::service_epoch_catch_up())
          .saturating_add(
            <W as pallet_governance::WeightInfo>::service_finalized_proposal_outcomes(2)
          )
      );
      println!(
        "GOVERNANCE_MATCHED_VALUE_CLASS_SOURCE_V1 {}",
        serde_json::json!({
          "distinct": distinct, "domains": 2, "due": 2, "population": 32768, "retainVisits": 32768,
          "clock": now, "oldExpiry": expiry, "requiredOriginalValueHashes": hashes.len(),
          "payloadMassBytes": hashes.len() * values[0].len(), "proofBaseline": 0,
          "bodyRawProofBytes": proof.encoded_size(), "bodyAbsoluteCompactProofBytes": absolute,
          "postCommitCounters": [counters.0,counters.1,counters.2,counters.3],
          "proofBeforeCommitVerificationOrRootDiagnostics": true,
          "nativePreparedNotWasmTimingDominationHistoryRootMaximumOrPrice": true
        })
      );
    });
  }
}

#[cfg(all(feature = "runtime-benchmarks", feature = "try-runtime"))]
#[test]
#[ignore = "opt-in independent full-index source; no physical timing or admitted history"]
fn independent_full_indices_cleanup_hook_has_consistent_debt() {
  new_test_ext().execute_with(|| {
    let (now, expiry, check_cleanup) = Governance::prepare_independent_full_indices_cleanup_hook().unwrap();
    assert_eq!((now, expiry), (33, 17));
    assert_eq!(System::block_number(), now);
    assert_eq!(pallet_governance::LastProcessedEpoch::<Runtime>::get(), 16);
    for domain in [101, 102] {
      assert_eq!(pallet_governance::FinalizedProposalIdsByDomain::<Runtime>::get(domain).len(), 16384);
      assert!(matches!(pallet_governance::FinalizedProposals::<Runtime>::get(domain, 2000 + 16383).unwrap().outcome,
        pallet_governance::FinalizedProposalOutcome::Rejected { finalized_epoch, .. } if finalized_epoch <= now));
    }
    assert!(pallet_governance::FinalizedProposalOutcomeExpiryBuckets::<Runtime>::iter().all(|(epoch, _)| epoch > 16));
    assert_ok!(<Governance as Hooks<crate::BlockNumber>>::try_state(now));
    let charged = Governance::on_initialize(now);
    check_cleanup().unwrap();
    assert_ok!(<Governance as Hooks<crate::BlockNumber>>::try_state(now));
    assert_eq!([101, 102].iter().map(|domain| pallet_governance::FinalizedProposalIdsByDomain::<Runtime>::get(domain).len()).sum::<usize>(), 32766);
    println!("GOVERNANCE_INDEPENDENT_FULL_INDICES_SOURCE_V1 {}", serde_json::json!({
      "domains": 2, "due": 2, "indexIdsPerDomain": 16384, "initialPopulation": 32768,
      "clock": now, "selectedExpiry": expiry, "completedCursor": 16, "debt": now - 16,
      "equalIndexValues": true, "tryStateBeforeAfter": true,
      "declaredWeightNotPhysicalCost": [charged.ref_time(), charged.proof_size()],
      "preparedNotPublicHistoryExecutiveAdmissionOrPhysicalPrice": true
    }));
  });
}

#[cfg(all(feature = "runtime-benchmarks", feature = "try-runtime"))]
#[test]
#[ignore = "opt-in full-index original-input/delta transfer; not physical pricing"]
fn independent_full_indices_original_input_replays_whole_delta() {
  use super::{common::committed_fixture_storage, h1_storage_trace};
  use polkadot_sdk::{
    sp_core::{Blake2Hasher, H256, Hasher},
    sp_trie::{
      EMPTY_PREFIX, HashDBT, LayoutV1, MemoryDB, Recorder, StorageProof, Trie, TrieConfiguration,
      TrieDBBuilder, delta_trie_root,
    },
  };
  use std::collections::BTreeSet;
  type Layout = LayoutV1<Blake2Hasher>;
  let mut source = new_test_ext();
  let (now, _, check_cleanup) = source.execute_with(|| {
    let prepared = Governance::prepare_independent_full_indices_cleanup_hook().unwrap();
    assert_ok!(<Governance as Hooks<crate::BlockNumber>>::try_state(
      prepared.0
    ));
    prepared
  });
  let before_root =
    source.execute_with(|| polkadot_sdk::sp_io::storage::root(crate::VERSION.state_version()));
  let before = committed_fixture_storage(source);
  let mut plain = polkadot_sdk::sp_io::TestExternalities::new(before.clone());
  let plain_weight = plain.execute_with(|| Governance::on_initialize(now));
  let plain = committed_fixture_storage(plain);
  let mut observed = polkadot_sdk::sp_io::TestExternalities::new(before.clone());
  let ((observed_weight, access), runtime_root) = h1_storage_trace::recorded(|| {
    observed.execute_with(|| {
      let result = h1_storage_trace::point_access_keys("governance-cleanup", || {
        Governance::on_initialize(now)
      });
      check_cleanup().unwrap();
      assert_ok!(<Governance as Hooks<crate::BlockNumber>>::try_state(now));
      (
        result,
        polkadot_sdk::sp_io::storage::root(crate::VERSION.state_version()),
      )
    })
  });
  let after = committed_fixture_storage(observed);
  let (keys, written) = (access.all, access.written);
  assert_eq!(plain_weight, observed_weight);
  assert_eq!(plain.top, after.top, "observer preserves complete TOP");
  let all_keys = before
    .top
    .keys()
    .chain(after.top.keys())
    .collect::<BTreeSet<_>>();
  let delta = all_keys
    .into_iter()
    .filter(|key| before.top.get(*key) != after.top.get(*key))
    .map(|key| (key.clone(), after.top.get(key).cloned()))
    .collect::<Vec<_>>();
  assert!(
    delta.iter().all(|(key, _)| written.contains(key)),
    "every net mutation has an observed write owner"
  );
  assert!(keys.contains(
    polkadot_sdk::frame_support::storage::storage_prefix(b"System", b"Number").as_slice()
  ));
  let mut original = MemoryDB::<Blake2Hasher>::default();
  let root = Layout::trie_build(&mut original, before.top.clone());
  assert_eq!(root, H256::from_slice(&before_root));
  assert_eq!(root, Layout::trie_root(before.top.clone()));
  let mut recorder = Recorder::<Layout>::new();
  {
    let trie = TrieDBBuilder::<Layout>::new(&original, &root)
      .with_recorder(&mut recorder)
      .build();
    for key in &keys {
      assert_eq!(trie.get(key).unwrap(), before.top.get(key).cloned());
    }
  }
  let input_nodes = recorder
    .drain()
    .into_iter()
    .map(|node| node.data)
    .collect::<BTreeSet<_>>();
  let input = StorageProof::new(input_nodes.iter().cloned());
  let mut lookup_only = input.to_memory_db::<Blake2Hasher>();
  let lookup_only_sufficient =
    delta_trie_root::<Layout, _, _, _, _, _>(&mut lookup_only, root, delta.clone(), None, None)
      .is_ok();
  let mut working = original.clone();
  let mut mutation_recorder = Recorder::<Layout>::new();
  let post_root = delta_trie_root::<Layout, _, _, _, _, _>(
    &mut working,
    root,
    delta.clone(),
    Some(&mut mutation_recorder),
    None,
  )
  .unwrap();
  assert_eq!(post_root, H256::from_slice(&runtime_root));
  assert_eq!(post_root, Layout::trie_root(after.top.clone()));
  let mut repair_inputs = BTreeSet::new();
  let mut computed_nodes = 0usize;
  for node in mutation_recorder
    .drain()
    .into_iter()
    .map(|record| record.data)
  {
    if input_nodes.contains(&node) {
      continue;
    }
    if HashDBT::get(&original, &Blake2Hasher::hash(&node), EMPTY_PREFIX).as_ref() == Some(&node) {
      repair_inputs.insert(node);
    } else {
      computed_nodes += 1;
    }
  }
  let witness = StorageProof::new(
    input_nodes
      .iter()
      .cloned()
      .chain(repair_inputs.iter().cloned()),
  );
  assert!(
    witness.iter_nodes().all(|node| HashDBT::get(
      &original,
      &Blake2Hasher::hash(node),
      EMPTY_PREFIX
    )
    .as_ref()
      == Some(node)),
    "no computed/new node is supplied as original input"
  );
  let compact = witness.to_compact_proof::<Blake2Hasher>(root).unwrap();
  let (mut replay, replay_root) = compact.to_memory_db::<Blake2Hasher>(&root).unwrap();
  assert_eq!(replay_root, root);
  {
    let trie = TrieDBBuilder::<Layout>::new(&replay, &root).build();
    for key in &keys {
      assert_eq!(trie.get(key).unwrap(), before.top.get(key).cloned());
    }
  }
  assert_eq!(
    delta_trie_root::<Layout, _, _, _, _, _>(&mut replay, root, delta.clone(), None, None).unwrap(),
    post_root
  );
  let index_keys =
    [101, 102].map(pallet_governance::FinalizedProposalIdsByDomain::<Runtime>::hashed_key_for);
  let shared_value = before.top.get(&index_keys[0]).unwrap();
  assert_eq!(Some(shared_value), before.top.get(&index_keys[1]));
  assert_eq!(
    witness
      .iter_nodes()
      .filter(|node| *node == shared_value)
      .count(),
    1
  );
  let missing = StorageProof::new(
    witness
      .iter_nodes()
      .filter(|node| *node != shared_value)
      .cloned(),
  )
  .into_memory_db::<Blake2Hasher>();
  let trie = TrieDBBuilder::<Layout>::new(&missing, &root).build();
  for key in &index_keys {
    assert!(trie.get(key).is_err());
  }
  println!(
    "GOVERNANCE_FULL_INDEX_DELTA_TRANSFER_V1 {}",
    serde_json::json!({
      "domains": 2, "initialPopulation": 32768, "clock": now,
      "pointKeys": keys.len(), "netDeltaKeys": delta.len(),
      "originalInputNodes": input_nodes.len(), "extraOriginalRepairNodes": repair_inputs.len(),
      "excludedComputedNodes": computed_nodes, "lookupOnlyDeltaSucceeded": lookup_only_sufficient,
      "rawWitnessBytes": witness.encoded_size(), "compactWitnessBytes": compact.encoded_size(),
      "plainTopAndWeightPreserved": true, "independentPostRootMatches": true,
      "explicitSharedValueAbsenceFailsReads": true,
      "inputSupersetNotMinimalProofCpuPVFPoVOrHistory": true
    })
  );
}

#[cfg(feature = "runtime-benchmarks")]
#[test]
fn finalized_cleanup_hook_sdk_footprint_keeps_wrapper_owners() {
  use polkadot_sdk::frame_benchmarking::benchmarking;
  let mut source = new_test_ext();
  let (domain, expiry) =
    source.execute_with(|| Governance::prepare_maximum_finalized_cleanup_hook().unwrap());
  let parent = super::common::benchmarking_storage(source);
  for phase in [
    pallet_governance::EpochServicePhase::Maturing,
    pallet_governance::EpochServicePhase::FinalizedOutcome,
  ] {
    super::common::with_benchmarking_host(parent.clone(), |_| {
      System::set_block_number(expiry);
      pallet_governance::LastProcessedEpoch::<Runtime>::put(expiry - 1);
      pallet_governance::CurrentEpochServicePhase::<Runtime>::put(phase);
      assert!(pallet_governance::PendingEnactments::<Runtime>::get().is_empty());
      benchmarking::set_whitelist(Vec::new());
      benchmarking::commit_db();
      benchmarking::reset_read_write_count();
      let charged = Governance::on_initialize(expiry);
      // Commit the actual SDK bookkeeping before any verification read; no timer/PoV query.
      benchmarking::commit_db();
      let counts = benchmarking::read_write_count();
      let rows = benchmarking::get_read_and_written_keys();
      let prefix = |pallet: &[u8], item: &[u8]| {
        polkadot_sdk::frame_support::storage::storage_prefix(pallet, item).to_vec()
      };
      let maturity = prefix(b"Governance", b"ProposalMaturityBuckets");
      let initial_maturing = phase == pallet_governance::EpochServicePhase::Maturing;
      let expected_reads = if initial_maturing { 7 } else { 6 };
      assert_eq!((counts.0, counts.2), (expected_reads, 4099));
      assert_eq!(rows.len(), if initial_maturing { 11 } else { 10 });
      assert!(rows.iter().all(|(_, _, _, whitelisted)| !whitelisted));
      for (pallet, item, writes) in [
        (b"System".as_slice(), b"Number".as_slice(), 0),
        (b"Governance".as_slice(), b"PendingEnactments".as_slice(), 0),
        (
          b"Governance".as_slice(),
          b"LastProcessedEpoch".as_slice(),
          0,
        ),
        (
          b"Governance".as_slice(),
          b"CurrentEpochServicePhase".as_slice(),
          1,
        ),
      ] {
        let key = prefix(pallet, item);
        let row = rows.iter().find(|row| row.0 == key).unwrap();
        assert_eq!((row.1, row.2), (1, writes));
      }
      let maturity_row = rows.iter().find(|row| row.0 == maturity);
      if initial_maturing {
        let row = maturity_row.unwrap();
        assert_eq!((row.1, row.2), (1, 0));
      } else {
        assert!(maturity_row.is_none());
      }
      assert_eq!(
        pallet_governance::FinalizedProposalIdsByDomain::<Runtime>::get(domain).len(),
        15360
      );
      assert!(
        pallet_governance::FinalizedProposalOutcomeExpiryBuckets::<Runtime>::get(expiry).is_empty()
      );
      assert_eq!(
        pallet_governance::CurrentEpochServicePhase::<Runtime>::get(),
        pallet_governance::EpochServicePhase::RewardExpiry
      );
      assert_eq!(
        pallet_governance::LastProcessedEpoch::<Runtime>::get(),
        expiry - 1
      );
      println!(
        "GOVERNANCE_CLEANUP_HOOK_SDK_FOOTPRINT_V1 {}",
        serde_json::json!({
          "initialPhase": format!("{phase:?}"), "readWriteCount": counts,
          "prefixRows": rows.len(), "charged": [charged.ref_time(), charged.proof_size()],
          "emptyPendingOnly": true, "actualHookNotHelper": true,
          "nativeSdkCountersNotIOOrPhysicalPrice": true,
          "noTimingOrProofSizeQuery": true, "notExecutiveOrPVFAcceptance": true
        })
      );
    });
  }
}

#[cfg(feature = "runtime-benchmarks")]
#[test]
#[ignore = "opt-in large-index logical trace; not physical timing"]
fn finalized_cleanup_index_logical_volume_preserves_plain_hook() {
  use super::h1_storage_trace;
  let mut source = new_test_ext();
  let (domain, expiry) =
    source.execute_with(|| Governance::prepare_maximum_finalized_cleanup_hook().unwrap());
  let parent = super::common::benchmarking_storage(source);
  let n = 1024usize;
  let m = 16384usize;
  let encoded_len = |len: usize| codec::Compact(len as u32).encoded_size() + 4 * len;
  let execute = |observe| {
    polkadot_sdk::sp_io::TestExternalities::new(parent.clone()).execute_with(|| {
      System::set_block_number(expiry);
      pallet_governance::LastProcessedEpoch::<Runtime>::put(expiry - 1);
      pallet_governance::CurrentEpochServicePhase::<Runtime>::put(
        pallet_governance::EpochServicePhase::FinalizedOutcome,
      );
      assert!(pallet_governance::PendingEnactments::<Runtime>::get().is_empty());
      assert!(pallet_governance::ProposalMaturityBuckets::<Runtime>::get(expiry).is_empty());
      let before = pallet_governance::FinalizedProposalIdsByDomain::<Runtime>::get(domain);
      let due = pallet_governance::FinalizedProposalOutcomeExpiryBuckets::<Runtime>::get(expiry);
      assert_eq!(before.len(), m);
      assert_eq!(before.encoded_size(), encoded_len(m));
      assert_eq!(due.len(), n);
      assert_eq!(
        due.iter().map(|touch| touch.item_id).collect::<Vec<_>>(),
        before[..n]
      );
      let pre_root = polkadot_sdk::sp_io::storage::root(crate::VERSION.state_version());
      let key = pallet_governance::FinalizedProposalIdsByDomain::<Runtime>::hashed_key_for(domain);
      let (charged, operations) = if observe {
        h1_storage_trace::key_operations("governance-cleanup", &key, || {
          Governance::on_initialize(expiry)
        })
      } else {
        (Governance::on_initialize(expiry), Vec::new())
      };
      let post_root = polkadot_sdk::sp_io::storage::root(crate::VERSION.state_version());
      assert_eq!(
        pallet_governance::FinalizedProposalIdsByDomain::<Runtime>::get(domain).as_slice(),
        &before[n..]
      );
      assert!(
        pallet_governance::FinalizedProposalOutcomeExpiryBuckets::<Runtime>::get(expiry).is_empty()
      );
      assert_eq!(
        pallet_governance::CurrentEpochServicePhase::<Runtime>::get(),
        pallet_governance::EpochServicePhase::RewardExpiry
      );
      assert_eq!(
        pallet_governance::LastProcessedEpoch::<Runtime>::get(),
        expiry - 1
      );
      (pre_root, post_root, charged, operations)
    })
  };
  let plain = execute(false);
  let observed = h1_storage_trace::recorded(|| execute(true));
  assert_eq!(
    (&plain.0, &plain.1, plain.2),
    (&observed.0, &observed.1, observed.2)
  );
  assert!(plain.3.is_empty());
  assert_eq!(observed.3.len(), 2 * n);
  let mut returned = 0usize;
  let mut submitted = 0usize;
  for (j, pair) in observed.3.chunks_exact(2).enumerate() {
    assert_eq!(pair[0], ("Get".into(), encoded_len(m - j), false));
    assert_eq!(pair[1], ("Put".into(), encoded_len(m - j - 1), false));
    returned += pair[0].1;
    submitted += pair[1].1;
  }
  let predicate_visits = (0..n).map(|j| m - j).sum::<usize>();
  assert_eq!(
    (returned, submitted, predicate_visits),
    (65_015_810, 65_011_712, 16_253_440)
  );
  println!(
    "GOVERNANCE_INDEX_LOGICAL_WORK_V1 {}",
    serde_json::json!({
      "due": n, "initialIndexIds": m, "keys": 1,
      "logicalGets": n, "logicalPuts": n,
      "returnedValueBytes": returned, "submittedValueBytes": submitted,
      "sourceRetainPredicateVisits": predicate_visits,
      "originalValueBytes": encoded_len(m), "finalValueBytes": encoded_len(m - n),
      "plainRootAndWeightPreserved": true, "setupAndVerificationExcluded": true,
      "notCpuBackendIOProofPriceOrAdmittedHistory": true
    })
  );
}

#[cfg(feature = "runtime-benchmarks")]
#[test]
fn finalized_cleanup_initialization_exposes_system_quarter_mismatch() {
  new_test_ext().execute_with(|| {
    type W = crate::weights::pallet_governance::SubstrateWeight<Runtime>;
    let (domain, expiry) = Governance::prepare_maximum_finalized_cleanup_hook().unwrap();
    let n = <Runtime as pallet_governance::Config>::MaxFinalizedProposalOutcomesPerBlock::get();
    let before = pallet_governance::FinalizedProposalIdsByDomain::<Runtime>::get(domain);
    let future = pallet_governance::FinalizedProposalOutcomeExpiryBuckets::<Runtime>::iter()
      .filter(|(epoch, _)| *epoch > expiry)
      .collect::<Vec<_>>();
    assert_eq!(before.len(), 16_384);
    assert_eq!(n, 1_024);
    assert!(pallet_governance::PendingEnactments::<Runtime>::get().is_empty());
    let issuance = Balances::total_issuance();
    let alice = System::account(ALICE);
    let bob = System::account(BOB);
    System::set_block_number(expiry);
    pallet_governance::LastProcessedEpoch::<Runtime>::put(expiry - 1);
    let charged = Governance::on_initialize(expiry);
    let expected = <W as pallet_governance::WeightInfo>::service_pending_enactments(0)
      .saturating_add(<W as pallet_governance::WeightInfo>::service_epoch_catch_up())
      .saturating_add(<W as pallet_governance::WeightInfo>::service_finalized_proposal_outcomes(n));
    assert_eq!(charged, expected);
    let quarter = crate::MAXIMUM_BLOCK_WEIGHT / 4;
    let index_bytes = before.encoded_size();
    assert_eq!(index_bytes, 65_540);
    assert!(
      charged.proof_size() < index_bytes as u64,
      "known owner coverage gap: full retained index is read by cleanup"
    );
    assert!(
      charged.ref_time() > quarter.ref_time(),
      "known configured policy violation"
    );
    assert!(charged.proof_size() <= quarter.proof_size());
    assert!(charged.all_lte(crate::configs::governance_config::GovernanceFixedWeight::get()));
    assert_eq!(
      pallet_governance::FinalizedProposalIdsByDomain::<Runtime>::get(domain).as_slice(),
      &before[n as usize..]
    );
    for item in before.iter().take(n as usize) {
      assert!(!pallet_governance::FinalizedProposals::<Runtime>::contains_key(domain, item));
      assert!(!pallet_governance::ProposalMetadataByItem::<Runtime>::contains_key(domain, item));
    }
    for (epoch, bucket) in future {
      assert_eq!(
        pallet_governance::FinalizedProposalOutcomeExpiryBuckets::<Runtime>::get(epoch),
        bucket
      );
    }
    assert!(
      pallet_governance::FinalizedProposalOutcomeExpiryBuckets::<Runtime>::get(expiry).is_empty()
    );
    assert_eq!(
      pallet_governance::CurrentEpochServicePhase::<Runtime>::get(),
      pallet_governance::EpochServicePhase::RewardExpiry
    );
    assert_eq!(Balances::total_issuance(), issuance);
    assert_eq!(System::account(ALICE), alice);
    assert_eq!(System::account(BOB), bob);
    println!(
      "GOVERNANCE_FIXED_CLEANUP_CALLER_V1 {}",
      serde_json::json!({
        "syntheticBenchmarkState": true, "notPhysicalTiming": true, "due": n,
        "remaining": before.len() - n as usize, "expiry": expiry,
        "retainedIndexEncodedBytes": index_bytes, "codecBytesAreNotMeasuredProof": true,
        "charged": [charged.ref_time(), charged.proof_size()],
        "quarter": [quarter.ref_time(), quarter.proof_size()]
      })
    );
  });
}

#[test]
fn finalized_cleanup_due_bucket_admits_distinct_domain_indices() {
  new_test_ext().execute_with(|| {
    let domains = [101, 102];
    let item = 7;
    let hash = note_advisory_preimage(ALICE, b"domain-diverse cleanup source");
    for (birth, item) in [(1, 7), (2, 8)] {
      System::set_block_number(birth);
      for domain in domains {
        assert_ok!(Governance::submit_proposal(
          RuntimeOrigin::root(),
          domain,
          item,
          ALICE,
          pallet_governance::ProposalCadenceMode::Ordinary,
          pallet_governance::ProposalPayloadKind::Intent,
          hash,
        ));
        assert_ok!(Governance::resolve_proposal(
          RuntimeOrigin::root(),
          domain,
          item,
          vec![ALICE].try_into().unwrap(),
        ));
        assert_eq!(
          pallet_governance::FinalizedProposalIdsByDomain::<Runtime>::get(domain).as_slice(),
          if birth == 1 { &[7][..] } else { &[7, 8][..] }
        );
        assert!(pallet_governance::FinalizedProposals::<Runtime>::contains_key(domain, item));
      }
    }
    let due = Governance::proposal_pending_enactment_at(domains[0], item).unwrap();
    assert_eq!(
      Governance::proposal_pending_enactment_at(domains[0], 8),
      Some(due + 1)
    );
    assert_eq!(
      Governance::proposal_pending_enactment_at(domains[1], item),
      Some(due)
    );
    System::set_block_number(due);
    Governance::on_initialize(due);
    for domain in domains {
      assert!(Governance::proposal_pending_enactment_at(domain, item).is_none());
    }
    System::set_block_number(due + 1);
    Governance::on_initialize(due + 1);
    let buckets = pallet_governance::FinalizedProposalOutcomeExpiryBuckets::<Runtime>::iter()
      .filter(|(_, entries)| entries.iter().any(|e| domains.contains(&e.domain)))
      .collect::<Vec<_>>();
    assert_eq!(buckets.len(), 2, "adjacent public finalized expiry cohorts");
    let expiry = buckets.iter().map(|(epoch, _)| *epoch).min().unwrap();
    let due_bucket =
      pallet_governance::FinalizedProposalOutcomeExpiryBuckets::<Runtime>::get(expiry);
    let future_bucket =
      pallet_governance::FinalizedProposalOutcomeExpiryBuckets::<Runtime>::get(expiry + 1);
    for domain in domains {
      assert!(
        due_bucket
          .iter()
          .any(|e| e.domain == domain && e.item_id == item)
      );
    }
    assert_ne!(
      pallet_governance::FinalizedProposalIdsByDomain::<Runtime>::hashed_key_for(domains[0]),
      pallet_governance::FinalizedProposalIdsByDomain::<Runtime>::hashed_key_for(domains[1])
    );
    let future = domains.map(|domain| {
      (
        pallet_governance::FinalizedProposals::<Runtime>::get(domain, 8),
        pallet_governance::ProposalMetadataByItem::<Runtime>::get(domain, 8),
      )
    });
    let balances = (
      Balances::total_issuance(),
      System::account(ALICE),
      System::account(BOB),
    );
    // Explicit maintenance-cursor fixture, not a claim of full public block history.
    pallet_governance::LastProcessedEpoch::<Runtime>::put(expiry - 1);
    System::set_block_number(expiry);
    let charged = Governance::on_initialize(expiry);
    type W = crate::weights::pallet_governance::SubstrateWeight<Runtime>;
    assert_eq!(
      charged,
      <W as pallet_governance::WeightInfo>::service_pending_enactments(0)
        .saturating_add(<W as pallet_governance::WeightInfo>::service_epoch_catch_up())
        .saturating_add(
          <W as pallet_governance::WeightInfo>::service_finalized_proposal_outcomes(2)
        )
    );
    for (index, domain) in domains.into_iter().enumerate() {
      assert_eq!(
        pallet_governance::FinalizedProposalIdsByDomain::<Runtime>::get(domain).as_slice(),
        &[8]
      );
      assert!(!pallet_governance::FinalizedProposals::<Runtime>::contains_key(domain, item));
      assert!(!pallet_governance::ProposalMetadataByItem::<Runtime>::contains_key(domain, item));
      assert_eq!(
        pallet_governance::FinalizedProposals::<Runtime>::get(domain, 8),
        future[index].0
      );
      assert_eq!(
        pallet_governance::ProposalMetadataByItem::<Runtime>::get(domain, 8),
        future[index].1
      );
    }
    assert!(
      pallet_governance::FinalizedProposalOutcomeExpiryBuckets::<Runtime>::get(expiry).is_empty()
    );
    assert_eq!(
      pallet_governance::FinalizedProposalOutcomeExpiryBuckets::<Runtime>::get(expiry + 1),
      future_bucket
    );
    assert_eq!(
      (
        Balances::total_issuance(),
        System::account(ALICE),
        System::account(BOB)
      ),
      balances
    );
    type Index = polkadot_sdk::frame_support::BoundedVec<
      u32,
      <Runtime as pallet_governance::Config>::MaxRecentFinalizedProposalsPerDomain,
    >;
    type Bucket = polkadot_sdk::frame_support::BoundedVec<
      pallet_governance::FinalizedProposalTouch<u32, u32>,
      <Runtime as pallet_governance::Config>::MaxFinalizedProposalOutcomesPerEpoch,
    >;
    let index_value_upper = Index::max_encoded_len();
    let bucket_value_upper = Bucket::max_encoded_len();
    let two_domain_value_upper = bucket_value_upper
      .checked_add(index_value_upper.checked_mul(2).unwrap())
      .unwrap();
    println!(
      "GOVERNANCE_CLEANUP_DOMAIN_SOURCE_V1 {}",
      serde_json::json!({
        "publicRootProposalAndResolution": true, "domains": domains, "item": item,
        "expiry": expiry, "retainedIndexKeys": 2,
        "syntheticCleanupCursor": true, "removed": 2, "futureRetained": 2,
        "maximumIndexValueBytes": index_value_upper, "maximumBucketValueBytes": bucket_value_upper,
        "twoDomainValueUpperNotProofOrReachableLower": two_domain_value_upper,
        "charged": [charged.ref_time(), charged.proof_size()],
        "notMaximumJointGeometryOrMeasuredProof": true
      })
    );
  });
}

#[test]
fn cleanup_co_read_estimate_does_not_collapse_distinct_keys() {
  use polkadot_sdk::frame_support::traits::StorageInfoTrait;
  let information = <Governance as StorageInfoTrait>::storage_info();
  let metadata = |name: &[u8]| {
    information
      .iter()
      .find(|entry| entry.storage_name == name)
      .unwrap()
  };
  let bucket = metadata(b"FinalizedProposalOutcomeExpiryBuckets");
  let index = metadata(b"FinalizedProposalIdsByDomain");
  assert_eq!(bucket.max_size, Some(8_214));
  assert_eq!(index.max_size, Some(65_560));
  assert_eq!(bucket.max_values, None);
  assert_eq!(index.max_values, None);
  for (name, size) in [
    (b"FinalizedProposals".as_slice(), 297),
    (b"ProposalMetadataByItem".as_slice(), 74),
    (b"ProposalWinningPrimaryOptionByItem".as_slice(), 41),
    (b"ProposalUrgentAuthorizedAt".as_slice(), 44),
  ] {
    assert_eq!(metadata(name).max_size, Some(size));
  }
  assert_eq!(
    pallet_governance::FinalizedProposals::<Runtime>::hashed_key_for(101, 110).len(),
    72
  );
  assert_eq!(
    pallet_governance::ProposalMetadataByItem::<Runtime>::hashed_key_for(101, 110).len(),
    72
  );
  assert_eq!(
    pallet_governance::ProposalWinningPrimaryOptionByItem::<Runtime>::hashed_key_for(101, 110)
      .len(),
    72
  );
  assert_eq!(
    pallet_governance::ProposalUrgentAuthorizedAt::<Runtime>::hashed_key_for(101, 110).len(),
    72
  );
  // Conditional SDK model only: five map layers at default1M entries plus two prefix layers.
  // Neither default cardinality nor balanced trie depth is certified by these metadata rows.
  let path_estimate = 7u64 * 15 * 33;
  let bucket_estimate = u64::from(bucket.max_size.unwrap()) + path_estimate;
  let index_estimate = u64::from(index.max_size.unwrap()) + path_estimate;
  let composed = |distinct_domains: u64| {
    bucket_estimate
      .checked_add(index_estimate.checked_mul(distinct_domains).unwrap())
      .unwrap()
  };
  assert_eq!((bucket_estimate, index_estimate), (11_679, 69_025));
  assert_eq!(composed(1), 80_704);
  assert_eq!(composed(2), 149_729);
  assert!(
    bucket_estimate.max(index_estimate) < 74_428,
    "rejected generated max-prefix estimate misses retained recorded read proof"
  );
  assert!(
    composed(1) >= 74_428,
    "finite observed coverage is not a production upper"
  );
  println!(
    "GOVERNANCE_CLEANUP_CONDITIONAL_PROOF_V1 {}",
    serde_json::json!({
      "assumedMapEntries": 1_000_000, "assumedMapDepth": 5, "prefixLayers": 2,
      "mapCardinalityMetadataBounded": false,
      "perBucket": bucket_estimate, "perIndex": index_estimate,
      "oneDomain": composed(1), "twoDomains": composed(2),
      "notProductionBound": true
    })
  );
}

#[test]
fn cleanup_equal_domain_indices_share_proof_value_not_logical_work() {
  use polkadot_sdk::{
    frame_support::BoundedVec,
    sp_core::Blake2Hasher,
    sp_trie::{
      LayoutV1, MemoryDB, Recorder, StorageProof, Trie, TrieConfiguration, TrieDBBuilder,
      TrieLayout,
    },
  };
  type Layout = LayoutV1<Blake2Hasher>;
  type Index =
    BoundedVec<u32, <Runtime as pallet_governance::Config>::MaxRecentFinalizedProposalsPerDomain>;
  assert_eq!(Layout::MAX_INLINE_VALUE, Some(33));
  let maximum = <Runtime as pallet_governance::Config>::MaxRecentFinalizedProposalsPerDomain::get();
  assert_eq!(maximum, 16384);
  let index: Index = (2000..2000 + maximum)
    .collect::<Vec<_>>()
    .try_into()
    .unwrap();
  let keys =
    [101u32, 102].map(pallet_governance::FinalizedProposalIdsByDomain::<Runtime>::hashed_key_for);
  assert_ne!(keys[0], keys[1]);
  assert!(keys.iter().all(|key| key.len() == 52));
  let population = 2 * u64::from(maximum);
  let mut sizes = Vec::new();
  for shared in [true, false] {
    let mut other = index.clone();
    if !shared {
      other[maximum as usize - 1] += 1;
    }
    let values = [index.encode(), other.encode()];
    assert_eq!(values[0].len(), 65540);
    assert_eq!(values[0].len(), values[1].len());
    let entries = keys
      .iter()
      .cloned()
      .zip(values.iter().cloned())
      .collect::<Vec<_>>();
    let mut database = MemoryDB::<Blake2Hasher>::default();
    let root = Layout::trie_build(&mut database, entries.clone());
    assert_eq!(root, Layout::trie_root(entries));
    let mut recorder = Recorder::<Layout>::new();
    {
      let trie = TrieDBBuilder::<Layout>::new(&database, &root)
        .with_recorder(&mut recorder)
        .build();
      for (key, value) in keys.iter().zip(&values) {
        assert_eq!(trie.get(key).unwrap().as_ref(), Some(value));
      }
    }
    let proof = StorageProof::new(recorder.drain().into_iter().map(|node| node.data));
    let payloads = proof
      .iter_nodes()
      .filter(|node| values.contains(node))
      .count();
    assert_eq!(payloads, if shared { 1 } else { 2 });
    let compact = proof.to_compact_proof::<Blake2Hasher>(root).unwrap();
    assert_eq!(
      compact
        .encoded_nodes
        .iter()
        .filter(|node| values.contains(node))
        .count(),
      payloads
    );
    let (replay, replay_root) = compact.to_memory_db::<Blake2Hasher>(&root).unwrap();
    assert_eq!(replay_root, root);
    let trie = TrieDBBuilder::<Layout>::new(&replay, &replay_root).build();
    let mut visits = 0u64;
    for (key, value) in keys.iter().zip(&values) {
      let bytes = trie.get(key).unwrap().unwrap();
      assert_eq!(&bytes, value);
      let mut ids = Index::decode(&mut &bytes[..]).unwrap().into_inner();
      ids.retain(|id| {
        visits += 1;
        *id != 2000
      });
      assert_eq!(ids.len(), maximum as usize - 1);
    }
    assert_eq!(visits, population, "source filtering is still per domain");
    let without_value = StorageProof::new(
      proof
        .iter_nodes()
        .filter(|node| **node != values[0])
        .cloned(),
    )
    .into_memory_db::<Blake2Hasher>();
    let incomplete = TrieDBBuilder::<Layout>::new(&without_value, &root).build();
    assert!(incomplete.get(&keys[0]).is_err());
    if shared {
      assert!(incomplete.get(&keys[1]).is_err());
      assert!(
        (compact.encoded_size() as u64) < 4 * population,
        "per-domain 4S is not a proof-size floor"
      );
    } else {
      assert_eq!(incomplete.get(&keys[1]).unwrap().as_ref(), Some(&values[1]));
    }
    sizes.push((proof.encoded_size(), compact.encoded_size()));
    println!(
      "GOVERNANCE_INDEX_VALUE_ALIAS_V1 {}",
      serde_json::json!({
        "shared": shared, "domains": 2, "population": population,
        "uniqueValueBlobs": payloads, "valueBytes": values[0].len(),
        "rawProofBytes": proof.encoded_size(), "compactProofBytes": compact.encoded_size(),
        "sourceRetainVisits": visits, "requiredValueAbsenceChecked": true,
        "inputProjectionNotGovernanceStatePoVHistoryCpuOrPrice": true
      })
    );
  }
  assert!(sizes[0].0 < sizes[1].0 && sizes[0].1 < sizes[1].1);
}

#[test]
fn cleanup_required_external_value_mass_counts_hash_classes_not_domains() {
  use polkadot_sdk::{
    frame_support::BoundedVec,
    sp_core::{Blake2Hasher, Hasher},
    sp_trie::{
      LayoutV1, MemoryDB, Recorder, StorageProof, Trie, TrieConfiguration, TrieDBBuilder,
      TrieLayout,
    },
  };
  use std::collections::BTreeMap;
  type Layout = LayoutV1<Blake2Hasher>;
  type Index =
    BoundedVec<u32, <Runtime as pallet_governance::Config>::MaxRecentFinalizedProposalsPerDomain>;
  assert_eq!(Layout::MAX_INLINE_VALUE, Some(33));
  let maximum = <Runtime as pallet_governance::Config>::MaxRecentFinalizedProposalsPerDomain::get();
  assert_eq!(maximum, 16384);
  let mut entries = Vec::new();
  let mut by_hash = BTreeMap::new();
  for ordinal in 0u32..41 {
    let class = if ordinal == 40 { 0 } else { ordinal };
    let start = 2000 + class * maximum;
    let ids: Index = (start..start + maximum)
      .collect::<Vec<_>>()
      .try_into()
      .unwrap();
    let value = ids.encode();
    assert_eq!(value.len(), 65540);
    let hash = Blake2Hasher::hash(&value);
    if let Some(previous) = by_hash.insert(hash, value.clone()) {
      assert_eq!(previous, value);
    }
    let key =
      pallet_governance::FinalizedProposalIdsByDomain::<Runtime>::hashed_key_for(101 + ordinal);
    assert_eq!(key.len(), 52);
    entries.push((key, value));
  }
  assert_eq!(entries.len(), 41);
  assert_eq!(by_hash.len(), 40);
  assert_eq!(entries[0].1, entries[40].1);
  let absence_values = [entries[0].1.clone(), entries[39].1.clone()];
  // trie_build requires full storage-key order, not numeric domain order.
  entries.sort_unstable_by(|left, right| left.0.cmp(&right.0));
  let mass = by_hash
    .values()
    .map(|value| value.len() as u64)
    .sum::<u64>();
  assert_eq!(mass, 2621600);
  assert!(
    mass
      < entries
        .iter()
        .map(|(_, value)| value.len() as u64)
        .sum::<u64>()
  );
  let quarter = (crate::MAXIMUM_BLOCK_WEIGHT / 4).proof_size();
  assert_eq!(mass.checked_sub(quarter), Some(160));
  let mut database = MemoryDB::<Blake2Hasher>::default();
  let root = Layout::trie_build(&mut database, entries.clone());
  assert_eq!(root, Layout::trie_root(entries.clone()));
  let mut recorder = Recorder::<Layout>::new();
  {
    let trie = TrieDBBuilder::<Layout>::new(&database, &root)
      .with_recorder(&mut recorder)
      .build();
    for (key, value) in &entries {
      assert_eq!(trie.get(key).unwrap().as_ref(), Some(value));
    }
  }
  let proof = StorageProof::new(recorder.drain().into_iter().map(|node| node.data));
  let compact = proof.to_compact_proof::<Blake2Hasher>(root).unwrap();
  for value in by_hash.values() {
    assert_eq!(proof.iter_nodes().filter(|node| *node == value).count(), 1);
    assert_eq!(
      compact
        .encoded_nodes
        .iter()
        .filter(|node| *node == value)
        .count(),
      1
    );
  }
  assert!(proof.encoded_size() as u64 >= mass);
  assert!(compact.encoded_size() as u64 >= mass);
  let (replay, replay_root) = compact.to_memory_db::<Blake2Hasher>(&root).unwrap();
  assert_eq!(replay_root, root);
  let trie = TrieDBBuilder::<Layout>::new(&replay, &root).build();
  for (key, value) in &entries {
    let actual = trie.get(key).unwrap().unwrap();
    assert_eq!(&actual, value);
    let mut input = &actual[..];
    assert_eq!(Index::decode(&mut input).unwrap().len(), maximum as usize);
    assert!(input.is_empty());
  }
  // One representative per multiplicity class: shared blob and private blob.
  for absent in absence_values {
    let missing = StorageProof::new(proof.iter_nodes().filter(|node| *node != &absent).cloned())
      .into_memory_db::<Blake2Hasher>();
    let trie = TrieDBBuilder::<Layout>::new(&missing, &root).build();
    for (key, value) in &entries {
      if value == &absent {
        assert!(trie.get(key).is_err());
      } else {
        assert_eq!(trie.get(key).unwrap().as_ref(), Some(value));
      }
    }
  }
  println!(
    "GOVERNANCE_REQUIRED_EXTERNAL_MASS_V1 {}",
    serde_json::json!({
      "domains": entries.len(), "logicalPopulation": u64::from(maximum) * entries.len() as u64,
      "distinctRequiredValueHashes": by_hash.len(), "valueBytes": 65540,
      "distinctPayloadMassBytes": mass, "rawProofBytes": proof.encoded_size(), "compactProofBytes": compact.encoded_size(),
      "numericQuarterProofBytes": quarter, "payloadExcessOverNumericQuarter": mass - quarter,
      "rawCompactRoundTripAndRequiredAbsence": true,
      "projectionNotGovernanceStateHistoryRecorderDeltaNetworkPoVCpuPriceOrImpossibility": true
    })
  );
}

#[test]
fn cleanup_index_logical_work_bound_covers_domain_and_population_partitions() {
  // Source/logical operands only: never a production Weight or physical-cost estimator.
  fn upper(n: u32, d: u32, population: u64, maximum: u32) -> Option<(u128, u128, u128)> {
    let (n, d, s, m) = (
      u128::from(n),
      u128::from(d),
      u128::from(population),
      u128::from(maximum),
    );
    if d == 0 || m == 0 || d > n || n > s || s > d * m {
      return None;
    }
    let (q, r) = (n / d, n % d);
    let balanced_shrink = d * q * (q - 1) / 2 + r * q;
    let k = n - d + 1;
    let visits = (n * m - balanced_shrink).min(k * (k + 1) / 2 + d - 1 + k * (s - n));
    let first_prefix = codec::Compact(maximum).encoded_size() as u128;
    let later_prefix = codec::Compact(maximum - 1).encoded_size() as u128;
    Some((
      visits,
      4 * visits + d * first_prefix + (n - d) * later_prefix,
      4 * (visits - n) + n * later_prefix,
    ))
  }

  fn check_partitions(
    maximum: u32,
    left: u32,
    parts: &mut Vec<(u32, u32)>,
    checked: &mut usize,
    corner_maximum: &mut u128,
  ) {
    if left != 0 {
      for m in 1..=maximum {
        for n in 1..=m {
          parts.push((n, m));
          check_partitions(maximum, left - 1, parts, checked, corner_maximum);
          parts.pop();
        }
      }
      return;
    }
    let n = parts.iter().map(|(n, _)| n).sum::<u32>();
    let d = parts.len() as u32;
    let population = parts.iter().map(|(_, m)| u64::from(*m)).sum::<u64>();
    let mut actual = (0u128, 0u128, 0u128);
    for &(due, members) in parts.iter() {
      let mut ids = (0..members).collect::<Vec<_>>();
      for expired in 0..due {
        actual.1 += ids.encoded_size() as u128;
        ids.retain(|id| {
          actual.0 += 1;
          *id != expired
        });
        if !ids.is_empty() {
          actual.2 += ids.encoded_size() as u128;
        }
      }
    }
    let mut previous = (0, 0, 0);
    for s in population..=u64::from(d) * u64::from(maximum) {
      let bound = upper(n, d, s, maximum).unwrap();
      assert!(actual.0 <= bound.0 && actual.1 <= bound.1 && actual.2 <= bound.2);
      assert!(previous.0 <= bound.0 && previous.1 <= bound.1 && previous.2 <= bound.2);
      previous = bound;
    }
    if maximum == 4 && n == 4 && d == 2 && population == 7 {
      *corner_maximum = (*corner_maximum).max(actual.0);
    }
    *checked += 1;
  }

  let (mut checked, mut corner_maximum) = (0, 0);
  for maximum in 1..=5 {
    for domains in 1..=3 {
      check_partitions(
        maximum,
        domains,
        &mut Vec::new(),
        &mut checked,
        &mut corner_maximum,
      );
    }
  }
  assert_eq!(checked, 5025);
  assert_eq!(corner_maximum, 12);
  assert_eq!(
    upper(4, 2, 7, 4).unwrap().0,
    14,
    "upper is not a tight/attained maximum"
  );
  for (n, d, s, m) in [
    (0, 0, 0, 1),
    (1, 0, 1, 1),
    (1, 2, 2, 1),
    (2, 1, 1, 2),
    (1, 1, 2, 1),
    (1, 1, 1, 0),
  ] {
    assert!(upper(n, d, s, m).is_none());
  }

  // Compact-prefix transitions, including deletion instead of encoding an empty Vec.
  for (members, due) in [(1u32, 1), (63, 2), (64, 2), (16383, 2), (16384, 2)] {
    let mut ids = (0..members).collect::<Vec<_>>();
    let (mut returned, mut submitted) = (0u128, 0u128);
    for expired in 0..due {
      returned += ids.encoded_size() as u128;
      ids.retain(|id| *id != expired);
      if !ids.is_empty() {
        submitted += ids.encoded_size() as u128;
      }
    }
    let bound = upper(due, 1, u64::from(members), members).unwrap();
    assert!(returned <= bound.1 && submitted <= bound.2);
  }

  assert_eq!(
    <Runtime as pallet_governance::Config>::MaxRecentFinalizedProposalsPerDomain::get(),
    16384
  );
  assert_eq!(
    <Runtime as pallet_governance::Config>::MaxFinalizedProposalOutcomesPerBlock::get(),
    1024
  );
  assert_eq!(
    <Runtime as pallet_governance::Config>::WinningVoteItemId::max_encoded_len(),
    4
  );
  // Consume closed large-profile facts without replaying any hook, observer or timer.
  assert_eq!(
    upper(1024, 1, 16384, 16384),
    Some((16_253_440, 65_015_810, 65_011_712))
  );
  assert_eq!(
    upper(1024, 1024, 16384, 16384),
    Some((16_384, 69_632, 63_488))
  );
  assert_eq!(
    upper(1024, 1024, 17536, 16384),
    Some((17_536, 74_240, 68_096))
  );
  assert_eq!(
    upper(1024, 1024, 16_777_216, 16384),
    Some((16_777_216, 67_112_960, 67_106_816))
  );
  let largest = u32::MAX;
  let full = u64::from(largest) * u64::from(largest);
  assert_eq!(
    upper(largest, largest, full, largest),
    Some((
      u128::from(full),
      4 * u128::from(full) + 5 * u128::from(largest),
      4 * u128::from(full) + u128::from(largest)
    ))
  );
}

#[test]
fn cleanup_ordinary_input_union_keeps_delete_paths_and_distinct_index_values() {
  use polkadot_sdk::frame_support::traits::StorageInfoTrait;
  assert_eq!(
    <Runtime as pallet_governance::Config>::MaxFinalizedProposalOutcomesPerEpoch::get(),
    1024
  );
  assert_eq!(
    <Runtime as pallet_governance::Config>::MaxFinalizedProposalOutcomesPerBlock::get(),
    1024
  );
  let information = <Governance as StorageInfoTrait>::storage_info();
  let families = [
    (b"FinalizedProposalOutcomeExpiryBuckets".as_slice(), 52u64),
    (b"FinalizedProposalIdsByDomain".as_slice(), 52),
    (b"FinalizedProposals".as_slice(), 72),
    (b"ProposalMetadataByItem".as_slice(), 72),
    (b"ProposalWinningPrimaryOptionByItem".as_slice(), 72),
    (b"ProposalUrgentAuthorizedAt".as_slice(), 72),
  ];
  let value_bytes = families.map(|(name, key_bytes)| {
    let info = information
      .iter()
      .find(|info| info.storage_name == name)
      .unwrap();
    u64::from(info.max_size.unwrap())
      .checked_sub(key_bytes - 32)
      .unwrap()
  });
  assert_eq!(value_bytes, [8194, 65540, 257, 34, 1, 4]);
  let blobs = value_bytes.map(|bytes| {
    if bytes > 32 {
      bytes + codec::Compact(bytes as u32).encoded_size() as u64
    } else {
      0
    }
  });
  assert_eq!(blobs, [8196, 65544, 259, 35, 0, 0]);
  // Two original external values in this maximum fixture, not an incremental recorder delta.
  let co_read_value_entries = blobs[0] + blobs[1];
  assert_eq!(co_read_value_entries, 73_740);
  assert!(69_025 < co_read_value_entries);
  let system_information = <System as StorageInfoTrait>::storage_info();
  let number = system_information
    .iter()
    .find(|info| info.storage_name == b"Number")
    .unwrap();
  assert_eq!((number.prefix.len(), number.max_size), (32, Some(4)));
  for (name, size) in [
    (b"LastProcessedEpoch".as_slice(), 4),
    (b"CurrentEpochServicePhase".as_slice(), 1),
    (b"PendingEnactments".as_slice(), 1026),
  ] {
    let info = information
      .iter()
      .find(|info| info.storage_name == name)
      .unwrap();
    assert_eq!((info.prefix.len(), info.max_size), (32, Some(size)));
  }
  assert_eq!(
    pallet_governance::ProposalMaturityBuckets::<Runtime>::hashed_key_for(1).len(),
    52
  );
  // Empty pending/maturity values are one byte even though their generic maxima are larger.
  assert_eq!(codec::Compact(0u32).encoded_size(), 1);
  let wrapper_delta = |initial_maturing: bool| {
    let keys = if initial_maturing {
      &[32u64, 32, 32, 32, 52][..]
    } else {
      &[32u64; 4][..]
    };
    let count = keys.len() as u64;
    let suffix = keys.iter().map(|bytes| 2 * (bytes - 32)).sum::<u64>();
    // The existing ordinary-key/foreign/repair premises apply at the same backend base.
    let read = (65 * count + suffix) * 650 + count * 1284;
    (count, read, read + count * 1284)
  };
  assert_eq!(wrapper_delta(false), (4, 174_136, 179_272));
  assert_eq!(wrapper_delta(true), (5, 243_670, 250_090));
  let project = |n: u64, d: u64| {
    assert!((1..=1024).contains(&n) && (1..=n).contains(&d));
    let counts = [1u64, d, n, n, n, n];
    // Reuse the ordinary H256/V1 owner: generic namespace paths and one foreign terminal.
    let paths = counts.iter().sum::<u64>();
    let suffix_positions = families
      .iter()
      .zip(counts)
      .map(|((_, key_bytes), count)| 2 * (key_bytes - 32) * count)
      .sum::<u64>();
    let payload = blobs
      .iter()
      .zip(counts)
      .map(|(bytes, count)| bytes * count)
      .sum::<u64>();
    let read_superset = (6 * 65 + suffix_positions) * 650 + paths * 1284 + payload + 5;
    // Every path is conservatively allowed deletion, including optional absences/updates.
    let repair = paths * 1284;
    assert_eq!(paths, 1 + d + 4 * n);
    assert_eq!(payload, 8196 + 65544 * d + 294 * n);
    assert_eq!(read_superset, 288985 + 92828 * d + 213430 * n);
    assert_eq!(read_superset + repair, 290269 + 94112 * d + 218566 * n);
    (paths, payload, read_superset, read_superset + repair)
  };
  assert_eq!(project(1, 1), (6, 74034, 595243, 602947));
  let one_domain = project(1024, 1);
  let distinct_domains = project(1024, 1024);
  assert_eq!((one_domain.2, one_domain.3), (218934133, 224195965));
  for (phase, expected) in [
    (false, (219108269, 224375237)),
    (true, (219177803, 224446055)),
  ] {
    let wrapper = wrapper_delta(phase);
    assert_eq!(
      (one_domain.2 + wrapper.1, one_domain.3 + wrapper.2),
      expected
    );
  }
  assert_eq!(
    (distinct_domains.2, distinct_domains.3),
    (313897177, 320472541)
  );
  let next_domain = project(2, 2);
  let same_domain = project(2, 1);
  assert_eq!(next_domain.2 - same_domain.2, 92828);
  assert_eq!(next_domain.3 - same_domain.3, 94112);
  let pending = u64::from(<Runtime as pallet_governance::Config>::MaxPendingEnactments::get());
  let per_epoch =
    u64::from(<Runtime as pallet_governance::Config>::MaxFinalizedProposalOutcomesPerEpoch::get());
  let per_domain =
    u64::from(<Runtime as pallet_governance::Config>::MaxRecentFinalizedProposalsPerDomain::get());
  let retention = u64::from(
    <Runtime as pallet_governance::Config>::FinalizedProposalOutcomeRetentionEpochs::get(),
  );
  assert_eq!(
    (pending, per_epoch, per_domain, retention),
    (128, 1024, 16384, 16)
  );
  assert_eq!(4 * per_domain + 8, blobs[1]);
  // Parameters describe one canonical backend base, never a newer cursor over older values.
  let joint_members = |domains: u64, debt: u64| {
    assert!((1..=1024).contains(&domains) && debt <= u64::from(u32::MAX));
    (domains * per_domain).min(pending + per_epoch * (retention + debt))
  };
  assert_eq!(joint_members(2, 0), 16512);
  assert!(
    joint_members(2, 0) > per_epoch * retention,
    "pending discovery slots are independent of terminal retention"
  );
  let joint_index_blob = |domains, debt| 4 * joint_members(domains, debt) + 8 * domains;
  assert_eq!(joint_index_blob(1, 1), blobs[1]);
  assert_eq!(joint_index_blob(1024, 1), 78336);
  let replace_index_only = |n, domains, debt| {
    let original = project(n, domains);
    let replacement = joint_index_blob(domains, debt);
    assert!(replacement <= blobs[1] * domains);
    (
      original.2 - blobs[1] * domains + replacement,
      original.3 - blobs[1] * domains + replacement,
    )
  };
  let joint_at_one = replace_index_only(1024, 1024, 1);
  assert_eq!(joint_at_one, (246858457, 253433821));
  let full_product_debt = (per_domain * 1024 - pending).div_ceil(per_epoch) - retention;
  assert_eq!(full_product_debt, 16368);
  assert!(joint_members(1024, full_product_debt - 1) < per_domain * 1024);
  assert_eq!(joint_members(1024, full_product_debt), per_domain * 1024);
  assert_eq!(
    replace_index_only(1024, 1024, full_product_debt),
    (distinct_domains.2, distinct_domains.3)
  );
  assert_eq!(joint_members(1024, u64::from(u32::MAX)), per_domain * 1024);
  assert_eq!(
    core::any::TypeId::of::<<Runtime as pallet_governance::Config>::DomainId>(),
    core::any::TypeId::of::<u32>()
  );
  let active_per_domain =
    u64::from(<Runtime as pallet_governance::Config>::MaxActiveProposalsPerDomain::get());
  assert_eq!(active_per_domain, 128);
  let active_global = active_per_domain * (u64::from(u32::MAX) + 1);
  assert_eq!(active_global, 549755813888);
  assert_eq!(
    core::any::TypeId::of::<<Runtime as pallet_governance::Config>::WinningVoteItemId>(),
    core::any::TypeId::of::<u32>()
  );
  let item_keys = [
    [
      pallet_governance::FinalizedProposals::<Runtime>::hashed_key_for(101, 110),
      pallet_governance::FinalizedProposals::<Runtime>::hashed_key_for(101, 111),
      pallet_governance::FinalizedProposals::<Runtime>::hashed_key_for(102, 110),
    ],
    [
      pallet_governance::ProposalMetadataByItem::<Runtime>::hashed_key_for(101, 110),
      pallet_governance::ProposalMetadataByItem::<Runtime>::hashed_key_for(101, 111),
      pallet_governance::ProposalMetadataByItem::<Runtime>::hashed_key_for(102, 110),
    ],
    [
      pallet_governance::ProposalWinningPrimaryOptionByItem::<Runtime>::hashed_key_for(101, 110),
      pallet_governance::ProposalWinningPrimaryOptionByItem::<Runtime>::hashed_key_for(101, 111),
      pallet_governance::ProposalWinningPrimaryOptionByItem::<Runtime>::hashed_key_for(102, 110),
    ],
    [
      pallet_governance::ProposalUrgentAuthorizedAt::<Runtime>::hashed_key_for(101, 110),
      pallet_governance::ProposalUrgentAuthorizedAt::<Runtime>::hashed_key_for(101, 111),
      pallet_governance::ProposalUrgentAuthorizedAt::<Runtime>::hashed_key_for(102, 110),
    ],
  ];
  for [first, same_domain, other_domain] in item_keys {
    assert_eq!(
      (first.len(), same_domain.len(), other_domain.len()),
      (72, 72, 72)
    );
    assert_eq!(&first[..52], &same_domain[..52]);
    assert_ne!(&first[..52], &other_domain[..52]);
    assert_ne!(&first[52..], &same_domain[52..]);
  }
  let forest = |n: u64, domains: u64, debt: u64, active: u64, group_domains: bool| {
    let previous = replace_index_only(n, domains, debt);
    assert!(active <= active_global);
    let finalized = pending + per_epoch * (retention + debt);
    // Whole-namespace populations, not only selected domains or expiring records.
    let populations = [
      retention + debt,
      finalized,
      finalized,
      active + finalized,
      finalized,
      active,
    ];
    let counts = [1u64, domains, n, n, n, n];
    let mut nodes = 0u64;
    for (((_, key_bytes), queries), population) in families.iter().zip(counts).zip(populations) {
      let separate_branches = 2 * queries * (key_bytes - 32);
      // Share only each complete hashed-domain prefix, never across storage namespaces.
      let branches = if group_domains && *key_bytes == 72 {
        2 * domains * (52 - 32) + 2 * queries * (key_bytes - 52)
      } else {
        separate_branches
      };
      assert!(branches <= separate_branches);
      let references = (16 * branches).min(population + branches + queries);
      // Reuse the nonprefix fixed-key forest owner; no hashed-key distribution assumption.
      let shared =
        7 * branches + queries * key_bytes + 33 * references + queries * (key_bytes + 37);
      assert!(shared <= 650 * branches);
      nodes += 65 * 650 + shared + 1284 * queries;
    }
    let payload = 8196 + 294 * n + joint_index_blob(domains, debt);
    let read = nodes + payload + 5;
    let net_delete = read + 1284 * (1 + domains + 4 * n);
    assert!(read <= previous.0 && net_delete <= previous.1);
    (read, net_delete, populations)
  };
  let no_active_forest = forest(1024, 1024, 1, 0, false);
  let broad_active_forest = forest(1024, 1024, 1, active_global, false);
  assert_eq!(
    (no_active_forest.0, no_active_forest.1),
    (25333864, 31909228)
  );
  assert_eq!(
    (broad_active_forest.0, broad_active_forest.1),
    (105788392, 112363756)
  );
  assert_eq!(
    broad_active_forest.2[3] - broad_active_forest.2[2],
    active_global
  );
  assert_eq!(broad_active_forest.2[5], active_global);
  assert!(
    broad_active_forest.0 > no_active_forest.0,
    "active metadata/urgency cannot inherit the finalized-only population"
  );
  let broad_debt_forest = forest(1024, 1024, u64::from(u32::MAX), active_global, false);
  assert_eq!(
    (broad_debt_forest.0, broad_debt_forest.1),
    (272384878, 278960242)
  );
  let grouped_single = forest(1024, 1, 1, active_global, true);
  let separate_single = forest(1024, 1, 1, active_global, false);
  assert_eq!((grouped_single.0, grouped_single.1), (55030345, 60292177));
  assert!(grouped_single.0 < separate_single.0);
  assert_eq!(
    grouped_single.1 - grouped_single.0,
    separate_single.1 - separate_single.0
  );
  let grouped_distinct = forest(1024, 1024, 1, active_global, true);
  assert_eq!(
    grouped_distinct, broad_active_forest,
    "one identity per domain shares no additional path"
  );
  assert_eq!(
    forest(1024, 1024, u64::from(u32::MAX), active_global, true),
    broad_debt_forest
  );
  println!(
    "GOVERNANCE_CLEANUP_ORDINARY_INPUT_UNION_V1 {}",
    serde_json::json!({
      "valueBytes": value_bytes, "externalBlobBytes": blobs,
      "maximumBucketAndIndexOriginalValueEntries": co_read_value_entries,
      "wrapperDeltaFinalizedOutcome": wrapper_delta(false),
      "wrapperDeltaMaturing": wrapper_delta(true),
      "valueEntryMassIsNotAnIncrementalRecorderDeltaFloor": true,
      "oneEntryOneDomain": project(1, 1), "maximumEntriesOneDomain": one_domain,
      "coarseDistinctDomainCorner": distinct_domains,
      "jointIndexBlobAtDebtOne": joint_index_blob(1024, 1),
      "jointReadAndDeleteInputAtDebtOne": joint_at_one,
      "fullTypedProductRestoredAtDebt": full_product_debt,
      "forestNoActiveAtDebtOne": no_active_forest,
      "forestBroadActiveAtDebtOne": broad_active_forest,
      "forestBroadDebtAndActive": broad_debt_forest,
      "groupedSingleDomainAtDebtOne": grouped_single,
      "groupedDistinctDomainsAtDebtOne": grouped_distinct,
      "domainPrefixBytes": 52,
      "groupingRetainsForeignValuesAndDeletionOwners": true,
      "populationOrder": ["expiryBuckets", "domainIndices", "finalized", "metadata", "winningOption", "urgency"],
      "activeGlobalTypedUpperNotAttainment": active_global,
      "debtIsDescriptiveParameterNotQualifiedCapOrGetter": true,
      "selectedPathsIncludeDeleteOnlyFamilies": true,
      "ordinarySourceAndHostConditionsRequired": true,
      "notFullHookHostCostPoVOrPhysicalPrice": true,
      "upperExcessDoesNotProveAttainmentOrImpossibility": true
    })
  );
}

#[test]
fn cleanup_present_key_path_bound_excludes_absence() {
  use polkadot_sdk::{
    sp_core::{Blake2Hasher, H256},
    sp_trie::{
      LayoutV1, MemoryDB, Trie, TrieDBBuilder, TrieDBMutBuilder, TrieLayout, TrieMut,
      recorder::Recorder,
    },
  };
  type Layout = LayoutV1<Blake2Hasher>;
  fn observe(
    db: &MemoryDB<Blake2Hasher>,
    root: H256,
    key: &[u8],
    value: &[u8],
  ) -> (bool, usize, usize) {
    let recorder = Recorder::<Blake2Hasher>::default();
    let present = {
      let mut sink = recorder.as_trie_recorder(root);
      TrieDBBuilder::<Layout>::new(db, &root)
        .with_recorder(&mut sink)
        .build()
        .get(key)
        .unwrap()
        .is_some()
    };
    let bytes = recorder.estimate_encoded_size();
    let proof = recorder.drain_storage_proof();
    (
      present,
      bytes,
      proof
        .iter_nodes()
        .filter(|node| node.as_slice() != value)
        .map(|node| node.len())
        .max()
        .unwrap(),
    )
  }
  assert_eq!(
    crate::VERSION.state_version(),
    polkadot_sdk::sp_core::storage::StateVersion::V1
  );
  assert!(!Layout::USE_EXTENSION);
  assert_eq!(Layout::MAX_INLINE_VALUE, Some(33));
  let key = pallet_governance::FinalizedProposalOutcomeExpiryBuckets::<Runtime>::hashed_key_for(17);
  assert_eq!(key.len(), 52);
  assert_eq!(
    pallet_governance::FinalizedProposalIdsByDomain::<Runtime>::hashed_key_for(101).len(),
    52
  );
  let nibbles = key.len() * 2;
  // Present-key path: <=104 consumed nibbles + terminal; every partial is within that key.
  // V1 node upper: header2 + partial52 + bitmap2 + value33 + sixteen child references33.
  let node_upper = 2 + key.len() + 2 + 33 + 16 * 33;
  let node_record_upper = vec![0u8; node_upper].encoded_size();
  let value = vec![7u8; 8_194];
  let present_only_upper = (nibbles + 1) * node_record_upper + value.encoded_size();
  let mut results = Vec::new();
  for absent in [false, true] {
    let mut db = MemoryDB::<Blake2Hasher>::default();
    let mut root = H256::default();
    {
      let mut trie = TrieDBMutBuilder::<Layout>::new(&mut db, &mut root).build();
      for position in 0..nibbles {
        let shift = if position % 2 == 0 { 4 } else { 0 };
        let old = (key[position / 2] >> shift) & 15;
        for nibble in 0u8..16 {
          if nibble == old {
            continue;
          }
          let mut sibling = key.clone();
          sibling[position / 2] = (sibling[position / 2] & !(15 << shift)) | (nibble << shift);
          trie.insert(&sibling, &[9u8; 32]).unwrap();
        }
      }
      if absent {
        let mut longer = key.clone();
        longer.resize(20_000, 3);
        trie.insert(&longer, &[9u8; 32]).unwrap();
      } else {
        trie.insert(&key, &value).unwrap();
      }
    }
    let (present, recorded, largest_node) = observe(&db, root, &key, &value);
    assert_eq!(present, !absent);
    if present {
      assert!(largest_node <= node_upper);
      assert!(recorded <= present_only_upper);
    } else {
      assert!(
        largest_node > node_upper,
        "absence does not bound terminal partial by queried key length"
      );
      assert!(
        recorded > present_only_upper,
        "counterexample to applying the present-key envelope to absence"
      );
    }
    if present {
      let mut descendant = key.clone();
      descendant.resize(20_000, 3);
      {
        let mut trie = TrieDBMutBuilder::<Layout>::from_existing(&mut db, &mut root).build();
        trie.insert(&descendant, &[9u8; 32]).unwrap();
      }
      let (still_present, before_delete, _) = observe(&db, root, &key, &value);
      assert!(still_present);
      assert!(before_delete <= present_only_upper);
      let parent_root = root;
      let recorder = Recorder::<Blake2Hasher>::default();
      {
        let mut sink = recorder.as_trie_recorder(parent_root);
        let mut trie = TrieDBMutBuilder::<Layout>::from_existing(&mut db, &mut root)
          .with_recorder(&mut sink)
          .build();
        assert!(trie.remove(&key).unwrap().is_some());
        trie.commit();
      }
      let deletion_bytes = recorder.estimate_encoded_size();
      let proof = recorder.drain_storage_proof();
      let largest = proof.iter_nodes().map(|node| node.len()).max().unwrap();
      assert_ne!(root, parent_root);
      assert!(
        largest > node_upper,
        "deletion may fetch an off-path descendant to compress the branch"
      );
      assert!(
        deletion_bytes > present_only_upper,
        "present-read bound is not a deletion/commit bound"
      );
      let trie = TrieDBBuilder::<Layout>::new(&db, &root).build();
      assert!(trie.get(&key).unwrap().is_none());
      assert_eq!(trie.get(&descendant).unwrap(), Some(vec![9u8; 32]));
      println!(
        "GOVERNANCE_TRIE_PRESENT_DELETE_SCOPE_V1 {}",
        serde_json::json!({
          "syntheticTrieNotRuntimeHistory": true, "presentReadBytes": before_delete,
          "presentReadUpper": present_only_upper, "deleteCommitBytes": deletion_bytes,
          "largestDeleteNode": largest, "globalKeyLengthBoundNotEstablished": true,
          "notProductionProofBound": true
        })
      );
    }
    results.push(serde_json::json!({"present": present, "recordedBytes": recorded, "largestStructuralNode": largest_node}));
  }
  println!(
    "GOVERNANCE_TRIE_PATH_SCOPE_V1 {}",
    serde_json::json!({
      "syntheticTrieNotRuntimeHistory": true, "keyBytes": key.len(), "siblingKeys": 15 * nibbles,
      "nodeUpper": node_upper, "nodeRecordUpper": node_record_upper,
      "presentOnlyReadUpper": present_only_upper,
      "excludes": "absence, deletion/commit witnesses, child tries, full storage-proof/container/network PoV", "results": results
    })
  );
}

#[test]
fn maximum_cid_invoice_pending_batch_preserves_capacity_prefix_and_future_member() {
  use pallet_governance::{
    ProposalExecutionDetail as Detail, ProposalExecutionFailureReason as Failure,
    ProposalExecutionSuccessDetail as Success,
  };
  new_test_ext().execute_with(|| {
    let visits = <Runtime as pallet_governance::Config>::MaxPendingEnactmentsPerBlock::get();
    assert_eq!(visits, 4);
    let domain = TACTICAL_GOVERNANCE_DOMAIN;
    let treasury = invoice_treasury();
    if !<Assets as FungiblesInspect<crate::AccountId>>::asset_exists(domain) {
      assert_ok!(Assets::force_create(RuntimeOrigin::root(), domain, ALICE.into(), true, 1));
    }
    let cid = cid::Cid::new_v1(0x55, cid::multihash::Multihash::<64>::wrap(0, &[7u8; 55]).unwrap()).to_string().into_bytes();
    assert_eq!(cid.len(), 96);
    let kind = pallet_governance::ProposalPayloadKind::L2TreasurySpend;
    let mut rows = Vec::new();
    for index in 0..=visits {
      if index == visits { System::set_block_number(2); }
      let beneficiary = crate::AccountId::new([10 + index as u8; 32]);
      let invoice_cid: pallet_governance::CidBytesOf<Runtime> = cid.clone().try_into().unwrap();
      let bytes = TacticalTreasuryInvoicePayload { invoice_cid: invoice_cid.clone(), treasury_account: treasury.clone(), beneficiary: beneficiary.clone(), payout_asset: domain, base_amount: 100 }.encode();
      assert_eq!(bytes.len(), TacticalTreasuryInvoicePayload::max_encoded_len());
      let hash = <Runtime as frame_system::Config>::Hashing::hash(&bytes);
      let expected = Success::TreasurySpendExecuted { invoice_cid, treasury_account: treasury.clone(), beneficiary: beneficiary.clone(), payout_asset: domain, base_amount: 100, scalar: pallet_governance::ProposalTreasurySpendScalar::Amplify, target_amount: 200, actual_amount: 150, capacity_limited: true, settlement_kind: pallet_governance::ProposalTreasurySpendSettlementKind::InvoiceScalarTransfer };
      assert!(rows.iter().all(|(_, _, prior_hash, _)| prior_hash != &hash));
      assert_ok!(Preimage::note_preimage(RuntimeOrigin::signed(ALICE), bytes));
      let item = 200 + index;
      assert_ok!(Governance::submit_proposal(RuntimeOrigin::root(), domain, item, ALICE, pallet_governance::ProposalCadenceMode::Ordinary, kind, hash));
      rows.push((item, beneficiary, hash, expected));
    }
    let primary = advance_to_primary_open();
    for (index, (item, _, _, _)) in rows.iter().enumerate() {
      if index == visits as usize { System::set_block_number(primary + 1); }
      assert_ok!(Governance::cast_vote(RuntimeOrigin::signed(ALICE), domain, *item, pallet_governance::ProposalVoteKind::Amplify));
      assert_ok!(Governance::resolve_proposal(RuntimeOrigin::root(), domain, *item, vec![ALICE].try_into().unwrap()));
    }
    assert_eq!(Assets::balance(domain, &treasury), 0);
    assert_ok!(<Assets as FungiblesMutate<crate::AccountId>>::mint_into(domain, &treasury, 550));
    let issuance = Assets::total_issuance(domain);
    let fee_sink = System::account(&actor_fee_sink_account());
    let actor = pallet_deos_actors::SovereignIndex::<Runtime>::get(&treasury).unwrap();
    let identity = Actors::actor_identity(actor);
    let members = pallet_governance::PendingEnactments::<Runtime>::get();
    assert_eq!(members.len(), (visits + 1) as usize);
    let due = Governance::proposal_pending_enactment_at(domain, rows[0].0).unwrap();
    let future = rows.last().unwrap();
    let future_due = Governance::proposal_pending_enactment_at(domain, future.0).unwrap();
    assert_eq!(future_due, due + 1);
    for (item, _, _, _) in rows.iter().take(visits as usize) {
      assert_eq!(Governance::proposal_pending_enactment_at(domain, *item), Some(due));
    }
    let future_record = pallet_governance::FinalizedProposals::<Runtime>::get(domain, future.0);
    let future_metadata = pallet_governance::ProposalMetadataByItem::<Runtime>::get(domain, future.0);
    service_pending_enactment(domain, rows[0].0);
    for (index, (item, beneficiary, _, expected)) in rows.iter().take(visits as usize).enumerate() {
      assert!(Governance::proposal_pending_enactment_at(domain, *item).is_none());
      let record = pallet_governance::FinalizedProposals::<Runtime>::get(domain, item).unwrap();
      assert!(matches!(&record.outcome, pallet_governance::FinalizedProposalOutcome::Approved { approval, .. } if approval.approved_epoch == primary && approval.winner_count == 1));
      if index < 3 {
        let amount = if index == 2 { 150 } else { 200 };
        let mut receipt = expected.clone();
        if let Success::TreasurySpendExecuted { actual_amount, capacity_limited, .. } = &mut receipt { *actual_amount = amount; *capacity_limited = amount < 200; }
        assert_eq!(record.execution_detail, Some(Detail::Succeeded(receipt)));
        // VetoCancelled has 23 more bytes than the reachable Approved outcome.
        assert_eq!(record.encoded_size() + 23, pallet_governance::FinalizedProposalRecord::<crate::AccountId, u32, crate::Hash, u32, pallet_governance::CidBytesOf<Runtime>>::max_encoded_len());
        assert_eq!(Assets::balance(domain, beneficiary), amount);
      } else {
        assert_eq!(record.execution_detail, Some(Detail::Failed(Failure::InsufficientTreasuryCapacity)));
        assert_eq!(Assets::balance(domain, beneficiary), 0);
      }
    }
    assert_eq!(Assets::balance(domain, &treasury), 0);
    assert_eq!(Assets::total_issuance(domain), issuance);
    assert_eq!(System::account(&actor_fee_sink_account()), fee_sink);
    assert_eq!(Actors::actor_identity(actor), identity);
    assert_eq!(pallet_governance::PendingEnactments::<Runtime>::get().as_slice(), &members[visits as usize..]);
    assert_eq!(pallet_governance::PendingEnactmentCursor::<Runtime>::get(), 0);
    let expiry = due + <Runtime as pallet_governance::Config>::FinalizedProposalOutcomeRetentionEpochs::get();
    let cleanup = pallet_governance::FinalizedProposalOutcomeExpiryBuckets::<Runtime>::get(expiry);
    assert_eq!(cleanup.as_slice(), &members[..visits as usize]);
    assert_eq!(Governance::proposal_pending_enactment_at(domain, future.0), Some(future_due));
    assert_eq!(pallet_governance::FinalizedProposals::<Runtime>::get(domain, future.0), future_record);
    assert_eq!(pallet_governance::ProposalMetadataByItem::<Runtime>::get(domain, future.0), future_metadata);
    assert_eq!(Assets::balance(domain, &future.1), 0);
    assert_ok!(<Assets as FungiblesMutate<crate::AccountId>>::mint_into(domain, &treasury, 200));
    let funded_issuance = Assets::total_issuance(domain);
    service_pending_enactment(domain, future.0);
    let mut receipt = future.3.clone();
    if let Success::TreasurySpendExecuted { actual_amount, capacity_limited, .. } = &mut receipt { *actual_amount = 200; *capacity_limited = false; }
    assert_eq!(Governance::proposal_execution_detail(domain, future.0), Some(Detail::Succeeded(receipt)));
    assert!(pallet_governance::PendingEnactments::<Runtime>::get().is_empty());
    assert!(!pallet_governance::PendingEnactmentCursor::<Runtime>::exists());
    assert!(Governance::proposal_pending_enactment_at(domain, future.0).is_none());
    assert_eq!(Assets::balance(domain, &future.1), 200);
    assert_eq!(Assets::balance(domain, &treasury), 0);
    assert_eq!(Assets::total_issuance(domain), funded_issuance);
    assert_eq!(System::account(&actor_fee_sink_account()), fee_sink);
    assert_eq!(Actors::actor_identity(actor), identity);
  });
}

#[cfg(feature = "runtime-benchmarks")]
#[test]
fn full_pending_protocol_hook_matches_prefreeze_context_and_receipts() {
  use pallet_governance::{
    ProposalExecutionDetail as Detail, ProposalExecutionSuccessDetail as Success,
    ProposalParameterChangeSurface as Surface, ProposalPayloadKind as Kind,
  };
  new_test_ext().execute_with(|| {
    type W = crate::weights::pallet_governance::SubstrateWeight<Runtime>;
    let domain = PROTOCOL_GOVERNANCE_DOMAIN;
    let code_hash = crate::Hash::repeat_byte(23);
    let new_fee = polkadot_sdk::sp_runtime::Perbill::from_percent(1);
    let capacity = <Runtime as pallet_governance::Config>::MaxPendingEnactments::get();
    let visits = <Runtime as pallet_governance::Config>::MaxPendingEnactmentsPerBlock::get();
    assert_eq!((capacity, visits), (128, 4));
    assert!(System::authorized_upgrade().is_none());
    assert_ne!(DeosRouter::router_fee(), new_fee);
    assert!(!Actors::global_circuit_breaker());
    assert!(Actors::block_resource_state().is_none());
    Actors::apply_user_creation_enabled(false);
    let sources = [
      (
        Kind::L1RootAction,
        StrategicRuntimeUpgradePayload { code_hash }.encode(),
        Success::RuntimeUpgradeAuthorized { code_hash },
      ),
      (
        Kind::L2ParameterChange,
        RuntimeCall::DeosRouter(pallet_deos_router::Call::update_router_fee { new_fee }).encode(),
        Success::ParameterChangeExecuted {
          surface: Surface::RouterFee,
        },
      ),
      (
        Kind::L2ParameterChange,
        RuntimeCall::Actors(pallet_deos_actors::Call::set_user_creation_enabled { enabled: true })
          .encode(),
        Success::ParameterChangeExecuted {
          surface: Surface::ActorUserCreationEnabled,
        },
      ),
      (
        Kind::L2ParameterChange,
        RuntimeCall::Actors(pallet_deos_actors::Call::set_global_circuit_breaker { paused: true })
          .encode(),
        Success::ParameterChangeExecuted {
          surface: Surface::ActorGlobalCircuitBreaker,
        },
      ),
    ];
    let mut rows = Vec::new();
    for (kind, bytes, expected) in sources {
      let hash = <Runtime as frame_system::Config>::Hashing::hash(&bytes);
      assert!(rows.iter().all(|(_, prior, _)| prior != &hash));
      assert!(
        RuntimeProposalPayloadPreimageProvider::validate_for_witness(domain, kind, &hash, &bytes)
          .is_ok()
      );
      assert_ok!(Preimage::note_preimage(RuntimeOrigin::signed(ALICE), bytes));
      rows.push((kind, hash, expected));
    }
    let (cleanup_domain, old_expiry) =
      Governance::prepare_maximum_finalized_cleanup_hook().unwrap();
    assert_ne!(cleanup_domain, domain);
    let old_ids = pallet_governance::FinalizedProposalIdsByDomain::<Runtime>::get(cleanup_domain);
    assert_eq!(old_ids.len(), 16_384);
    let now = old_expiry + 1;
    pallet_governance::LastProcessedEpoch::<Runtime>::put(old_expiry - 1);
    let verify_pending_topology = Governance::prepare_full_pending_enactment_hook(
      now,
      false,
      Some((domain, rows[0].0, rows[0].1, None)),
    )
    .unwrap();
    let members = pallet_governance::PendingEnactments::<Runtime>::get();
    assert_eq!(members.len(), capacity as usize);
    let first_due = (capacity - visits) as usize;
    for (member, (kind, hash, _)) in members[first_due..].iter().zip(&rows) {
      assert_eq!(member.domain, domain);
      pallet_governance::ProposalMetadataByItem::<Runtime>::mutate(
        domain,
        member.item_id,
        |metadata| {
          let metadata = metadata.as_mut().unwrap();
          metadata.payload_kind = *kind;
          metadata.payload_hash = *hash;
        },
      );
      assert_eq!(
        Governance::proposal_pending_enactment_at(domain, member.item_id),
        Some(now)
      );
      assert_eq!(
        Governance::proposal_execution_detail(domain, member.item_id),
        None
      );
    }
    assert!(
      Actors::block_resource_state().is_none(),
      "no synthetic post-freeze state in this initialization source"
    );
    let next_actor = Actors::next_actor_id();
    let actor_count = Actors::active_actor_count();
    let fee_sink = System::account(&actor_fee_sink_account());
    #[cfg(feature = "try-runtime")]
    assert_ok!(<Governance as Hooks<crate::BlockNumber>>::try_state(now));
    let charged = Governance::on_initialize(now);
    let n = <Runtime as pallet_governance::Config>::MaxFinalizedProposalOutcomesPerBlock::get();
    let expected_charge = <W as pallet_governance::WeightInfo>::service_pending_enactments(visits)
      .saturating_add(<W as pallet_governance::WeightInfo>::service_epoch_catch_up())
      .saturating_add(<W as pallet_governance::WeightInfo>::service_finalized_proposal_outcomes(n));
    assert_eq!(charged, expected_charge);
    verify_pending_topology(&[]).unwrap();
    for (member, (_, _, expected)) in members[first_due..].iter().zip(&rows) {
      assert_eq!(
        Governance::proposal_execution_detail(domain, member.item_id),
        Some(Detail::Succeeded(expected.clone()))
      );
    }
    assert_eq!(
      System::authorized_upgrade().unwrap().code_hash(),
      &code_hash
    );
    assert_eq!(
      Governance::authorized_runtime_upgrade(),
      Some(pallet_governance::AuthorizedRuntimeUpgrade {
        code_hash,
        check_version: true
      })
    );
    assert_eq!(DeosRouter::router_fee(), new_fee);
    assert!(Actors::user_creation_enabled());
    assert!(Actors::global_circuit_breaker());
    assert!(Actors::block_resource_state().is_none());
    assert_eq!(Actors::next_actor_id(), next_actor);
    assert_eq!(Actors::active_actor_count(), actor_count);
    assert_eq!(System::account(&actor_fee_sink_account()), fee_sink);
    assert_eq!(
      pallet_governance::PendingEnactments::<Runtime>::get().as_slice(),
      &members[..first_due]
    );
    assert_eq!(
      pallet_governance::LastProcessedEpoch::<Runtime>::get(),
      old_expiry - 1
    );
    assert_eq!(
      pallet_governance::CurrentEpochServicePhase::<Runtime>::get(),
      pallet_governance::EpochServicePhase::RewardExpiry
    );
    assert_eq!(
      pallet_governance::FinalizedProposalIdsByDomain::<Runtime>::get(cleanup_domain).as_slice(),
      &old_ids[n as usize..]
    );
    assert!(
      pallet_governance::FinalizedProposalOutcomeExpiryBuckets::<Runtime>::get(old_expiry)
        .is_empty()
    );
    #[cfg(feature = "try-runtime")]
    assert_ok!(<Governance as Hooks<crate::BlockNumber>>::try_state(now));
    println!(
      "GOVERNANCE_FULL_PENDING_PROTOCOL_HOOK_SOURCE_V1 {}",
      serde_json::json!({
        "pendingBefore": capacity, "visited": visits, "distinctDuePreimages": rows.len(),
        "effects": ["upgradeAuthorization", "routerFee", "userCreation", "globalCircuitBreaker"],
        "currentResourceStateAbsentBeforeAndAfter": true, "actualHook": true,
        "oldCleanup": n, "oldIndexBefore": old_ids.len(), "oldExpiry": old_expiry,
        "distinctPendingAndCleanupDomains": true, "futurePending": first_due,
        "syntheticNotPublicHistoryOrJointMaximum": true,
        "notPostfreezeHaltFailureRollbackOrPhysicalPrice": true
      })
    );
  });
}

#[cfg(feature = "runtime-benchmarks")]
fn verify_full_pending_invoice_hook(missing_and_capacity_failure: bool, predecessor_source: bool) {
  use pallet_governance::{
    BenchmarkHelper as _, ProposalExecutionDetail as Detail,
    ProposalExecutionFailureReason as Failure, ProposalExecutionSuccessDetail as Success,
  };
  use polkadot_sdk::sp_runtime::Either;
  new_test_ext().execute_with(|| {
    type W = crate::weights::pallet_governance::SubstrateWeight<Runtime>;
    let visits = <Runtime as pallet_governance::Config>::MaxPendingEnactmentsPerBlock::get();
    let capacity = <Runtime as pallet_governance::Config>::MaxPendingEnactments::get();
    assert_eq!((capacity, visits), (128, 4));
    let domain = TACTICAL_GOVERNANCE_DOMAIN;
    let kind = pallet_governance::ProposalPayloadKind::L2TreasurySpend;
    let mut rows = Vec::new();
    for index in 0..visits {
      let beneficiary = crate::AccountId::new([60 + index as u8; 32]);
      let (prepared_domain, prepared_kind, hash, receipt) = <Runtime as pallet_governance::Config>::BenchmarkHelper::prepare_maximum_finalized_execution(&beneficiary).unwrap();
      assert_eq!((prepared_domain, prepared_kind), (domain, kind));
      let Success::TreasurySpendExecuted { invoice_cid, treasury_account, payout_asset, base_amount, .. } = &receipt else {
        panic!("maximum reference receipt must be an Invoice")
      };
      assert_eq!(invoice_cid.len(), 96);
      let bytes = TacticalTreasuryInvoicePayload { invoice_cid: invoice_cid.clone(), treasury_account: treasury_account.clone(), beneficiary, payout_asset: *payout_asset, base_amount: *base_amount }.encode();
      assert_eq!(bytes.len(), TacticalTreasuryInvoicePayload::max_encoded_len());
      assert_eq!(<Runtime as frame_system::Config>::Hashing::hash(&bytes), hash);
      assert!(rows.iter().all(|(previous, _)| previous != &hash));
      assert_ok!(Preimage::note_preimage(RuntimeOrigin::signed(ALICE), bytes));
      rows.push((hash, receipt));
    }
    let now = 1 + <Runtime as pallet_governance::Config>::ProposalEnactmentDelay::get() + 17;
    let preparation_epoch = if predecessor_source { now - 1 } else { now };
    pallet_governance::LastProcessedEpoch::<Runtime>::put(preparation_epoch);
    if !missing_and_capacity_failure {
      let missing = crate::Hash::repeat_byte(0xaf);
      assert!(!RuntimeProposalPayloadPreimageProvider::have_preimage(&missing));
      for (payload_kind, hash) in [(pallet_governance::ProposalPayloadKind::Intent, rows[0].0), (kind, missing)] {
        let before = polkadot_sdk::sp_io::storage::root(polkadot_sdk::sp_runtime::StateVersion::V1);
        assert!(matches!(Governance::prepare_full_pending_enactment_hook(now, false, Some((domain, payload_kind, hash, None))), Err(polkadot_sdk::frame_benchmarking::BenchmarkError::Skip)));
        assert_eq!(polkadot_sdk::sp_io::storage::root(polkadot_sdk::sp_runtime::StateVersion::V1), before);
      }
    }
    let user_creation = pallet_deos_actors::UserCreationEnabled::<Runtime>::get();
    let payload_source = Some((domain, kind, rows[0].0, Some(pallet_governance::ProposalPrimaryTrackOption::Amplify)));
    let verify_pending_topology = if predecessor_source {
      Either::Left(Governance::prepare_full_pending_enactment_parent(now, payload_source).unwrap())
    } else {
      Either::Right(Governance::prepare_full_pending_enactment_hook(now, false, payload_source).unwrap())
    };
    assert_eq!(System::block_number(), preparation_epoch);
    if predecessor_source {
      let retention = <Runtime as pallet_governance::Config>::FinalizedProposalOutcomeRetentionEpochs::get();
      assert!(pallet_governance::FinalizedProposalOutcomeExpiryBuckets::<Runtime>::get(now + retention).is_empty());
      let peers = pallet_governance::FinalizedProposalOutcomeExpiryBuckets::<Runtime>::get(preparation_epoch + retention);
      assert_eq!(peers.len(), 1020);
      for touch in peers {
        assert!(matches!(pallet_governance::FinalizedProposals::<Runtime>::get(touch.domain, touch.item_id).unwrap().outcome, pallet_governance::FinalizedProposalOutcome::Rejected { finalized_epoch, .. } if finalized_epoch == preparation_epoch));
      }
    }
    assert_eq!(pallet_deos_actors::UserCreationEnabled::<Runtime>::get(), user_creation, "supplied payload must not invoke the default User-admission setup");
    let members = pallet_governance::PendingEnactments::<Runtime>::get();
    assert_eq!(members.len(), capacity as usize);
    let first_due = (capacity - visits) as usize;
    for member in &members {
      assert_eq!(member.domain, domain);
      let record = pallet_governance::FinalizedProposals::<Runtime>::get(domain, member.item_id).unwrap();
      assert!(matches!(record.outcome, pallet_governance::FinalizedProposalOutcome::Approved { approval, .. } if approval.approved_epoch <= preparation_epoch));
      assert_eq!(Governance::proposal_winning_primary_option(domain, member.item_id), Some(pallet_governance::ProposalPrimaryTrackOption::Amplify));
    }
    for (member, (hash, _)) in members[first_due..].iter().zip(&rows) {
      pallet_governance::ProposalMetadataByItem::<Runtime>::mutate(domain, member.item_id, |metadata| metadata.as_mut().unwrap().payload_hash = *hash);
      assert_eq!(Governance::proposal_pending_enactment_at(domain, member.item_id), Some(now));
      assert_eq!(Governance::proposal_execution_detail(domain, member.item_id), None);
    }
    if missing_and_capacity_failure {
      assert!(!RuntimeProposalPayloadPreimageProvider::preimage_requested(&rows[0].0));
      assert_ok!(Preimage::unnote_preimage(RuntimeOrigin::signed(ALICE), rows[0].0));
      assert!(!RuntimeProposalPayloadPreimageProvider::have_preimage(&rows[0].0));
    }
    let expected_failures = if missing_and_capacity_failure {
      vec![(members[first_due].item_id, Failure::MissingPreimage), (members[first_due + 3].item_id, Failure::InsufficientTreasuryCapacity)]
    } else { Vec::new() };
    let payouts = if missing_and_capacity_failure { [0, 200, 200, 0] } else { [200, 200, 200, 150] };
    let treasury = invoice_treasury();
    assert_eq!(Assets::balance(domain, &treasury), 0);
    assert_ok!(<Assets as FungiblesMutate<crate::AccountId>>::mint_into(domain, &treasury, if missing_and_capacity_failure { 400 } else { 750 }));
    let issuance = Assets::total_issuance(domain);
    let fee_sink = System::account(&actor_fee_sink_account());
    let actor = pallet_deos_actors::SovereignIndex::<Runtime>::get(&treasury).unwrap();
    let identity = Actors::actor_identity(actor);
    #[cfg(feature = "try-runtime")]
    assert_ok!(<Governance as Hooks<crate::BlockNumber>>::try_state(preparation_epoch));
    if predecessor_source {
      System::set_block_number(now);
    }
    let charged = Governance::on_initialize(now);
    let expected_charge = <W as pallet_governance::WeightInfo>::service_pending_enactments(visits)
      .saturating_add(if predecessor_source { <W as pallet_governance::WeightInfo>::service_epoch_catch_up() } else { polkadot_sdk::frame_support::weights::Weight::zero() });
    assert_eq!(charged, expected_charge);
    match verify_pending_topology {
      Either::Left(verify) => verify(&expected_failures),
      Either::Right(verify) => verify(&expected_failures),
    }.unwrap();
    for (index, (member, (_, expected))) in members[first_due..].iter().zip(&rows).enumerate() {
      let actual = payouts[index];
      let failure = expected_failures.iter().find_map(|(item_id, reason)| (*item_id == member.item_id).then_some(*reason));
      if let Some(reason) = failure {
        assert_eq!(Governance::proposal_execution_detail(domain, member.item_id), Some(Detail::Failed(reason)));
        let Success::TreasurySpendExecuted { beneficiary, .. } = expected else { panic!("source receipt must remain an Invoice") };
        assert_eq!(Assets::balance(domain, beneficiary), 0);
        continue;
      }
      let mut expected = expected.clone();
      let Success::TreasurySpendExecuted { actual_amount, capacity_limited, beneficiary, .. } = &mut expected else { panic!("source receipt must remain an Invoice") };
      *actual_amount = actual;
      *capacity_limited = actual < 200;
      assert_eq!(Assets::balance(domain, beneficiary), actual);
      let record = pallet_governance::FinalizedProposals::<Runtime>::get(domain, member.item_id).unwrap();
      assert_eq!(record.execution_detail, Some(Detail::Succeeded(expected)));
      assert_eq!(record.encoded_size() + 23, pallet_governance::FinalizedProposalRecord::<crate::AccountId, u32, crate::Hash, u32, pallet_governance::CidBytesOf<Runtime>>::max_encoded_len());
    }
    assert_eq!(Assets::balance(domain, &treasury), 0);
    assert_eq!(Assets::total_issuance(domain), issuance);
    assert_eq!(System::account(&actor_fee_sink_account()), fee_sink);
    assert_eq!(Actors::actor_identity(actor), identity);
    assert_eq!(pallet_governance::PendingEnactments::<Runtime>::get().as_slice(), &members[..first_due]);
    assert_eq!(pallet_governance::LastProcessedEpoch::<Runtime>::get(), now);
    #[cfg(feature = "try-runtime")]
    assert_ok!(<Governance as Hooks<crate::BlockNumber>>::try_state(now));
    let marker = if missing_and_capacity_failure { "GOVERNANCE_FULL_PENDING_INVOICE_FAILURE_HOOK_SOURCE_V1" } else { "GOVERNANCE_FULL_PENDING_INVOICE_HOOK_SOURCE_V1" };
    println!("{marker} {}", serde_json::json!({
      "pendingBefore": capacity, "visited": visits, "distinctDuePreimages": rows.len(),
      "cidBytes": 96, "payloadBytes": TacticalTreasuryInvoicePayload::max_encoded_len(),
      "actualPayouts": payouts, "futurePending": first_due, "expectedFailures": expected_failures.len(),
      "actualHook": true, "historyAlreadyCompletedAtCurrentEpoch": !predecessor_source,
      "predecessorClockSource": predecessor_source, "preparationEpoch": preparation_epoch,
      "syntheticNotPublicHistoryOrJointMaximum": true,
      "notMutationBeforeErrorOrLateBookkeepingRollbackEvidence": true,
      "notPhysicalTimingProofOrProductionPrice": true
    }));
  });
}

#[cfg(feature = "runtime-benchmarks")]
#[test]
fn full_pending_invoice_hook_binds_distinct_maximum_payloads_and_receipts() {
  verify_full_pending_invoice_hook(false, false);
}

#[cfg(feature = "runtime-benchmarks")]
#[test]
fn full_pending_invoice_hook_commits_missing_and_capacity_failures() {
  verify_full_pending_invoice_hook(true, false);
}

#[cfg(feature = "runtime-benchmarks")]
#[test]
fn full_pending_invoice_parent_source_preserves_predecessor_chronology() {
  verify_full_pending_invoice_hook(true, true);
}

#[cfg(feature = "runtime-benchmarks")]
#[test]
fn finalized_invoice_benchmark_template_matches_real_enactment() {
  use pallet_governance::BenchmarkHelper as _;
  new_test_ext().execute_with(|| {
    let previous = pallet_deos_actors::SovereignIndex::<Runtime>::get(invoice_treasury()).unwrap();
    assert_ok!(Actors::close_actor(RuntimeOrigin::root(), previous));
    let (domain, kind, hash, expected) =
      <Runtime as pallet_governance::Config>::BenchmarkHelper::prepare_maximum_finalized_execution(
        &BOB,
      )
      .unwrap();
    assert_eq!(
      kind,
      pallet_governance::ProposalPayloadKind::L2TreasurySpend
    );
    let pallet_governance::ProposalExecutionSuccessDetail::TreasurySpendExecuted {
      ref invoice_cid,
      ref treasury_account,
      ref beneficiary,
      payout_asset,
      base_amount,
      ..
    } = expected
    else {
      panic!("maximum reference receipt must be an Invoice")
    };
    assert_eq!(invoice_cid.len(), 96);
    assert_ne!(
      pallet_deos_actors::SovereignIndex::<Runtime>::get(treasury_account),
      Some(previous)
    );
    assert_eq!(Assets::balance(payout_asset, treasury_account), 0);
    let beneficiary_before = Assets::balance(payout_asset, &BOB);
    assert_ok!(<Assets as FungiblesMutate<crate::AccountId>>::mint_into(
      payout_asset,
      treasury_account,
      150
    ));
    let bytes = TacticalTreasuryInvoicePayload {
      invoice_cid: invoice_cid.clone(),
      treasury_account: treasury_account.clone(),
      beneficiary: beneficiary.clone(),
      payout_asset,
      base_amount,
    }
    .encode();
    assert_eq!(
      <Runtime as frame_system::Config>::Hashing::hash(&bytes),
      hash
    );
    approve_invoice_preimage(bytes, 106, pallet_governance::ProposalVoteKind::Amplify);
    let issuance = Assets::total_issuance(payout_asset);
    let fee_sink = System::account(&actor_fee_sink_account());
    service_pending_enactment(domain, 106);
    let record = pallet_governance::FinalizedProposals::<Runtime>::get(domain, 106).unwrap();
    assert_eq!(
      record.execution_detail,
      Some(pallet_governance::ProposalExecutionDetail::Succeeded(
        expected.clone()
      ))
    );
    assert_eq!(
      record.encoded_size() + pallet_governance::FinalizedProposalOutcome::<u32>::max_encoded_len()
        - record.outcome.encoded_size(),
      pallet_governance::FinalizedProposalRecord::<
        crate::AccountId,
        u32,
        crate::Hash,
        u32,
        pallet_governance::CidBytesOf<Runtime>,
      >::max_encoded_len()
    );
    assert_eq!(
      Assets::balance(payout_asset, &BOB),
      beneficiary_before + 150
    );
    assert_eq!(Assets::balance(payout_asset, treasury_account), 0);
    assert_eq!(Assets::total_issuance(payout_asset), issuance);
    assert_eq!(System::account(&actor_fee_sink_account()), fee_sink);
  });
}

#[test]
fn l2_treasury_spend_invoice_codec_matches_browser_source_vector() {
  let cid = invoice_cid();
  assert_eq!(
    cid.as_slice(),
    b"bafkreiaha4dqobyha4dqobyha4dqobyha4dqobyha4dqobyha4dqobyha4"
  );
  let payload = TacticalTreasuryInvoicePayload {
    invoice_cid: cid.clone(),
    treasury_account: crate::AccountId::new([0x11; 32]),
    beneficiary: crate::AccountId::new([0x22; 32]),
    payout_asset: 42,
    base_amount: 100,
  };
  let mut expected = vec![0xec];
  expected.extend_from_slice(&cid);
  expected.extend_from_slice(&[0x11; 32]);
  expected.extend_from_slice(&[0x22; 32]);
  expected.extend_from_slice(&42u32.to_le_bytes());
  expected.extend_from_slice(&100u128.to_le_bytes());
  assert_eq!(payload.encode(), expected);
  let mut cursor = expected.as_slice();
  assert!(TacticalTreasuryInvoicePayload::decode(&mut cursor).unwrap() == payload);
  assert!(cursor.is_empty());
  assert_eq!(TacticalTreasuryInvoicePayload::max_encoded_len(), 182);
  let long_cid = cid::Cid::new_v1(
    0x55,
    cid::multihash::Multihash::<64>::wrap(0, &[7u8; 36]).unwrap(),
  )
  .to_string()
  .into_bytes();
  assert_eq!(long_cid.len(), 65);
  let long = TacticalTreasuryInvoicePayload {
    invoice_cid: long_cid.try_into().unwrap(),
    ..payload
  };
  assert_eq!(&long.encode()[..2], &[5, 1]);
  let max_cid = cid::Cid::new_v1(
    0x55,
    cid::multihash::Multihash::<64>::wrap(0, &[7u8; 55]).unwrap(),
  )
  .to_string()
  .into_bytes();
  assert_eq!(max_cid.len(), 96);
  let maximum = TacticalTreasuryInvoicePayload {
    invoice_cid: max_cid.try_into().unwrap(),
    treasury_account: invoice_treasury(),
    ..long
  }
  .encode();
  assert_eq!(
    maximum.len(),
    TacticalTreasuryInvoicePayload::max_encoded_len()
  );
  new_test_ext().execute_with(|| {
    assert!(
      RuntimeProposalPayloadPreimageProvider::validate_for_witness(
        TACTICAL_GOVERNANCE_DOMAIN,
        pallet_governance::ProposalPayloadKind::L2TreasurySpend,
        &<Runtime as frame_system::Config>::Hashing::hash(&maximum),
        &maximum
      )
      .is_ok()
    );
  });
}

#[test]
fn l2_treasury_spend_rejects_noncanonical_invoice_identity() {
  use pallet_governance::{ProposalExecutionFailureReason as Failure, ProposalPayloadKind as Kind};
  let valid = String::from_utf8(invoice_cid().into_inner()).unwrap();
  let digest = cid::multihash::Multihash::<64>::wrap(0x12, &[7u8; 32]).unwrap();
  let v0 = cid::Cid::new_v0(digest).unwrap().to_string();
  let canonical = cid::Cid::try_from(valid.as_str()).unwrap();
  let mut trailing_bytes = canonical.to_bytes();
  trailing_bytes.push(0);
  let trailing = cid::multibase::encode(cid::multibase::Base::Base32Lower, trailing_bytes);
  let path = format!("/ipfs/{valid}");
  // Upstream accepts these aliases; canonical equality, not parsing alone, must reject them.
  for alias in [&path, &trailing] {
    assert_eq!(cid::Cid::try_from(alias.as_str()).unwrap(), canonical);
    assert_ne!(alias, &canonical.to_string());
  }
  for cid in [
    Vec::new(),
    path.into_bytes(),
    trailing.into_bytes(),
    format!("ipfs://{valid}").into_bytes(),
    valid.to_uppercase().into_bytes(),
    v0.into_bytes(),
    vec![0xff],
    vec![b'b'],
  ] {
    new_test_ext().execute_with(|| {
      let bytes = (
        cid,
        invoice_treasury(),
        BOB,
        TACTICAL_GOVERNANCE_DOMAIN,
        1u128,
      )
        .encode();
      let hash = <Runtime as frame_system::Config>::Hashing::hash(&bytes);
      assert_ok!(Preimage::note_preimage(
        RuntimeOrigin::signed(ALICE),
        bytes.clone()
      ));
      assert_noop!(
        Governance::prepare_payload_admission_witness(
          RuntimeOrigin::signed(ALICE),
          TACTICAL_GOVERNANCE_DOMAIN,
          Kind::L2TreasurySpend,
          hash,
          bytes.try_into().unwrap()
        ),
        pallet_governance::Error::<Runtime>::ProposalPreimageInvalid
      );
      let before = polkadot_sdk::sp_io::storage::root(polkadot_sdk::sp_runtime::StateVersion::V1);
      assert!(matches!(
        RuntimeProposalPayloadExecutor::execute(
          TACTICAL_GOVERNANCE_DOMAIN,
          106,
          Kind::L2TreasurySpend,
          hash
        ),
        Err(Failure::InvalidPreimage)
      ));
      assert_eq!(
        polkadot_sdk::sp_io::storage::root(polkadot_sdk::sp_runtime::StateVersion::V1),
        before
      );
    });
  }
  new_test_ext().execute_with(|| {
    let bytes = (
      vec![b'b'; crate::configs::governance_config::MaxCidBytes::get() as usize + 1],
      invoice_treasury(),
      BOB,
      TACTICAL_GOVERNANCE_DOMAIN,
      1u128,
    )
      .encode();
    let hash = <Runtime as frame_system::Config>::Hashing::hash(&bytes);
    assert_ok!(Preimage::note_preimage(
      RuntimeOrigin::signed(ALICE),
      bytes.clone()
    ));
    assert_noop!(
      Governance::prepare_payload_admission_witness(
        RuntimeOrigin::signed(ALICE),
        TACTICAL_GOVERNANCE_DOMAIN,
        Kind::L2TreasurySpend,
        hash,
        bytes.try_into().unwrap()
      ),
      pallet_governance::Error::<Runtime>::ProposalPreimageOversized
    );
  });
}

#[test]
fn l2_treasury_spend_rejects_foreign_payload_treasury() {
  use pallet_governance::{ProposalExecutionFailureReason as Failure, ProposalPayloadKind as Kind};
  for source in [
    ALICE,
    Actors::sovereign_account_id_system(primitives::ecosystem::actor_ids::BLDR_ANCHOR_ACTORS_ID),
    Actors::sovereign_account_id_system(primitives::ecosystem::actor_ids::TREASURY_B_ACTORS_ID),
  ] {
    new_test_ext().execute_with(|| {
      let asset = 0x2000_0042;
      assert_ok!(Assets::force_create(
        RuntimeOrigin::root(),
        asset,
        MultiAddress::Id(ALICE),
        true,
        1
      ));
      for who in [&source, &invoice_treasury()] {
        assert_ok!(<Assets as FungiblesMutate<crate::AccountId>>::mint_into(
          asset, who, 300
        ));
      }
      let bytes = TacticalTreasuryInvoicePayload {
        invoice_cid: invoice_cid(),
        treasury_account: source.clone(),
        beneficiary: BOB,
        payout_asset: asset,
        base_amount: 100,
      }
      .encode();
      let hash = <Runtime as frame_system::Config>::Hashing::hash(&bytes);
      assert_ok!(Preimage::note_preimage(
        RuntimeOrigin::signed(ALICE),
        bytes.clone()
      ));
      assert_noop!(
        Governance::prepare_payload_admission_witness(
          RuntimeOrigin::signed(ALICE),
          TACTICAL_GOVERNANCE_DOMAIN,
          Kind::L2TreasurySpend,
          hash,
          bytes.clone().try_into().unwrap()
        ),
        pallet_governance::Error::<Runtime>::ProposalPreimageIncompatible
      );
      approve_invoice_preimage(bytes, 106, pallet_governance::ProposalVoteKind::Approve);
      let ledger = || {
        (
          Assets::balance(asset, &source),
          Assets::balance(asset, &invoice_treasury()),
          Assets::balance(asset, &BOB),
          Assets::total_issuance(asset),
          System::account(&actor_fee_sink_account()),
        )
      };
      let before = ledger();
      service_pending_enactment(TACTICAL_GOVERNANCE_DOMAIN, 106);
      assert_eq!(
        Governance::proposal_execution_detail(TACTICAL_GOVERNANCE_DOMAIN, 106),
        Some(pallet_governance::ProposalExecutionDetail::Failed(
          Failure::UnsupportedDomain
        ))
      );
      assert_eq!(ledger(), before);
    });
  }
}

fn treasury_control_contract(
  trigger: pallet_deos_actors::TriggerOf<Runtime>,
) -> pallet_deos_actors::ActorContractOf<Runtime> {
  pallet_deos_actors::ActorContract {
    trigger,
    cooldown_blocks: 0,
    window: None,
    steps: Default::default(),
    funding: pallet_deos_actors::FundingSourcePolicy::RuntimePolicy,
    close_when: None,
    on_unfunded: pallet_deos_actors::OnUnfunded::Close,
    parked_balance_activation: None,
    auto_close_at_cycle_nonce: None,
  }
}

#[test]
fn l2_treasury_spend_rechecks_live_treasury_authority() {
  use pallet_deos_actors::Mutability;
  use pallet_governance::{ProposalExecutionDetail as Detail, ProposalPayloadKind as Kind};
  for immutable in [false, true] {
    for stage in 0..3 {
      new_test_ext().execute_with(|| {
        let sovereign_id = primitives::ecosystem::actor_ids::BLDR_TREASURY_ACTORS_ID;
        let treasury = Actors::sovereign_account_id_system(sovereign_id);
        let actor_id = pallet_deos_actors::SovereignIndex::<Runtime>::get(&treasury).unwrap();
        let owner = Actors::actor_identity(actor_id).unwrap().owner;
        let asset = 0x2000_0042u32;
        assert_ok!(Assets::force_create(
          RuntimeOrigin::root(),
          asset,
          MultiAddress::Id(ALICE),
          true,
          1
        ));
        assert_ok!(<Assets as FungiblesMutate<crate::AccountId>>::mint_into(
          asset, &treasury, 300
        ));
        let bytes = TacticalTreasuryInvoicePayload {
          beneficiary: BOB,
          payout_asset: asset,
          base_amount: 100,
          invoice_cid: invoice_cid(),
          treasury_account: invoice_treasury(),
        }
        .encode();
        let hash = <Runtime as frame_system::Config>::Hashing::hash(&bytes);
        if stage == 2 {
          approve_capacity_invoice(
            asset,
            100,
            106,
            pallet_governance::ProposalVoteKind::Approve,
          );
        } else {
          assert_ok!(Preimage::note_preimage(
            RuntimeOrigin::signed(ALICE),
            bytes.clone()
          ));
        }
        if stage == 1 {
          prepare_payload_witness(
            ALICE,
            TACTICAL_GOVERNANCE_DOMAIN,
            Kind::L2TreasurySpend,
            hash,
          );
        }
        assert_ok!(Actors::close_actor(RuntimeOrigin::root(), actor_id));
        assert_eq!(
          Assets::balance(asset, &treasury),
          300,
          "close retains custody"
        );
        if immutable {
          assert_ok!(Actors::create_system_actor_at_sovereign_id(
            RuntimeOrigin::root(),
            sovereign_id,
            owner.clone(),
            Mutability::Immutable,
            Some(treasury_control_contract(
              pallet_deos_actors::Trigger::AtTime { after_ticks: 1000 }
            )),
          ));
        }
        let mut before = (
          Assets::balance(asset, &treasury),
          Assets::balance(asset, &BOB),
          Assets::total_issuance(asset),
          System::account(&actor_fee_sink_account()),
        );
        match stage {
          0 => {
            assert_noop!(
              Governance::prepare_payload_admission_witness(
                RuntimeOrigin::signed(ALICE),
                TACTICAL_GOVERNANCE_DOMAIN,
                Kind::L2TreasurySpend,
                hash,
                pallet_governance::ProposalPayloadBytesOf::<Runtime>::try_from(bytes).unwrap(),
              ),
              pallet_governance::Error::<Runtime>::ProposalPreimageIncompatible
            );
          }
          1 => {
            assert_noop!(
              Governance::submit_signed_proposal(
                RuntimeOrigin::signed(ALICE),
                TACTICAL_GOVERNANCE_DOMAIN,
                106,
                pallet_governance::ProposalCadenceMode::Ordinary,
                Kind::L2TreasurySpend,
                hash,
              ),
              pallet_governance::Error::<Runtime>::ProposalPreimageIncompatible
            );
            if !immutable {
              let fresh = Actors::next_actor_id();
              assert_ok!(Actors::create_system_actor_at_sovereign_id(
                RuntimeOrigin::root(),
                sovereign_id,
                owner,
                Mutability::Mutable,
                None,
              ));
              assert_ne!(fresh, actor_id);
              assert_eq!(
                Actors::actor_identity(fresh).unwrap().sovereign_account,
                treasury
              );
              before.3.data.free += crate::configs::governance_config::ProposalOpeningFee::get();
              assert_ok!(Governance::submit_signed_proposal(
                RuntimeOrigin::signed(ALICE),
                TACTICAL_GOVERNANCE_DOMAIN,
                106,
                pallet_governance::ProposalCadenceMode::Ordinary,
                Kind::L2TreasurySpend,
                hash,
              ));
            }
          }
          2 => {
            service_pending_enactment(TACTICAL_GOVERNANCE_DOMAIN, 106);
            assert_eq!(
              Governance::proposal_execution_detail(TACTICAL_GOVERNANCE_DOMAIN, 106),
              Some(Detail::Failed(
                pallet_governance::ProposalExecutionFailureReason::DispatchFailed
              )),
              "inactive treasury authority must not permit payout"
            );
          }
          _ => unreachable!(),
        }
        assert_eq!(
          (
            Assets::balance(asset, &treasury),
            Assets::balance(asset, &BOB),
            Assets::total_issuance(asset),
            System::account(&actor_fee_sink_account())
          ),
          before
        );
      });
    }
  }
}

#[test]
fn l2_treasury_spend_keeps_mutable_treasury_lifecycle_independent() {
  for active in [false, true] {
    new_test_ext().execute_with(|| {
      let treasury = Actors::sovereign_account_id_system(
        primitives::ecosystem::actor_ids::BLDR_TREASURY_ACTORS_ID,
      );
      let actor_id = pallet_deos_actors::SovereignIndex::<Runtime>::get(&treasury).unwrap();
      if active {
        assert_ok!(Actors::activate_actor(
          RuntimeOrigin::root(),
          actor_id,
          treasury_control_contract(pallet_deos_actors::Trigger::Manual)
        ));
      }
      let asset = 0x2000_0042u32;
      assert_ok!(Assets::force_create(
        RuntimeOrigin::root(),
        asset,
        MultiAddress::Id(ALICE),
        true,
        1
      ));
      assert_ok!(<Assets as FungiblesMutate<crate::AccountId>>::mint_into(
        asset, &treasury, 300
      ));
      approve_capacity_invoice(
        asset,
        100,
        106,
        pallet_governance::ProposalVoteKind::Approve,
      );
      let lifecycle = || {
        (
          Actors::actor_identity(actor_id),
          Actors::actor_contract(actor_id),
          Actors::actor_run_state(actor_id),
          Actors::actor_processes(actor_id),
        )
      };
      let before = lifecycle();
      let sink = System::account(&actor_fee_sink_account());
      service_pending_enactment(TACTICAL_GOVERNANCE_DOMAIN, 106);
      assert!(matches!(
        Governance::proposal_execution_detail(TACTICAL_GOVERNANCE_DOMAIN, 106),
        Some(pallet_governance::ProposalExecutionDetail::Succeeded(_))
      ));
      assert_eq!(
        (
          Assets::balance(asset, &treasury),
          Assets::balance(asset, &BOB),
          Assets::total_issuance(asset)
        ),
        (200, 100, 300)
      );
      assert_eq!(lifecycle(), before);
      assert_eq!(System::account(&actor_fee_sink_account()), sink);
    });
  }
}

#[test]
fn l2_treasury_spend_rejects_source_dust_roundup() {
  new_test_ext().execute_with(|| {
    let treasury = Actors::sovereign_account_id_system(
      primitives::ecosystem::actor_ids::BLDR_TREASURY_ACTORS_ID,
    );
    let asset = 0x2000_0042u32;
    assert_ok!(Assets::force_create(
      RuntimeOrigin::root(),
      asset,
      MultiAddress::Id(ALICE),
      true,
      10
    ));
    assert_ok!(<Assets as FungiblesMutate<crate::AccountId>>::mint_into(
      asset, &treasury, 105
    ));
    approve_capacity_invoice(
      asset,
      100,
      106,
      pallet_governance::ProposalVoteKind::Approve,
    );
    let ledger = || {
      (
        Assets::balance(asset, &treasury),
        Assets::balance(asset, &BOB),
        Assets::total_issuance(asset),
        System::account(&actor_fee_sink_account()),
      )
    };
    let before = ledger();
    service_pending_enactment(TACTICAL_GOVERNANCE_DOMAIN, 106);
    assert!(
      matches!(
        Governance::proposal_execution_detail(TACTICAL_GOVERNANCE_DOMAIN, 106),
        Some(pallet_governance::ProposalExecutionDetail::Failed(
          pallet_governance::ProposalExecutionFailureReason::DispatchFailed
        ))
      ),
      "a 100-unit invoice must not transfer the extra5 units of source dust"
    );
    assert_eq!(ledger(), before);
  });
}

#[test]
fn l2_treasury_spend_base_floor_enforces_scalar_minimums() {
  use pallet_governance::ProposalVoteKind::{Amplify, Approve, Reduce};
  for (vote, base, capacity, actual) in [
    (Amplify, 100, 99, None),
    (Amplify, 100, 100, Some(100)),
    (Amplify, 100, 199, Some(199)),
    (Amplify, 100, 250, Some(200)),
    (Approve, 100, 99, None),
    (Approve, 100, 100, Some(100)),
    (Approve, 100, 150, Some(100)),
    (Reduce, 100, 49, None),
    (Reduce, 100, 50, Some(50)),
    (Reduce, 101, 200, Some(50)),
    (Amplify, u128::MAX, 250, None),
  ] {
    new_test_ext().execute_with(|| {
      let treasury = Actors::sovereign_account_id_system(
        primitives::ecosystem::actor_ids::BLDR_TREASURY_ACTORS_ID,
      );
      let asset = 0x2000_0042u32;
      assert_ok!(Assets::force_create(
        RuntimeOrigin::root(),
        asset,
        MultiAddress::Id(ALICE),
        true,
        1
      ));
      assert_ok!(<Assets as FungiblesMutate<crate::AccountId>>::mint_into(
        asset, &treasury, capacity
      ));
      approve_capacity_invoice(asset, base, 106, vote);
      let sink = System::account(&actor_fee_sink_account());
      service_pending_enactment(TACTICAL_GOVERNANCE_DOMAIN, 106);
      assert_eq!(Assets::balance(asset, &BOB), actual.unwrap_or(0));
      assert_eq!(
        Assets::balance(asset, &treasury),
        capacity - actual.unwrap_or(0)
      );
      assert_eq!(Assets::total_issuance(asset), capacity);
      assert_eq!(System::account(&actor_fee_sink_account()), sink);
      match actual {
        Some(amount) => {
          let (scalar, target_amount) = match vote {
            Amplify => (
              pallet_governance::ProposalTreasurySpendScalar::Amplify,
              base * 2,
            ),
            Approve => (
              pallet_governance::ProposalTreasurySpendScalar::Approve,
              base,
            ),
            Reduce => (
              pallet_governance::ProposalTreasurySpendScalar::Reduce,
              base / 2,
            ),
            _ => unreachable!(),
          };
          assert_eq!(
            Governance::proposal_execution_detail(TACTICAL_GOVERNANCE_DOMAIN, 106),
            Some(pallet_governance::ProposalExecutionDetail::Succeeded(
              pallet_governance::ProposalExecutionSuccessDetail::TreasurySpendExecuted {
                invoice_cid: invoice_cid(),
                treasury_account: treasury.clone(),
                beneficiary: BOB,
                payout_asset: asset,
                base_amount: base,
                scalar,
                target_amount,
                actual_amount: amount,
                capacity_limited: amount < target_amount,
                settlement_kind:
                  pallet_governance::ProposalTreasurySpendSettlementKind::InvoiceScalarTransfer,
              }
            ))
          );
        }
        None => {
          let reason = if vote == Amplify && base.checked_mul(2).is_none() {
            pallet_governance::ProposalExecutionFailureReason::DispatchFailed
          } else {
            pallet_governance::ProposalExecutionFailureReason::InsufficientTreasuryCapacity
          };
          assert_eq!(
            Governance::proposal_execution_detail(TACTICAL_GOVERNANCE_DOMAIN, 106),
            Some(pallet_governance::ProposalExecutionDetail::Failed(reason))
          );
          assert!(System::events().iter().any(|record| matches!(record.event,
            RuntimeEvent::Governance(pallet_governance::Event::ProposalExecutionFailed {
              reason: observed, ..
            }) if observed == reason)));
        }
      }
    });
  }
}

#[test]
fn l2_treasury_spend_competing_invoices_use_enactment_capacity() {
  new_test_ext().execute_with(|| {
    let treasury = Actors::sovereign_account_id_system(primitives::ecosystem::actor_ids::BLDR_TREASURY_ACTORS_ID);
    let asset = 0x2000_0042u32;
    assert_ok!(Assets::force_create(RuntimeOrigin::root(), asset, MultiAddress::Id(ALICE), true, 1));
    assert_ok!(<Assets as FungiblesMutate<crate::AccountId>>::mint_into(asset, &treasury, 300));
    let payload = TacticalTreasuryInvoicePayload {
      beneficiary: BOB, payout_asset: asset, base_amount: 100,
      invoice_cid: invoice_cid(),
    treasury_account: invoice_treasury(),
    }.encode();
    let hash = <Runtime as frame_system::Config>::Hashing::hash(&payload);
    assert_ok!(Preimage::note_preimage(RuntimeOrigin::signed(ALICE), payload));
    let votes = [(106, pallet_governance::ProposalVoteKind::Amplify),
      (107, pallet_governance::ProposalVoteKind::Amplify),
      (108, pallet_governance::ProposalVoteKind::Approve)];
    for (item, _) in votes {
      assert_ok!(Governance::submit_proposal(RuntimeOrigin::root(), TACTICAL_GOVERNANCE_DOMAIN, item, ALICE,
        pallet_governance::ProposalCadenceMode::Ordinary, pallet_governance::ProposalPayloadKind::L2TreasurySpend, hash));
    }
    advance_to_primary_open();
    for (item, vote) in votes {
      assert_ok!(Governance::cast_vote(RuntimeOrigin::signed(ALICE), TACTICAL_GOVERNANCE_DOMAIN, item, vote));
      assert_ok!(Governance::resolve_proposal(RuntimeOrigin::root(), TACTICAL_GOVERNANCE_DOMAIN, item,
        polkadot_sdk::frame_support::BoundedVec::try_from(vec![ALICE]).unwrap()));
    }
    assert_eq!(Assets::balance(asset, &treasury), 300, "approval creates no balance reservation");
    let sink = System::account(&actor_fee_sink_account());
    service_pending_enactment(TACTICAL_GOVERNANCE_DOMAIN, 106);
    for (item, amount) in [(106, 200), (107, 100)] {
      assert!(matches!(Governance::proposal_execution_detail(TACTICAL_GOVERNANCE_DOMAIN, item),
        Some(pallet_governance::ProposalExecutionDetail::Succeeded(
          pallet_governance::ProposalExecutionSuccessDetail::TreasurySpendExecuted { actual_amount, .. }
        )) if actual_amount == amount));
    }
    assert_eq!(Governance::proposal_execution_detail(TACTICAL_GOVERNANCE_DOMAIN, 108),
      Some(pallet_governance::ProposalExecutionDetail::Failed(
        pallet_governance::ProposalExecutionFailureReason::InsufficientTreasuryCapacity)));
    assert_eq!(Assets::balance(asset, &BOB), 300);
    assert_eq!(Assets::balance(asset, &treasury), 0);
    assert_eq!(Assets::total_issuance(asset), 300);
    assert_eq!(System::account(&actor_fee_sink_account()), sink);
  });
}

#[test]
fn l2_treasury_spend_capacity_and_transfer_refusals_preserve_payout_ledger() {
  for source_frozen in [true, false] {
    new_test_ext().execute_with(|| {
      let treasury = Actors::sovereign_account_id_system(
        primitives::ecosystem::actor_ids::BLDR_TREASURY_ACTORS_ID,
      );
      let asset = 0x2000_0042u32;
      assert_ok!(Assets::force_create(
        RuntimeOrigin::root(),
        asset,
        MultiAddress::Id(ALICE),
        source_frozen,
        1
      ));
      assert_ok!(<Assets as FungiblesMutate<crate::AccountId>>::mint_into(
        asset, &treasury, 150
      ));
      approve_capacity_invoice(
        asset,
        100,
        106,
        pallet_governance::ProposalVoteKind::Amplify,
      );
      if source_frozen {
        assert_ok!(Assets::freeze(
          RuntimeOrigin::signed(ALICE),
          asset,
          MultiAddress::Id(treasury.clone())
        ));
      } else {
        // Ordinary Root ledger mutation removes the non-sufficient receiver's provider.
        assert_ok!(Balances::force_set_balance(
          RuntimeOrigin::root(),
          MultiAddress::Id(BOB),
          0
        ));
        assert_eq!(System::account(&BOB).providers, 0);
        assert_eq!(
          <Assets as FungiblesInspect<crate::AccountId>>::reducible_balance(
            asset,
            &treasury,
            Preservation::Expendable,
            polkadot_sdk::frame_support::traits::tokens::Fortitude::Polite
          ),
          150
        );
      }
      let ledger = || {
        (
          Assets::balance(asset, &treasury),
          Assets::balance(asset, &BOB),
          Assets::total_issuance(asset),
          System::account(&actor_fee_sink_account()),
        )
      };
      let before = ledger();
      service_pending_enactment(TACTICAL_GOVERNANCE_DOMAIN, 106);
      assert_eq!(
        Governance::proposal_execution_detail(TACTICAL_GOVERNANCE_DOMAIN, 106),
        Some(pallet_governance::ProposalExecutionDetail::Failed(
          if source_frozen {
            pallet_governance::ProposalExecutionFailureReason::InsufficientTreasuryCapacity
          } else {
            pallet_governance::ProposalExecutionFailureReason::DispatchFailed
          }
        ))
      );
      assert_eq!(
        ledger(),
        before,
        "refusal transfers nothing and preserves issuance/Fee Sink"
      );
    });
  }
}

#[test]
fn l2_treasury_spend_transfers_bldr_from_bldr_treasury_account() {
  new_test_ext().execute_with(|| {
    let treasury_account = Actors::sovereign_account_id_system(
      primitives::ecosystem::actor_ids::BLDR_TREASURY_ACTORS_ID,
    );
    if !<Assets as FungiblesInspect<_>>::asset_exists(TACTICAL_GOVERNANCE_DOMAIN) {
      assert_ok!(Assets::force_create(
        RuntimeOrigin::root(),
        TACTICAL_GOVERNANCE_DOMAIN,
        MultiAddress::Id(ALICE),
        true,
        1,
      ));
    }
    let spend_amount = 25 * crate::EXISTENTIAL_DEPOSIT;
    assert_ok!(
      <crate::Assets as FungiblesMutate<crate::AccountId>>::mint_into(
        TACTICAL_GOVERNANCE_DOMAIN,
        &treasury_account,
        spend_amount.saturating_mul(2),
      )
    );
    let payload = TacticalTreasuryInvoicePayload {
      beneficiary: BOB,
      payout_asset: TACTICAL_GOVERNANCE_DOMAIN,
      base_amount: spend_amount,
      invoice_cid: invoice_cid(),
      treasury_account: invoice_treasury(),
    };
    let encoded_payload = payload.encode();
    let payload_hash = <Runtime as frame_system::Config>::Hashing::hash(&encoded_payload);
    assert_ok!(Preimage::note_preimage(
      RuntimeOrigin::signed(ALICE),
      encoded_payload,
    ));
    let bob_before = Assets::balance(TACTICAL_GOVERNANCE_DOMAIN, &BOB);
    assert_ok!(Governance::submit_proposal(
      RuntimeOrigin::root(),
      TACTICAL_GOVERNANCE_DOMAIN,
      103,
      ALICE,
      pallet_governance::ProposalCadenceMode::Ordinary,
      pallet_governance::ProposalPayloadKind::L2TreasurySpend,
      payload_hash,
    ));
    let approved_epoch = advance_to_primary_open();
    let executed_epoch = ordinary_enactment_epoch(approved_epoch);
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(ALICE),
      TACTICAL_GOVERNANCE_DOMAIN,
      103,
      pallet_governance::ProposalVoteKind::Approve,
    ));
    assert_ok!(Governance::resolve_proposal(
      RuntimeOrigin::root(),
      TACTICAL_GOVERNANCE_DOMAIN,
      103,
      polkadot_sdk::frame_support::BoundedVec::try_from(vec![ALICE])
        .expect("proposal winners must fit runtime bound"),
    ));
    let fee_sink = actor_fee_sink_account();
    assert_ne!(treasury_account, fee_sink);
    let fee_sink_before = System::account(&fee_sink);
    assert!(fee_sink_before.data.free >= crate::EXISTENTIAL_DEPOSIT);
    service_pending_enactment(TACTICAL_GOVERNANCE_DOMAIN, 103);
    assert_eq!(System::account(&fee_sink), fee_sink_before);
    assert_eq!(
      Governance::finalized_proposal_outcome(TACTICAL_GOVERNANCE_DOMAIN, 103),
      Some(approved_outcome(
        approved_epoch,
        1,
        pallet_governance::ProposalEnactmentOutcome::Enacted {
          epoch: executed_epoch
        },
      ))
    );
    assert_eq!(
      Assets::balance(TACTICAL_GOVERNANCE_DOMAIN, &BOB),
      bob_before.saturating_add(spend_amount)
    );
    assert_eq!(
      Governance::proposal_execution_detail(TACTICAL_GOVERNANCE_DOMAIN, 103),
      Some(pallet_governance::ProposalExecutionDetail::Succeeded(
        pallet_governance::ProposalExecutionSuccessDetail::TreasurySpendExecuted {
          invoice_cid: invoice_cid(),
          treasury_account: treasury_account.clone(),
          beneficiary: BOB,
          payout_asset: TACTICAL_GOVERNANCE_DOMAIN,
          base_amount: spend_amount,
          scalar: pallet_governance::ProposalTreasurySpendScalar::Approve,
          target_amount: spend_amount,
          capacity_limited: false,
          actual_amount: spend_amount,
          settlement_kind:
            pallet_governance::ProposalTreasurySpendSettlementKind::InvoiceScalarTransfer,
        },
      ))
    );
    assert_eq!(
      Governance::retained_proposal_winning_primary_option(TACTICAL_GOVERNANCE_DOMAIN, 103,),
      Some(pallet_governance::ProposalPrimaryTrackOption::Approve)
    );
    assert!(System::events().iter().any(|record| {
      record.event
        == RuntimeEvent::Governance(pallet_governance::Event::ProposalTreasurySpendExecuted {
          domain: TACTICAL_GOVERNANCE_DOMAIN,
          item_id: 103,
          approved_epoch,
          executed_epoch,
          invoice_cid: invoice_cid(),
          treasury_account: treasury_account.clone(),
          beneficiary: BOB,
          payout_asset: TACTICAL_GOVERNANCE_DOMAIN,
          base_amount: spend_amount,
          scalar: pallet_governance::ProposalTreasurySpendScalar::Approve,
          target_amount: spend_amount,
          capacity_limited: false,
          actual_amount: spend_amount,
          settlement_kind:
            pallet_governance::ProposalTreasurySpendSettlementKind::InvoiceScalarTransfer,
        })
    }));
  });
}

#[test]
fn l2_treasury_spend_transfers_non_bldr_asset_from_same_treasury_account() {
  new_test_ext().execute_with(|| {
    let treasury_account = Actors::sovereign_account_id_system(
      primitives::ecosystem::actor_ids::BLDR_TREASURY_ACTORS_ID,
    );
    let foreign_asset = 0x2000_0001u32;
    assert_ok!(Assets::force_create(
      RuntimeOrigin::root(),
      foreign_asset,
      MultiAddress::Id(ALICE),
      true,
      1,
    ));
    assert_ok!(
      <crate::Assets as FungiblesMutate<crate::AccountId>>::mint_into(
        foreign_asset,
        &treasury_account,
        100 * crate::EXISTENTIAL_DEPOSIT,
      )
    );
    let payload = TacticalTreasuryInvoicePayload {
      beneficiary: BOB,
      payout_asset: foreign_asset,
      base_amount: 10 * crate::EXISTENTIAL_DEPOSIT,
      invoice_cid: invoice_cid(),
      treasury_account: invoice_treasury(),
    };
    let encoded_payload = payload.encode();
    let payload_hash = <Runtime as frame_system::Config>::Hashing::hash(&encoded_payload);
    assert_ok!(Preimage::note_preimage(
      RuntimeOrigin::signed(ALICE),
      encoded_payload,
    ));
    let bob_before = Assets::balance(foreign_asset, &BOB);
    assert_ok!(Governance::submit_proposal(
      RuntimeOrigin::root(),
      TACTICAL_GOVERNANCE_DOMAIN,
      104,
      ALICE,
      pallet_governance::ProposalCadenceMode::Ordinary,
      pallet_governance::ProposalPayloadKind::L2TreasurySpend,
      payload_hash,
    ));
    let approved_epoch = advance_to_primary_open();
    let executed_epoch = ordinary_enactment_epoch(approved_epoch);
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(ALICE),
      TACTICAL_GOVERNANCE_DOMAIN,
      104,
      pallet_governance::ProposalVoteKind::Approve,
    ));
    assert_ok!(Governance::resolve_proposal(
      RuntimeOrigin::root(),
      TACTICAL_GOVERNANCE_DOMAIN,
      104,
      polkadot_sdk::frame_support::BoundedVec::try_from(vec![ALICE])
        .expect("proposal winners must fit runtime bound"),
    ));
    let fee_sink = actor_fee_sink_account();
    assert_ne!(treasury_account, fee_sink);
    let fee_sink_before = System::account(&fee_sink);
    assert!(fee_sink_before.data.free >= crate::EXISTENTIAL_DEPOSIT);
    service_pending_enactment(TACTICAL_GOVERNANCE_DOMAIN, 104);
    assert_eq!(System::account(&fee_sink), fee_sink_before);
    assert_eq!(
      Governance::finalized_proposal_outcome(TACTICAL_GOVERNANCE_DOMAIN, 104),
      Some(approved_outcome(
        approved_epoch,
        1,
        pallet_governance::ProposalEnactmentOutcome::Enacted {
          epoch: executed_epoch
        },
      ))
    );
    assert_eq!(
      Assets::balance(foreign_asset, &BOB),
      bob_before.saturating_add(10 * crate::EXISTENTIAL_DEPOSIT)
    );
    assert!(System::events().iter().any(|record| {
      record.event
        == RuntimeEvent::Governance(pallet_governance::Event::ProposalTreasurySpendExecuted {
          domain: TACTICAL_GOVERNANCE_DOMAIN,
          item_id: 104,
          approved_epoch,
          executed_epoch,
          invoice_cid: invoice_cid(),
          treasury_account: treasury_account.clone(),
          beneficiary: BOB,
          payout_asset: foreign_asset,
          base_amount: 10 * crate::EXISTENTIAL_DEPOSIT,
          scalar: pallet_governance::ProposalTreasurySpendScalar::Approve,
          target_amount: 10 * crate::EXISTENTIAL_DEPOSIT,
          capacity_limited: false,
          actual_amount: 10 * crate::EXISTENTIAL_DEPOSIT,
          settlement_kind:
            pallet_governance::ProposalTreasurySpendSettlementKind::InvoiceScalarTransfer,
        })
    }));
  });
}

#[test]
fn l2_treasury_spend_fails_without_winning_primary_option_reason() {
  new_test_ext().execute_with(|| {
    let treasury_account = Actors::sovereign_account_id_system(
      primitives::ecosystem::actor_ids::BLDR_TREASURY_ACTORS_ID,
    );
    if !<Assets as FungiblesInspect<_>>::asset_exists(TACTICAL_GOVERNANCE_DOMAIN) {
      assert_ok!(Assets::force_create(
        RuntimeOrigin::root(),
        TACTICAL_GOVERNANCE_DOMAIN,
        MultiAddress::Id(ALICE),
        true,
        1,
      ));
    }
    let spend_amount = 25 * crate::EXISTENTIAL_DEPOSIT;
    assert_ok!(
      <crate::Assets as FungiblesMutate<crate::AccountId>>::mint_into(
        TACTICAL_GOVERNANCE_DOMAIN,
        &treasury_account,
        spend_amount.saturating_mul(2),
      )
    );
    let payload = TacticalTreasuryInvoicePayload {
      beneficiary: BOB,
      payout_asset: TACTICAL_GOVERNANCE_DOMAIN,
      base_amount: spend_amount,
      invoice_cid: invoice_cid(),
      treasury_account: invoice_treasury(),
    };
    let encoded_payload = payload.encode();
    let payload_hash = <Runtime as frame_system::Config>::Hashing::hash(&encoded_payload);
    assert_ok!(Preimage::note_preimage(
      RuntimeOrigin::signed(ALICE),
      encoded_payload,
    ));
    assert_ok!(Governance::submit_proposal(
      RuntimeOrigin::root(),
      TACTICAL_GOVERNANCE_DOMAIN,
      108,
      ALICE,
      pallet_governance::ProposalCadenceMode::Ordinary,
      pallet_governance::ProposalPayloadKind::L2TreasurySpend,
      payload_hash,
    ));
    assert_ok!(Governance::resolve_proposal(
      RuntimeOrigin::root(),
      TACTICAL_GOVERNANCE_DOMAIN,
      108,
      polkadot_sdk::frame_support::BoundedVec::try_from(vec![ALICE])
        .expect("proposal winners must fit runtime bound"),
    ));
    service_pending_enactment(TACTICAL_GOVERNANCE_DOMAIN, 108);
    assert_eq!(
      Governance::finalized_proposal_outcome(TACTICAL_GOVERNANCE_DOMAIN, 108),
      Some(approved_outcome(
        1,
        1,
        pallet_governance::ProposalEnactmentOutcome::ExecutionFailed {
          epoch: ordinary_enactment_epoch(1),
        },
      ))
    );
    assert_eq!(
      Governance::proposal_execution_detail(TACTICAL_GOVERNANCE_DOMAIN, 108),
      Some(pallet_governance::ProposalExecutionDetail::Failed(
        pallet_governance::ProposalExecutionFailureReason::MissingWinningPrimaryOption,
      ))
    );
  });
}

#[test]
fn l1_root_action_fails_with_missing_preimage_reason() {
  new_test_ext().execute_with(|| {
    let failed_epoch = ordinary_enactment_epoch(1);
    let payload_hash = crate::Hash::repeat_byte(29);
    submit_root_action_proposal(108, payload_hash);
    resolve_root_action_proposal(108);
    assert_eq!(
      Governance::finalized_proposal_outcome(PROTOCOL_GOVERNANCE_DOMAIN, 108),
      Some(approved_outcome(
        1,
        1,
        pallet_governance::ProposalEnactmentOutcome::ExecutionFailed {
          epoch: failed_epoch
        },
      ))
    );
    assert_eq!(
      Governance::proposal_execution_detail(PROTOCOL_GOVERNANCE_DOMAIN, 108),
      Some(pallet_governance::ProposalExecutionDetail::Failed(
        pallet_governance::ProposalExecutionFailureReason::MissingPreimage,
      ))
    );
    assert!(System::events().iter().any(|record| {
      record.event
        == RuntimeEvent::Governance(pallet_governance::Event::ProposalExecutionFailed {
          domain: PROTOCOL_GOVERNANCE_DOMAIN,
          item_id: 108,
          approved_epoch: 1,
          failed_epoch,
          authority: pallet_governance::ProposalExecutionAuthority::Root,
          payload_kind: pallet_governance::ProposalPayloadKind::L1RootAction,
          reason: pallet_governance::ProposalExecutionFailureReason::MissingPreimage,
        })
    }));
  });
}

#[test]
fn l1_root_action_rejects_invalid_upgrade_payload_bytes() {
  new_test_ext().execute_with(|| {
    let failed_epoch = ordinary_enactment_epoch(1);
    let encoded_payload = vec![1u8, 2, 3, 4];
    let payload_hash = <Runtime as frame_system::Config>::Hashing::hash(&encoded_payload);
    assert_ok!(Preimage::note_preimage(
      RuntimeOrigin::signed(ALICE),
      encoded_payload,
    ));
    submit_root_action_proposal(101, payload_hash);
    resolve_root_action_proposal(101);
    assert_eq!(
      Governance::finalized_proposal_outcome(PROTOCOL_GOVERNANCE_DOMAIN, 101),
      Some(approved_outcome(
        1,
        1,
        pallet_governance::ProposalEnactmentOutcome::ExecutionFailed {
          epoch: failed_epoch
        },
      ))
    );
    assert!(System::events().iter().any(|record| {
      record.event
        == RuntimeEvent::Governance(pallet_governance::Event::ProposalExecutionFailed {
          domain: PROTOCOL_GOVERNANCE_DOMAIN,
          item_id: 101,
          approved_epoch: 1,
          failed_epoch,
          authority: pallet_governance::ProposalExecutionAuthority::Root,
          payload_kind: pallet_governance::ProposalPayloadKind::L1RootAction,
          reason: pallet_governance::ProposalExecutionFailureReason::InvalidPreimage,
        })
    }));
  });
}

#[test]
fn runtime_executor_reaches_domain_and_call_failures_from_valid_preimages() {
  new_test_ext().execute_with(|| {
    let upgrade_payload = StrategicRuntimeUpgradePayload {
      code_hash: crate::Hash::repeat_byte(42),
    }
    .encode();
    let upgrade_hash = <Runtime as frame_system::Config>::Hashing::hash(&upgrade_payload);
    assert_ok!(Preimage::note_preimage(
      RuntimeOrigin::signed(ALICE),
      upgrade_payload,
    ));
    assert_eq!(
      RuntimeProposalPayloadExecutor::execute(
        TACTICAL_GOVERNANCE_DOMAIN,
        200,
        pallet_governance::ProposalPayloadKind::L1RootAction,
        upgrade_hash,
      )
      .err(),
      Some(pallet_governance::ProposalExecutionFailureReason::UnsupportedDomain)
    );

    let unsupported_call = RuntimeCall::System(frame_system::Call::remark {
      remark: vec![1, 2, 3],
    })
    .encode();
    let call_hash = <Runtime as frame_system::Config>::Hashing::hash(&unsupported_call);
    assert_ok!(Preimage::note_preimage(
      RuntimeOrigin::signed(ALICE),
      unsupported_call,
    ));
    assert_eq!(
      RuntimeProposalPayloadExecutor::execute(
        PROTOCOL_GOVERNANCE_DOMAIN,
        201,
        pallet_governance::ProposalPayloadKind::L2ParameterChange,
        call_hash,
      )
      .err(),
      Some(pallet_governance::ProposalExecutionFailureReason::UnsupportedCall)
    );
    assert_eq!(
      RuntimeProposalPayloadExecutor::execute(
        PROTOCOL_GOVERNANCE_DOMAIN,
        202,
        pallet_governance::ProposalPayloadKind::Intent,
        call_hash,
      )
      .err(),
      Some(pallet_governance::ProposalExecutionFailureReason::UnsupportedCall),
      "direct adapter invocation of an advisory payload fails closed without panic"
    );
  });
}

#[test]
fn ordinary_governance_timing_matches_public_cadence_on_current_line() {
  new_test_ext().execute_with(|| {
    submit_root_action_proposal(110, crate::Hash::repeat_byte(12));
    assert_eq!(
      Governance::proposal_timing(PROTOCOL_GOVERNANCE_DOMAIN, 110),
      Some(pallet_governance::ProposalTiming {
        submitted_epoch: 1,
        protection_open_epoch: 1,
        protection_close_epoch: 1 + 7 * 24 * crate::HOURS,
        ordinary_primary_open_epoch: 1 + 3 * 24 * crate::HOURS,
        ordinary_primary_close_epoch: 1 + 10 * 24 * crate::HOURS,
        urgent_primary_open_epoch: None,
        urgent_primary_close_epoch: None,
        effective_primary_open_epoch: 1 + 3 * 24 * crate::HOURS,
        effective_primary_close_epoch: 1 + 10 * 24 * crate::HOURS,
        pending_enactment_epoch: None,
      })
    );
  });
}

#[test]
fn urgent_policy_is_runtime_upgrade_only_on_current_launch_line() {
  new_test_ext().execute_with(|| {
    submit_root_action_proposal(107, crate::Hash::repeat_byte(9));
    assert_eq!(
      Governance::proposal_primary_track_family(PROTOCOL_GOVERNANCE_DOMAIN, 107),
      Some(pallet_governance::ProposalPrimaryTrackFamily::Binary)
    );
    assert_eq!(
      Governance::proposal_urgent_eligibility(PROTOCOL_GOVERNANCE_DOMAIN, 107),
      Some(true)
    );
    assert_ok!(Governance::submit_proposal(
      RuntimeOrigin::root(),
      TACTICAL_GOVERNANCE_DOMAIN,
      108,
      ALICE,
      pallet_governance::ProposalCadenceMode::Ordinary,
      pallet_governance::ProposalPayloadKind::L2TreasurySpend,
      crate::Hash::repeat_byte(10),
    ));
    assert_eq!(
      Governance::proposal_primary_track_family(TACTICAL_GOVERNANCE_DOMAIN, 108),
      Some(pallet_governance::ProposalPrimaryTrackFamily::Invoice)
    );
    assert_eq!(
      Governance::proposal_urgent_eligibility(TACTICAL_GOVERNANCE_DOMAIN, 108),
      Some(false)
    );
  });
}

#[test]
fn fresh_genesis_preimage_tickets_preserve_fee_sink() {
  use polkadot_sdk::frame_support::{
    storage::storage_prefix,
    traits::{QueryPreimage, StorePreimage, fungible::InspectHold},
  };
  use polkadot_sdk::pallet_preimage::{RequestStatus, RequestStatusFor};
  use polkadot_sdk::sp_io::{TestExternalities, storage};
  use polkadot_sdk::sp_keyring::Sr25519Keyring;

  let payer = Sr25519Keyring::Alice.to_account_id();
  let other = Sr25519Keyring::Bob.to_account_id();
  let sink = actor_fee_sink_account();
  let reason =
    crate::RuntimeHoldReason::Preimage(polkadot_sdk::pallet_preimage::HoldReason::Preimage);
  let legacy_prefix = storage_prefix(b"Preimage", b"StatusFor");
  let bytes = vec![0xa5; 32];
  let hash = <Runtime as frame_system::Config>::Hashing::hash(&bytes);
  let deposit = crate::configs::preimage_config::PreimageBaseDeposit::get()
    + crate::configs::preimage_config::PreimageByteDeposit::get() * bytes.len() as u128;
  assert_ne!(payer, sink);
  assert_ne!(other, sink);
  for preset in crate::genesis_config_presets::preset_names() {
    let genesis = super::production_block_replay::preset_genesis_storage(&[], &preset);
    TestExternalities::new(genesis).execute_with(|| {
      let sink_before = System::account(&sink);
      let issuance_before = Balances::total_issuance();
      let payer_before = Balances::free_balance(&payer);
      let preserved = || {
        // Inspect raw keys so malformed legacy entries cannot look like an empty map.
        assert!(storage::get(&legacy_prefix).is_none());
        assert!(
          storage::next_key(&legacy_prefix).is_none_or(|key| !key.starts_with(&legacy_prefix))
        );
        assert_eq!(System::account(&sink), sink_before);
        assert_eq!(Balances::balance_on_hold(&reason, &sink), 0);
        assert_eq!(Balances::total_issuance(), issuance_before);
      };
      preserved();
      assert!(RequestStatusFor::<Runtime>::get(hash).is_none());
      assert_ok!(Preimage::note_preimage(
        RuntimeOrigin::signed(payer.clone()),
        bytes.clone(),
      ));
      let ticket = RequestStatusFor::<Runtime>::get(hash).unwrap();
      assert!(matches!(
        &ticket,
        RequestStatus::Unrequested { ticket: (owner, _), len }
          if owner == &payer && *len == bytes.len() as u32
      ));
      assert_eq!(Balances::free_balance(&payer), payer_before - deposit);
      assert_eq!(Balances::balance_on_hold(&reason, &payer), deposit);
      preserved();
      assert_noop!(
        Preimage::note_preimage(RuntimeOrigin::signed(other.clone()), bytes.clone()),
        polkadot_sdk::pallet_preimage::Error::<Runtime>::AlreadyNoted
      );
      assert_ok!(Preimage::ensure_updated(
        RuntimeOrigin::signed(other.clone()),
        vec![hash],
      ));
      assert_eq!(RequestStatusFor::<Runtime>::get(hash), Some(ticket));
      assert_eq!(
        <Preimage as QueryPreimage>::len(&hash),
        Some(bytes.len() as u32)
      );
      assert_eq!(
        <Preimage as QueryPreimage>::fetch(&hash, None)
          .unwrap()
          .as_ref(),
        bytes.as_slice()
      );
      assert!(!<Preimage as QueryPreimage>::is_requested(&hash));
      preserved();
      <Preimage as QueryPreimage>::request(&hash);
      <Preimage as QueryPreimage>::request(&hash);
      assert!(matches!(
        RequestStatusFor::<Runtime>::get(hash),
        Some(RequestStatus::Requested { maybe_ticket: Some((owner, _)), count: 2, .. })
          if owner == payer
      ));
      assert_eq!(Balances::balance_on_hold(&reason, &payer), deposit);
      preserved();
      assert_ok!(Preimage::unrequest_preimage(RuntimeOrigin::root(), hash));
      <Preimage as QueryPreimage>::unrequest(&hash);
      assert_noop!(
        Preimage::unnote_preimage(RuntimeOrigin::signed(other.clone()), hash),
        polkadot_sdk::pallet_preimage::Error::<Runtime>::NotAuthorized
      );
      assert_ok!(Preimage::unnote_preimage(
        RuntimeOrigin::signed(payer.clone()),
        hash
      ));
      assert_eq!(Balances::free_balance(&payer), payer_before);
      assert_eq!(Balances::balance_on_hold(&reason, &payer), 0);
      assert!(RequestStatusFor::<Runtime>::get(hash).is_none());
      preserved();
      let system_hash = <Preimage as StorePreimage>::note(bytes.clone().into()).unwrap();
      assert_eq!(system_hash, hash);
      assert!(matches!(
        RequestStatusFor::<Runtime>::get(hash),
        Some(RequestStatus::Requested {
          maybe_ticket: None,
          count: 1,
          ..
        })
      ));
      <Preimage as StorePreimage>::unnote(&hash);
      assert_eq!(Balances::free_balance(&payer), payer_before);
      assert!(RequestStatusFor::<Runtime>::get(hash).is_none());
      preserved();
    });
  }
}

#[test]
fn submission_authority_opening_fee_and_preimage_cost_status_are_explicit_on_current_launch_line() {
  new_test_ext().execute_with(|| {
    let noted_payload = vec![1u8, 2, 3, 4, 5];
    let noted_payload_hash = <Runtime as frame_system::Config>::Hashing::hash(&noted_payload);
    let requested_payload_hash = <Runtime as frame_system::Config>::Hashing::hash(&[9u8, 9, 9]);
    assert_ok!(Preimage::note_preimage(
      RuntimeOrigin::signed(ALICE),
      noted_payload.clone(),
    ));
    assert_ok!(Preimage::request_preimage(
      RuntimeOrigin::root(),
      requested_payload_hash,
    ));
    let protocol_intent = Governance::proposal_admission_policy_view(
      PROTOCOL_GOVERNANCE_DOMAIN,
      pallet_governance::ProposalPayloadKind::Intent,
    );
    assert_eq!(
      protocol_intent.authority,
      pallet_governance::ProposalSubmissionAuthority::PrimaryEligibleSigned
    );
    assert_eq!(
      protocol_intent.opening_fee,
      Some(10 * crate::EXISTENTIAL_DEPOSIT)
    );
    assert_eq!(
      Governance::payload_hash_preimage_status(noted_payload_hash),
      pallet_governance::PayloadHashPreimageStatus {
        have_preimage: true,
        preimage_requested: false,
        payload_len: Some(noted_payload.len() as u32),
      }
    );
    assert_eq!(
      Governance::payload_hash_preimage_status(requested_payload_hash),
      pallet_governance::PayloadHashPreimageStatus {
        have_preimage: false,
        preimage_requested: true,
        payload_len: None,
      }
    );
    assert_eq!(
      Governance::payload_preimage_note_cost(0),
      Some(crate::EXISTENTIAL_DEPOSIT)
    );
    assert_eq!(
      Governance::payload_preimage_note_cost(5),
      Some(crate::EXISTENTIAL_DEPOSIT + 5 * (10 * crate::MICRO_UNIT))
    );
    let protocol_root = Governance::proposal_admission_policy_view(
      PROTOCOL_GOVERNANCE_DOMAIN,
      pallet_governance::ProposalPayloadKind::L1RootAction,
    );
    assert_eq!(
      protocol_root.authority,
      pallet_governance::ProposalSubmissionAuthority::PrimaryEligibleSigned
    );
    assert_eq!(
      protocol_root.opening_fee,
      Some(10 * crate::EXISTENTIAL_DEPOSIT)
    );
    assert_eq!(
      Governance::proposal_admission_policy_view(
        TACTICAL_GOVERNANCE_DOMAIN,
        pallet_governance::ProposalPayloadKind::L1RootAction,
      )
      .authority,
      pallet_governance::ProposalSubmissionAuthority::AdminOnly
    );
    let tactical_signal = Governance::proposal_admission_policy_view(
      TACTICAL_GOVERNANCE_DOMAIN,
      pallet_governance::ProposalPayloadKind::L2SignalToL1,
    );
    assert_eq!(
      tactical_signal.authority,
      pallet_governance::ProposalSubmissionAuthority::Signed
    );
    assert_eq!(
      tactical_signal.opening_fee,
      Some(10 * crate::EXISTENTIAL_DEPOSIT)
    );
    let tactical_treasury = Governance::proposal_admission_policy_view(
      TACTICAL_GOVERNANCE_DOMAIN,
      pallet_governance::ProposalPayloadKind::L2TreasurySpend,
    );
    assert_eq!(
      tactical_treasury.authority,
      pallet_governance::ProposalSubmissionAuthority::Signed
    );
    assert_eq!(
      tactical_treasury.opening_fee,
      Some(10 * crate::EXISTENTIAL_DEPOSIT)
    );
  });
}

#[test]
fn signed_intent_submission_collects_opening_fee_and_records_signer_as_proposer() {
  new_test_ext().execute_with(|| {
    assert_ok!(create_test_asset(0, &ALICE));
    assert_ok!(mint_tokens(0, &ALICE, &BOB, 1_000));
    assert_ok!(Staking::register_staking_asset(RuntimeOrigin::root(), 0));
    assert_ok!(Staking::stake(RuntimeOrigin::signed(BOB), 0, 500));
    let fee_sink = actor_fee_sink_account();
    let fee_sink_before = Balances::free_balance(&fee_sink);
    let payload_hash = note_advisory_preimage(BOB, b"protocol intent");
    prepare_payload_witness(
      BOB,
      PROTOCOL_GOVERNANCE_DOMAIN,
      pallet_governance::ProposalPayloadKind::Intent,
      payload_hash,
    );
    let balance_before = Balances::free_balance(BOB);
    assert_ok!(Governance::submit_signed_proposal(
      RuntimeOrigin::signed(BOB),
      PROTOCOL_GOVERNANCE_DOMAIN,
      110,
      pallet_governance::ProposalCadenceMode::Ordinary,
      pallet_governance::ProposalPayloadKind::Intent,
      payload_hash,
    ));
    assert_eq!(
      Governance::proposal_author(PROTOCOL_GOVERNANCE_DOMAIN, 110),
      Some(BOB)
    );
    assert_eq!(
      Balances::free_balance(BOB),
      balance_before
        .saturating_sub(10 * crate::EXISTENTIAL_DEPOSIT)
        .saturating_add(crate::configs::governance_config::PayloadAdmissionWitnessDeposit::get())
    );
    assert!(System::events().iter().any(|record| {
      record.event
        == RuntimeEvent::Governance(pallet_governance::Event::ProposalOpeningFeeCollected {
          domain: PROTOCOL_GOVERNANCE_DOMAIN,
          item_id: 110,
          proposer: BOB,
          amount: 10 * crate::EXISTENTIAL_DEPOSIT,
        })
    }));
    assert_eq!(
      Balances::free_balance(&fee_sink),
      fee_sink_before.saturating_add(10 * crate::EXISTENTIAL_DEPOSIT)
    );
  });
}

#[test]
fn governance_admin_terminal_ingress_rejects_signed_origin_without_state_change() {
  use polkadot_sdk::frame_support::traits::{Authorize, UnfilteredDispatchable};
  new_test_ext().execute_with(|| {
    let calls = [
      pallet_governance::Call::resolve_proposal {
        domain: 101,
        item_id: 110,
        winners: Default::default(),
      },
      pallet_governance::Call::reject_proposal {
        domain: 101,
        item_id: 110,
      },
      pallet_governance::Call::resolve_proposal_from_votes {
        domain: 101,
        item_id: 110,
      },
      pallet_governance::Call::force_resolve_proposal_from_votes {
        domain: 101,
        item_id: 110,
      },
    ];
    for call in calls {
      let call = RuntimeCall::Governance(call);
      assert!(call.authorize(TransactionSource::External).is_none());
      for origin in [
        RuntimeOrigin::signed(ALICE),
        RuntimeOrigin::none(),
        frame_system::RawOrigin::Authorized.into(),
      ] {
        let before = polkadot_sdk::sp_io::storage::root(polkadot_sdk::sp_runtime::StateVersion::V1);
        let error = call.clone().dispatch_bypass_filter(origin).unwrap_err();
        assert_eq!(
          error.error,
          polkadot_sdk::sp_runtime::DispatchError::BadOrigin
        );
        assert_eq!(
          polkadot_sdk::sp_io::storage::root(polkadot_sdk::sp_runtime::StateVersion::V1),
          before
        );
      }
    }
  });
}

#[test]
fn signed_governance_vote_retains_declared_weight_through_transaction_extensions() {
  let storage = super::production_block_replay::preset_genesis_storage(
    &[],
    &polkadot_sdk::sp_genesis_builder::DEV_RUNTIME_PRESET.into(),
  );
  // Native per-extrinsic execution with inherent placeholders, not complete block acceptance.
  polkadot_sdk::sp_io::TestExternalities::new(storage).execute_with(|| {
    let signer = polkadot_sdk::sp_keyring::Sr25519Keyring::Alice.pair();
    System::set_block_number(1);
    super::common::set_consensus_timestamp(1);
    polkadot_sdk::cumulus_pallet_parachain_system::ValidationData::<Runtime>::put(
      polkadot_sdk::cumulus_primitives_core::PersistedValidationData::default(),
    );
    let _ = Actors::on_initialize(1);
    assert_ok!(Actors::actor_prepass(RuntimeOrigin::none()));
    for nonce in 0..2 {
      let call = RuntimeCall::Governance(pallet_governance::Call::cast_vote {
        domain: 101,
        item_id: 110,
        vote: pallet_governance::ProposalVoteKind::Approve,
      });
      let call_info = call.get_dispatch_info();
      let extrinsic = signed_extrinsic(&signer, nonce, call);
      let info = extrinsic.get_dispatch_info();
      let charged = frame_system::calculate_consumed_extrinsic_weight::<RuntimeCall>(
        &crate::configs::RuntimeBlockWeights::get(),
        &info,
        extrinsic.encoded_size(),
      );
      let frame_before = *System::block_weight().get(info.class);
      let resource_before = Actors::block_resource_state()
        .unwrap()
        .usage()
        .user_dispatch_used();
      assert_eq!(
        Executive::apply_extrinsic(extrinsic),
        Ok(Err(
          pallet_governance::Error::<Runtime>::ProposalNotActive.into()
        ))
      );
      let resource_after = Actors::block_resource_state().unwrap();
      assert_eq!(
        System::block_weight()
          .get(info.class)
          .saturating_sub(frame_before),
        charged
      );
      assert_eq!(
        resource_after
          .usage()
          .user_dispatch_used()
          .saturating_sub(resource_before),
        charged
      );
      assert_eq!(resource_after.outstanding_reservations(), 0);
      assert!(charged.ref_time() >= call_info.call_weight.ref_time());
      assert!(Governance::finalized_proposal_outcome(101, 110).is_none());
    }
  });
}

#[test]
fn signed_exact_pass_validates_and_authorizes_with_declared_charge() {
  check_signed_exact_pass(false);
}

#[test]
fn signed_exact_pass_terminal_refusal_retains_transaction_charge_only() {
  check_signed_exact_pass(true);
}

fn check_signed_exact_pass(full_expiry: bool) {
  use crate::configs::governance_config::{
    exact_supply_calls, governance_vote_power_custody_account, with_exact_unanimity,
  };
  use pallet_governance::{Event, PendingEnactments, ProposalVoteKind, U256, WeightInfo};
  use polkadot_sdk::sp_io::storage;

  with_exact_unanimity(|| {
    new_test_ext().execute_with(|| {
      let pair = polkadot_sdk::sp_keyring::Sr25519Keyring::Bob.pair();
      let signer = crate::AccountId::from(pair.public());
      let domain = PROTOCOL_GOVERNANCE_DOMAIN;
      let item_id = 203;
      let asset = primitives::ecosystem::protocol_tokens::VETO_ASSET_ID;
      let custody = governance_vote_power_custody_account();
      let sink = actor_fee_sink_account();
      drop(Balances::deposit_creating(
        &signer,
        super::common::INITIAL_BALANCE,
      ));
      let code_hash = prepare_veto_holder_runtime_upgrade_proposal(item_id);
      // The final base unit normalizes to zero, so normalized unanimity cannot authorize.
      assert_ok!(<Assets as FungiblesMutate<_>>::mint_into(
        asset,
        &ALICE,
        PROTECTION_CAP - 100
      ));
      assert_ok!(<Assets as FungiblesMutate<_>>::mint_into(asset, &signer, 1));
      assert_ok!(Governance::cast_vote(
        RuntimeOrigin::signed(ALICE),
        domain,
        item_id,
        ProposalVoteKind::Pass
      ));
      let expiry =
        2 + <Runtime as pallet_governance::Config>::FinalizedProposalOutcomeRetentionEpochs::get();
      if full_expiry {
        fill_terminal_expiry(expiry, 3_000);
      }
      let call = RuntimeCall::Governance(pallet_governance::Call::cast_vote {
        domain,
        item_id,
        vote: ProposalVoteKind::Pass,
      });
      let xt = signed_extrinsic(&pair, 0, call);
      let info = xt.get_dispatch_info();
      assert_eq!(
        info.call_weight,
        <Runtime as pallet_governance::Config>::WeightInfo::cast_vote()
      );
      let len = xt.encoded_size();
      let charged = frame_system::calculate_consumed_extrinsic_weight::<RuntimeCall>(
        &crate::configs::RuntimeBlockWeights::get(),
        &info,
        len,
      );
      let fee = crate::TransactionPayment::compute_fee(len as u32, &info, 0);
      assert!(fee > 0);
      assert_eq!(System::account_nonce(&signer), 0);
      assert_eq!(exact_supply_calls(), Some(1));

      // Synthetic parent and inherent inputs: exercise the native extrinsic, not block import.
      let parent = crate::Hash::repeat_byte(1);
      let validate = |hash| {
        storage::start_transaction();
        let result = Executive::validate_transaction(TransactionSource::External, xt.clone(), hash);
        storage::rollback_transaction();
        result
      };
      assert_ok!(validate(parent));
      assert_eq!(exact_supply_calls(), Some(1));
      assert_eq!(System::account_nonce(&signer), 0);
      System::initialize(&2, &parent, &Default::default());
      super::common::set_consensus_timestamp(2);
      polkadot_sdk::cumulus_pallet_parachain_system::ValidationData::<Runtime>::put(
        polkadot_sdk::cumulus_primitives_core::PersistedValidationData::default(),
      );
      let _ = Actors::on_initialize(2);
      assert_ok!(Actors::actor_prepass(RuntimeOrigin::none()));
      let frame_before = *System::block_weight().get(info.class);
      let used_before = Actors::block_resource_state()
        .unwrap()
        .usage()
        .user_dispatch_used();
      let payer_before = Balances::free_balance(&signer);
      let sink_before = Balances::free_balance(&sink);
      assert_eq!(Governance::authorized_runtime_upgrade(), None);
      assert_eq!(Assets::balance(asset, &custody), PROTECTION_CAP);
      assert_eq!(Assets::balance(asset, &signer), 1);
      // Compare only dispatch-owned state: the outer transaction must not roll back.
      let ordinary = Governance::proposal_scheduled_maturity_epoch(domain, item_id).unwrap();
      let urgent = 2 + crate::configs::governance_config::ProposalUrgentVotingPeriod::get();
      let dispatch_state = || {
        (
          Governance::active_proposal(domain, item_id),
          Governance::proposal_votes(domain, item_id),
          Governance::proposal_scheduled_maturity_epoch(domain, item_id),
          Governance::proposal_maturity_bucket(ordinary),
          Governance::proposal_maturity_bucket(urgent),
          Governance::proposal_urgent_authorized_at(domain, item_id),
          Governance::governance_lock(&signer),
          Governance::vote_power_custody(&signer, asset),
          Governance::vote_power_custody(ALICE, asset),
          Governance::govxp_counters(domain, signer.clone()),
          pallet_governance::FinalizedProposalOutcomeExpiryBuckets::<Runtime>::get(expiry),
          Governance::finalized_proposal_outcome(domain, item_id),
          Governance::proposal_execution_detail(domain, item_id),
          Governance::authorized_runtime_upgrade(),
        )
          .encode()
      };
      // Immediate execution skips pending admission, not successful release.
      // Unlike get(), decode_len distinguishes absence from a stored empty vector.
      assert_eq!(PendingEnactments::<Runtime>::decode_len(), None);
      let before = full_expiry.then(dispatch_state);
      let event_start = System::events().len();
      let result = Executive::apply_extrinsic(xt.clone()).expect("valid signed extrinsic");
      if full_expiry {
        assert_eq!(
          result,
          Err(pallet_governance::Error::<Runtime>::FinalizedProposalOutcomeExpiryBucketFull.into())
        );
      } else {
        assert_ok!(result);
      }
      assert_eq!(System::account_nonce(&signer), 1);
      assert_eq!(
        validate(crate::Hash::repeat_byte(2)),
        Err(polkadot_sdk::sp_runtime::transaction_validity::InvalidTransaction::Stale.into())
      );
      assert_eq!(Balances::free_balance(&signer), payer_before - fee);
      assert_eq!(Balances::free_balance(&sink), sink_before + fee);
      assert_eq!(
        System::block_weight()
          .get(info.class)
          .saturating_sub(frame_before),
        charged
      );
      let state = Actors::block_resource_state().unwrap();
      assert_eq!(
        state
          .usage()
          .user_dispatch_used()
          .saturating_sub(used_before),
        charged
      );
      assert_eq!(state.outstanding_reservations(), 0);
      assert_eq!(exact_supply_calls(), Some(2));
      let supply = PROTECTION_CAP + 1;
      assert_eq!(Assets::total_issuance(asset), supply);
      assert_eq!(
        PendingEnactments::<Runtime>::decode_len(),
        (!full_expiry).then_some(0)
      );
      if let Some(before) = before {
        assert_eq!(dispatch_state(), before);
        assert_eq!(Assets::balance(asset, &custody), PROTECTION_CAP);
        assert_eq!(Assets::balance(asset, &signer), 1);
        let events = System::events();
        let emitted = &events[event_start..];
        assert!(
          !emitted
            .iter()
            .any(|e| matches!(e.event, RuntimeEvent::Governance(_)))
        );
        assert!(emitted.iter().any(|e| matches!(
          e.event,
          RuntimeEvent::System(frame_system::Event::ExtrinsicFailed { .. })
        )));
        return;
      }
      assert_eq!(Assets::balance(asset, &custody), supply);
      assert_eq!(Assets::balance(asset, &signer), 0);
      assert_eq!(
        Governance::vote_power_custody(&signer, asset)
          .unwrap()
          .amount,
        1
      );
      assert_eq!(
        urgency_decisions(),
        vec![RuntimeEvent::Governance(
          Event::ProposalExactUrgentAuthorized {
            domain,
            item_id,
            authorization_epoch: 2,
            exact_pass_backing: U256::from(supply),
            exact_eligible_supply: U256::from(supply),
          }
        )]
      );
      assert_eq!(
        Governance::authorized_runtime_upgrade(),
        Some(pallet_governance::AuthorizedRuntimeUpgrade {
          code_hash,
          check_version: true
        })
      );
      assert!(Governance::proposal_votes(domain, item_id).is_none());
    });
  });
}

// Direct occupancy exercises refusal; it is not a public scheduling history.
fn fill_terminal_expiry(expiry: u32, base: u32) {
  use pallet_governance::{FinalizedProposalOutcomeExpiryBuckets, FinalizedProposalTouch};
  let capacity =
    <Runtime as pallet_governance::Config>::MaxFinalizedProposalOutcomesPerEpoch::get();
  assert!(FinalizedProposalOutcomeExpiryBuckets::<Runtime>::get(expiry).is_empty());
  let saturated = polkadot_sdk::frame_support::BoundedVec::try_from(
    (0..capacity)
      .map(|offset| FinalizedProposalTouch {
        domain: 8,
        item_id: base + offset,
      })
      .collect::<Vec<_>>(),
  )
  .expect("terminal expiry bucket saturation fits the configured bound");
  FinalizedProposalOutcomeExpiryBuckets::<Runtime>::insert(expiry, &saturated);
  assert_eq!(
    FinalizedProposalOutcomeExpiryBuckets::<Runtime>::get(expiry),
    saturated
  );
}

#[test]
fn declared_governance_vote_count_ceiling_uses_sdk_admission() {
  use polkadot_sdk::frame_support::{dispatch::DispatchClass, weights::Weight};
  use polkadot_sdk::sp_runtime::transaction_validity::InvalidTransaction;
  let call = RuntimeCall::Governance(pallet_governance::Call::cast_vote {
    domain: 101,
    item_id: 110,
    vote: pallet_governance::ProposalVoteKind::Approve,
  });
  let info = call.get_dispatch_info();
  let weights = crate::configs::RuntimeBlockWeights::get();
  assert_eq!(info.class, DispatchClass::Normal);
  assert_eq!(weights.get(info.class).max_total, Some(weights.max_block));
  assert_eq!(weights.get(info.class).reserved, Some(Weight::zero()));
  assert_eq!(info.call_weight.ref_time(), 35_111_357_000);
  assert_eq!(weights.max_block.ref_time(), 2_000_000_000_000);
  let ceiling = weights.max_block.ref_time() / info.call_weight.ref_time();
  assert_eq!(ceiling, 56);
  // Admission projection: omit every earlier base, extension, byte and proof charge.
  polkadot_sdk::sp_io::TestExternalities::default().execute_with(|| {
    for prior_calls in [ceiling - 1, ceiling] {
      let prior_ref_time = info.call_weight.ref_time() * prior_calls;
      let mut used = frame_system::ConsumedWeight::default();
      used.accrue(Weight::from_parts(prior_ref_time, 0), info.class);
      frame_system::BlockWeight::<Runtime>::put(&used);
      let admitted = frame_system::CheckWeight::<Runtime>::do_prepare(
        &info,
        call.encoded_size(),
        call.encoded_size() as u32,
      );
      if prior_calls == ceiling - 1 {
        assert!(admitted.is_ok());
      } else {
        assert_eq!(admitted, Err(InvalidTransaction::ExhaustsResources.into()));
        assert_eq!(System::block_weight(), used);
        assert!(prior_ref_time + info.call_weight.ref_time() > weights.max_block.ref_time());
        assert!(
          info.call_weight.proof_size() + call.encoded_size() as u64
            <= weights.max_block.proof_size()
        );
      }
    }
  });
}

#[test]
fn signed_intent_admission_is_not_limited_to_named_asset_domains() {
  new_test_ext().execute_with(|| {
    let kind = pallet_governance::ProposalPayloadKind::Intent;
    let hash = note_advisory_preimage(ALICE, b"non-protocol intent");
    let fee_sink = actor_fee_sink_account();
    for domain in [101, 102, u32::MAX] {
      assert_ne!(domain, PROTOCOL_GOVERNANCE_DOMAIN);
      assert_ne!(domain, TACTICAL_GOVERNANCE_DOMAIN);
      assert!(!Assets::asset_exists(domain));
      assert!(Staking::pool(domain).is_none());
      let policy = Governance::proposal_admission_policy_view(domain, kind);
      assert_eq!(
        policy.authority,
        pallet_governance::ProposalSubmissionAuthority::Signed
      );
      prepare_payload_witness(ALICE, domain, kind, hash);
      let fee_before = Balances::free_balance(&fee_sink);
      assert_ok!(Governance::submit_signed_proposal(
        RuntimeOrigin::signed(ALICE),
        domain,
        110,
        pallet_governance::ProposalCadenceMode::Ordinary,
        kind,
        hash,
      ));
      assert_eq!(Governance::proposal_author(domain, 110), Some(ALICE));
      assert_eq!(
        Governance::active_proposal_ids(domain).into_inner(),
        vec![110]
      );
      assert!(Governance::payload_admission_witness(hash, (domain, kind)).is_none());
      assert_eq!(
        Balances::free_balance(&fee_sink),
        fee_before + policy.opening_fee.unwrap()
      );
      assert!(!pallet_governance::FinalizedProposals::<Runtime>::contains_key(domain, 110));
    }
  });
}

#[test]
fn same_expiry_domain_indices_follow_signed_intent_on_development_preset() {
  use pallet_governance::{FinalizedProposalOutcome as Outcome, ProposalRejectionReason as Reason};
  let storage = super::production_block_replay::preset_genesis_storage(
    &[],
    &polkadot_sdk::sp_genesis_builder::DEV_RUNTIME_PRESET.into(),
  );
  // Empty CODE is a native placeholder; this drives Governance hooks, not Executive blocks.
  polkadot_sdk::sp_io::TestExternalities::new(storage).execute_with(|| {
    let signer = polkadot_sdk::sp_keyring::Sr25519Keyring::Alice.to_account_id();
    let veto = primitives::ecosystem::protocol_tokens::VETO_ASSET_ID;
    assert!(Assets::asset_exists(veto));
    assert_eq!(Assets::total_issuance(veto), 0);
    assert!(<Runtime as pallet_governance::Config>::MaxMaturingProposalsPerBlock::get() >= 2);
    assert!(<Runtime as pallet_governance::Config>::MaxFinalizedProposalOutcomesPerBlock::get() >= 2);
    System::set_block_number(1);
    let _ = Governance::on_initialize(1);
    assert_eq!(pallet_governance::LastProcessedEpoch::<Runtime>::get(), 1);
    let kind = pallet_governance::ProposalPayloadKind::Intent;
    let hash = note_advisory_preimage(signer.clone(), b"same expiry domains");
    let domains = [101, 102];
    let fee_sink = actor_fee_sink_account();
    let fees_before = Balances::free_balance(&fee_sink);
    for domain in domains {
      assert_ne!(domain, PROTOCOL_GOVERNANCE_DOMAIN);
      assert_ne!(domain, TACTICAL_GOVERNANCE_DOMAIN);
      assert!(!Assets::asset_exists(domain));
      prepare_payload_witness(signer.clone(), domain, kind, hash);
      assert_ok!(Governance::submit_signed_proposal(
        RuntimeOrigin::signed(signer.clone()), domain, 110,
        pallet_governance::ProposalCadenceMode::Ordinary, kind, hash,
      ));
      assert_eq!(Governance::proposal_author(domain, 110), Some(signer.clone()));
      assert_eq!(Governance::active_proposal_ids(domain).into_inner(), vec![110]);
    }
    let opening_fee = <Runtime as pallet_governance::Config>::ProposalOpeningFee::get();
    assert_eq!(Balances::free_balance(&fee_sink), fees_before + 2 * opening_fee);
    let maturity = 1u32
      .checked_add(<Runtime as pallet_governance::Config>::ProposalLeadInPeriod::get()).unwrap()
      .checked_add(<Runtime as pallet_governance::Config>::ProposalVotingPeriod::get()).unwrap();
    let retention: u32 = <Runtime as pallet_governance::Config>::FinalizedProposalOutcomeRetentionEpochs::get();
    let expiry = maturity.checked_add(retention).unwrap();
    // Allow the control turns following the two nonempty phases, not a cursor reposition.
    let end = expiry.checked_add(3).unwrap();
    let ledger = (System::account(&signer), System::account(&fee_sink), Balances::total_issuance());
    let mut cleaned_at = None;
    for block in 2..=end {
      System::set_block_number(block);
      let _ = Governance::on_initialize(block);
      if block == maturity - 1 {
        assert_eq!(pallet_governance::LastProcessedEpoch::<Runtime>::get(), block);
        for domain in domains {
          assert_eq!(Governance::active_proposal_ids(domain).into_inner(), vec![110]);
          assert!(Governance::finalized_proposal_outcome(domain, 110).is_none());
        }
      }
      if block == maturity {
        let bucket = Governance::finalized_proposal_outcome_expiry_bucket(expiry);
        assert_eq!(bucket.len(), 2);
        for domain in domains {
          assert_eq!(Governance::finalized_proposal_outcome(domain, 110), Some(Outcome::Rejected {
            finalized_epoch: maturity, reason: Reason::NoVotes,
          }));
          assert!(bucket.iter().any(|touch| touch.domain == domain && touch.item_id == 110));
          assert_eq!(Governance::finalized_proposal_ids(domain).into_inner(), vec![110]);
          assert!(Governance::proposal_pending_enactment_at(domain, 110).is_none());
        }
        assert!(pallet_governance::PendingEnactments::<Runtime>::get().is_empty());
      }
      if block >= maturity {
        let retained = domains.iter().filter(|domain| pallet_governance::FinalizedProposals::<Runtime>::contains_key(**domain, 110)).count();
        assert!(retained == 0 || retained == domains.len());
        if block < expiry {
          assert_eq!(retained, domains.len());
          assert!(pallet_governance::FinalizedProposalOutcomeExpiryBuckets::<Runtime>::contains_key(expiry));
          for domain in domains {
            assert!(pallet_governance::FinalizedProposalIdsByDomain::<Runtime>::contains_key(domain));
            assert!(pallet_governance::ProposalMetadataByItem::<Runtime>::contains_key(domain, 110));
            assert!(!pallet_governance::ProposalWinningPrimaryOptionByItem::<Runtime>::contains_key(domain, 110));
            assert!(!pallet_governance::ProposalUrgentAuthorizedAt::<Runtime>::contains_key(domain, 110));
          }
        }
        if retained == 0 {
          assert!(block >= expiry);
          cleaned_at.get_or_insert(block);
        }
      }
    }
    let cleaned_at = cleaned_at.expect("ordinary hook progression must service both expired indices");
    for domain in domains {
      assert!(Governance::active_proposal_ids(domain).is_empty());
      assert!(Governance::finalized_proposal_ids(domain).is_empty());
      assert!(!pallet_governance::ProposalMetadataByItem::<Runtime>::contains_key(domain, 110));
      assert!(Governance::proposal_pending_enactment_at(domain, 110).is_none());
    }
    assert!(Governance::finalized_proposal_outcome_expiry_bucket(expiry).is_empty());
    assert_eq!((System::account(&signer), System::account(&fee_sink), Balances::total_issuance()), ledger);
    assert_eq!(Assets::total_issuance(veto), 0);
    println!("GOVERNANCE_SIGNED_DOMAIN_HISTORY domains=2 maturity={maturity} expiry={expiry} cleaned_at={cleaned_at} root_resolution=false cursor_reset=false executive_replay=false");
  });
}

#[test]
fn runtime_payload_witness_enforces_exact_advisory_bound_and_domain_contract() {
  new_test_ext().execute_with(|| {
    let maximum_payload = (
      Some(crate::Hash::repeat_byte(1)),
      vec![b'a'; 128],
      Some(vec![b'b'; 96]),
    )
      .encode();
    assert_eq!(maximum_payload.len(), 262);
    let maximum_hash = <Runtime as frame_system::Config>::Hashing::hash(&maximum_payload);
    assert_ok!(Preimage::note_preimage(
      RuntimeOrigin::signed(ALICE),
      maximum_payload.clone(),
    ));
    let maximum_payload =
      pallet_governance::ProposalPayloadBytesOf::<Runtime>::try_from(maximum_payload)
        .expect("maximum Governance payload must fit the call bound");
    assert_ok!(Governance::prepare_payload_admission_witness(
      RuntimeOrigin::signed(ALICE),
      PROTOCOL_GOVERNANCE_DOMAIN,
      pallet_governance::ProposalPayloadKind::Intent,
      maximum_hash,
      maximum_payload.clone(),
    ));
    assert_eq!(
      Governance::payload_admission_witness(
        maximum_hash,
        (
          PROTOCOL_GOVERNANCE_DOMAIN,
          pallet_governance::ProposalPayloadKind::Intent,
        ),
      ),
      Some(pallet_governance::ProposalPayloadAdmissionWitness {
        domain: PROTOCOL_GOVERNANCE_DOMAIN,
        payload_kind: pallet_governance::ProposalPayloadKind::Intent,
        payload_len: 262,
        execution_authority: pallet_governance::ProposalExecutionAuthority::NonExecutable,
        compatibility: pallet_governance::ProposalPayloadCompatibility {
          schema_version: 1,
          runtime_spec_version: Some(crate::VERSION.spec_version),
        },
        depositor: ALICE,
        deposit: crate::configs::governance_config::PayloadAdmissionWitnessDeposit::get(),
      })
    );

    let mut different_payload = maximum_payload.clone().into_inner();
    different_payload[35] = b'c';
    let different_hash = <Runtime as frame_system::Config>::Hashing::hash(&different_payload);
    assert_ok!(Preimage::note_preimage(
      RuntimeOrigin::signed(ALICE),
      different_payload,
    ));
    assert_noop!(
      Governance::prepare_payload_admission_witness(
        RuntimeOrigin::signed(ALICE),
        PROTOCOL_GOVERNANCE_DOMAIN,
        pallet_governance::ProposalPayloadKind::Intent,
        different_hash,
        maximum_payload.clone(),
      ),
      pallet_governance::Error::<Runtime>::ProposalPreimageInvalid
    );

    let oversized_payload = vec![2u8; StrategicRuntimeUpgradePayload::max_encoded_len() + 1];
    assert_eq!(oversized_payload.len(), 33);
    let oversized_hash = <Runtime as frame_system::Config>::Hashing::hash(&oversized_payload);
    assert_ok!(Preimage::note_preimage(
      RuntimeOrigin::signed(ALICE),
      oversized_payload.clone(),
    ));
    let oversized_payload =
      pallet_governance::ProposalPayloadBytesOf::<Runtime>::try_from(oversized_payload)
        .expect("kind-specific oversized payload still fits the global call bound");
    assert_noop!(
      Governance::prepare_payload_admission_witness(
        RuntimeOrigin::signed(ALICE),
        PROTOCOL_GOVERNANCE_DOMAIN,
        pallet_governance::ProposalPayloadKind::L1RootAction,
        oversized_hash,
        oversized_payload,
      ),
      pallet_governance::Error::<Runtime>::ProposalPreimageOversized
    );
    assert_noop!(
      Governance::prepare_payload_admission_witness(
        RuntimeOrigin::signed(ALICE),
        17,
        pallet_governance::ProposalPayloadKind::L1RootAction,
        maximum_hash,
        maximum_payload,
      ),
      pallet_governance::Error::<Runtime>::ProposalPreimageIncompatible
    );
  });
}

#[test]
fn maximum_signed_governance_proposal_passes_real_check_weight_validation() {
  new_test_ext().execute_with(|| {
    let signer_pair = sr25519::Pair::from_seed(&[73u8; 32]);
    let signer = crate::AccountId::from(signer_pair.public());
    let _ = <Balances as Currency<crate::AccountId>>::deposit_creating(
      &signer,
      1_000_000_000_000_000_000,
    );
    assert_ok!(create_test_asset(0, &signer));
    assert_ok!(mint_tokens(0, &signer, &signer, 1_000));
    assert_ok!(Staking::register_staking_asset(RuntimeOrigin::root(), 0));
    assert_ok!(Staking::stake(
      RuntimeOrigin::signed(signer.clone()),
      0,
      500,
    ));
    let payload = StrategicRuntimeUpgradePayload {
      code_hash: crate::Hash::repeat_byte(74),
    }
    .encode();
    assert_eq!(
      payload.len(),
      StrategicRuntimeUpgradePayload::max_encoded_len()
    );
    let payload_hash = <Runtime as frame_system::Config>::Hashing::hash(&payload);
    assert_ok!(Preimage::note_preimage(
      RuntimeOrigin::signed(signer.clone()),
      payload,
    ));
    prepare_payload_witness(
      signer.clone(),
      PROTOCOL_GOVERNANCE_DOMAIN,
      pallet_governance::ProposalPayloadKind::L1RootAction,
      payload_hash,
    );
    let call = RuntimeCall::Governance(pallet_governance::Call::submit_signed_proposal {
      domain: PROTOCOL_GOVERNANCE_DOMAIN,
      item_id: 113,
      cadence_mode: pallet_governance::ProposalCadenceMode::Ordinary,
      payload_kind: pallet_governance::ProposalPayloadKind::L1RootAction,
      payload_hash,
    });
    let dispatch_info = call.get_dispatch_info();
    let block_weights = crate::configs::RuntimeBlockWeights::get();
    let class_limits = block_weights.get(dispatch_info.class);
    let max_extrinsic = class_limits
      .max_extrinsic
      .expect("signed Governance class must define max_extrinsic");
    assert!(dispatch_info.call_weight.all_lte(max_extrinsic));
    let extrinsic = signed_extrinsic(&signer_pair, 0, call);
    let extrinsic_weight = extrinsic.get_dispatch_info().total_weight();
    assert!(
      extrinsic_weight.all_lte(
        crate::configs::BlockResourceBudgetValue::get()
          .limits()
          .shared_economic()
      ),
      "extrinsic {extrinsic_weight:?} must fit shared {:?}",
      crate::configs::BlockResourceBudgetValue::get()
        .limits()
        .shared_economic()
    );
    let now = System::block_number();
    let validation_block = now.saturating_add(1);
    let mut validation_state = pallet_deos_actors::BlockResourceState::new(validation_block);
    validation_state
      .begin_prepass(crate::configs::BlockResourceBudgetValue::get())
      .expect("validation phase opens");
    validation_state
      .open_external_phase()
      .expect("validation external phase opens");
    pallet_deos_actors::CurrentBlockResourceState::<Runtime>::put(validation_state);
    assert_ok!(Executive::validate_transaction(
      TransactionSource::External,
      extrinsic.clone(),
      System::block_hash(0),
    ));
    pallet_deos_actors::CurrentBlockResourceState::<Runtime>::kill();
    super::common::set_consensus_timestamp(1);
    polkadot_sdk::cumulus_pallet_parachain_system::ValidationData::<Runtime>::put(
      polkadot_sdk::cumulus_primitives_core::PersistedValidationData::default(),
    );
    let _ = Actors::on_initialize(now);
    assert_ok!(Actors::actor_prepass(RuntimeOrigin::none()));
    assert_ok!(Executive::apply_extrinsic(extrinsic));
    let resource_state =
      Actors::block_resource_state().expect("resource meter remains authoritative");
    assert_eq!(resource_state.outstanding_reservations(), 0);
    assert!(
      resource_state.usage().user_dispatch_used()
        != polkadot_sdk::frame_support::weights::Weight::zero()
    );
    assert_eq!(
      resource_state.phase(),
      pallet_deos_actors::BlockResourcePhase::ExternalPhase
    );
    assert_eq!(
      Governance::proposal_author(PROTOCOL_GOVERNANCE_DOMAIN, 113),
      Some(signer),
    );
  });
}

#[test]
fn signed_tactical_l2_signal_submission_collects_opening_fee_and_records_signer() {
  new_test_ext().execute_with(|| {
    let payload_hash = note_advisory_preimage(ALICE, b"tactical signal");
    prepare_payload_witness(
      ALICE,
      TACTICAL_GOVERNANCE_DOMAIN,
      pallet_governance::ProposalPayloadKind::L2SignalToL1,
      payload_hash,
    );
    let balance_before = Balances::free_balance(ALICE);
    assert_ok!(Governance::submit_signed_proposal(
      RuntimeOrigin::signed(ALICE),
      TACTICAL_GOVERNANCE_DOMAIN,
      111,
      pallet_governance::ProposalCadenceMode::Ordinary,
      pallet_governance::ProposalPayloadKind::L2SignalToL1,
      payload_hash,
    ));
    assert_eq!(
      Governance::proposal_author(TACTICAL_GOVERNANCE_DOMAIN, 111),
      Some(ALICE)
    );
    assert_eq!(
      Balances::free_balance(ALICE),
      balance_before
        .saturating_sub(10 * crate::EXISTENTIAL_DEPOSIT)
        .saturating_add(crate::configs::governance_config::PayloadAdmissionWitnessDeposit::get())
    );
  });
}

#[test]
fn signed_tactical_treasury_submission_collects_opening_fee_and_records_signer() {
  for maximum in [false, true] {
    new_test_ext().execute_with(|| {
      let domain = TACTICAL_GOVERNANCE_DOMAIN;
      let kind = pallet_governance::ProposalPayloadKind::L2TreasurySpend;
      let invoice_cid = if maximum {
        cid::Cid::new_v1(
          0x55,
          cid::multihash::Multihash::<64>::wrap(0, &[7u8; 55]).unwrap(),
        )
        .to_string()
        .into_bytes()
        .try_into()
        .unwrap()
      } else {
        invoice_cid()
      };
      assert_eq!(invoice_cid.len(), if maximum { 96 } else { 59 });
      let treasury = invoice_treasury();
      let payload = TacticalTreasuryInvoicePayload {
        invoice_cid,
        treasury_account: treasury.clone(),
        beneficiary: ALICE,
        payout_asset: domain,
        base_amount: 1,
      }
      .encode();
      let len = payload.len();
      assert_eq!(
        len,
        if maximum {
          TacticalTreasuryInvoicePayload::max_encoded_len()
        } else {
          144
        }
      );
      let payload_hash = <Runtime as frame_system::Config>::Hashing::hash(&payload);
      assert_ok!(Preimage::note_preimage(
        RuntimeOrigin::signed(ALICE),
        payload
      ));
      let free_before = Balances::free_balance(ALICE);
      let reserved_before = Balances::reserved_balance(ALICE);
      let issuance = Balances::total_issuance();
      let asset_issuance = Assets::total_issuance(domain);
      let custody = Assets::balance(domain, &treasury);
      let actor = pallet_deos_actors::SovereignIndex::<Runtime>::get(&treasury).unwrap();
      let identity = Actors::actor_identity(actor);
      let fee_sink = actor_fee_sink_account();
      let sink_before = Balances::free_balance(&fee_sink);
      let deposit = crate::configs::governance_config::PayloadAdmissionWitnessDeposit::get();
      let opening_fee = crate::configs::governance_config::ProposalOpeningFee::get();
      prepare_payload_witness(ALICE, domain, kind, payload_hash);
      assert_eq!(
        Governance::payload_admission_witness(payload_hash, (domain, kind)),
        Some(pallet_governance::ProposalPayloadAdmissionWitness {
          domain,
          payload_kind: kind,
          payload_len: len as u32,
          execution_authority: pallet_governance::ProposalExecutionAuthority::DomainTreasury,
          compatibility: pallet_governance::ProposalPayloadCompatibility {
            schema_version: 1,
            runtime_spec_version: Some(crate::VERSION.spec_version),
          },
          depositor: ALICE,
          deposit,
        })
      );
      assert_eq!(Balances::free_balance(ALICE), free_before - deposit);
      assert_eq!(Balances::reserved_balance(ALICE), reserved_before + deposit);
      assert_eq!(Balances::free_balance(&fee_sink), sink_before);
      assert_ok!(Governance::submit_signed_proposal(
        RuntimeOrigin::signed(ALICE),
        domain,
        112,
        pallet_governance::ProposalCadenceMode::Ordinary,
        kind,
        payload_hash,
      ));
      assert_eq!(Governance::proposal_author(domain, 112), Some(ALICE));
      assert_eq!(
        pallet_governance::ProposalMetadataByItem::<Runtime>::get(domain, 112),
        Some(pallet_governance::ProposalMetadata {
          cadence_mode: pallet_governance::ProposalCadenceMode::Ordinary,
          payload_kind: kind,
          payload_hash,
        })
      );
      assert!(Governance::payload_admission_witness(payload_hash, (domain, kind)).is_none());
      assert_eq!(Balances::free_balance(ALICE), free_before - opening_fee);
      assert_eq!(Balances::reserved_balance(ALICE), reserved_before);
      assert_eq!(Balances::free_balance(&fee_sink), sink_before + opening_fee);
      assert!(System::events().iter().any(|record| record.event
        == RuntimeEvent::Governance(pallet_governance::Event::ProposalOpeningFeeCollected {
          domain,
          item_id: 112,
          proposer: ALICE,
          amount: opening_fee,
        })));
      assert_eq!(Balances::total_issuance(), issuance);
      assert_eq!(Assets::total_issuance(domain), asset_issuance);
      assert_eq!(Assets::balance(domain, &treasury), custody);
      assert_eq!(Actors::actor_identity(actor), identity);
      assert_noop!(
        Governance::submit_signed_proposal(
          RuntimeOrigin::signed(ALICE),
          domain,
          113,
          pallet_governance::ProposalCadenceMode::Ordinary,
          kind,
          payload_hash,
        ),
        pallet_governance::Error::<Runtime>::ProposalPreimageWitnessMissing
      );
    });
  }
}

#[test]
fn unanimous_veto_pass_executes_runtime_upgrade_immediately() {
  new_test_ext().execute_with(|| {
    let code_hash = crate::Hash::repeat_byte(21);
    let encoded_payload = StrategicRuntimeUpgradePayload { code_hash }.encode();
    let payload_hash = <Runtime as frame_system::Config>::Hashing::hash(&encoded_payload);
    let veto_asset = primitives::ecosystem::protocol_tokens::VETO_ASSET_ID;
    assert_ok!(Preimage::note_preimage(
      RuntimeOrigin::signed(ALICE),
      encoded_payload,
    ));
    if !<Assets as FungiblesInspect<_>>::asset_exists(veto_asset) {
      assert_ok!(Assets::force_create(
        RuntimeOrigin::root(),
        veto_asset,
        MultiAddress::Id(ALICE),
        true,
        1,
      ));
    }
    assert_ok!(
      <crate::Assets as FungiblesMutate<crate::AccountId>>::mint_into(veto_asset, &ALICE, 100,)
    );
    submit_root_action_proposal(112, payload_hash);
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(ALICE),
      PROTOCOL_GOVERNANCE_DOMAIN,
      112,
      pallet_governance::ProposalVoteKind::Pass,
    ));
    assert_eq!(
      Governance::finalized_proposal_outcome(PROTOCOL_GOVERNANCE_DOMAIN, 112),
      Some(approved_outcome(
        1,
        0,
        pallet_governance::ProposalEnactmentOutcome::Enacted { epoch: 1 },
      ))
    );
    assert_eq!(
      Governance::authorized_runtime_upgrade(),
      Some(pallet_governance::AuthorizedRuntimeUpgrade {
        code_hash,
        check_version: true,
      })
    );
    assert!(System::events().iter().any(|record| {
      record.event
        == RuntimeEvent::Governance(pallet_governance::Event::ProposalUrgentAuthorized {
          domain: PROTOCOL_GOVERNANCE_DOMAIN,
          item_id: 112,
          authorization_epoch: 1,
          pass_weight: pallet_governance::U256::from(100u128),
          total_protection_supply: pallet_governance::U256::from(100u128),
        })
    }));
  });
}

// Every slot is a distinct funded protection voter, including the vector interior.
// No zero-power prepared companions are used.
fn prepare_funded_protection_voter_proposal_with_power(
  item_id: u32,
  code_hash: crate::Hash,
  voter_power: u128,
) -> (Vec<crate::AccountId>, u32) {
  let veto_asset = primitives::ecosystem::protocol_tokens::VETO_ASSET_ID;
  let max = <Runtime as pallet_governance::Config>::MaxWinningVoteAccountsPerCall::get();
  assert!(voter_power > 0);
  let encoded_payload = StrategicRuntimeUpgradePayload { code_hash }.encode();
  let payload_hash = <Runtime as frame_system::Config>::Hashing::hash(&encoded_payload);
  assert_ok!(Preimage::note_preimage(
    RuntimeOrigin::signed(ALICE),
    encoded_payload,
  ));
  if !<Assets as FungiblesInspect<_>>::asset_exists(veto_asset) {
    assert_ok!(Assets::force_create(
      RuntimeOrigin::root(),
      veto_asset,
      MultiAddress::Id(ALICE),
      true,
      1,
    ));
  }
  let voters = (0..max)
    .map(|index| {
      let mut bytes = [0x96; 32];
      bytes[..16].copy_from_slice(b"deos/n256/voter/");
      bytes[28..].copy_from_slice(&index.to_le_bytes());
      crate::AccountId::new(bytes)
    })
    .collect::<Vec<_>>();
  assert_eq!(voters.len(), max as usize);
  for voter in &voters {
    assert_ok!(
      <crate::Assets as FungiblesMutate<crate::AccountId>>::mint_into(
        veto_asset,
        voter,
        voter_power,
      )
    );
  }
  assert_eq!(
    <Assets as FungiblesInspect<_>>::total_issuance(veto_asset),
    voter_power * u128::from(max)
  );
  submit_root_action_proposal(item_id, payload_hash);
  (voters, max)
}

fn prepare_funded_protection_voter_proposal(
  item_id: u32,
  code_hash: crate::Hash,
) -> (Vec<crate::AccountId>, u32) {
  prepare_funded_protection_voter_proposal_with_power(item_id, code_hash, 1)
}

#[test]
#[cfg(not(feature = "runtime-benchmarks"))]
fn governance_first_vote_authenticates_prior_votes_custody_and_lock_absence() {
  use pallet_governance::{
    GovernanceLocks, ParticipationTotalsByAccount, ProposalVoteKind, ProposalVotesByItem,
    VotePowerCustodyByAccount,
  };
  use polkadot_sdk::{
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let domain = PROTOCOL_GOVERNANCE_DOMAIN;
  let item_id = 120u32;
  let code_hash = crate::Hash::repeat_byte(44);
  let lock_id: u32 = primitives::ecosystem::protocol_tokens::VETO_ASSET_ID;
  let mut ext = new_test_ext();
  let voters = ext.execute_with(|| {
    let (voters, _) = prepare_funded_protection_voter_proposal(item_id, code_hash);
    assert!(!ProposalVotesByItem::<Runtime>::contains_key(
      domain, item_id
    ));
    voters
  });
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let key = ProposalVotesByItem::<Runtime>::hashed_key_for(domain, item_id);
  let custody_key = VotePowerCustodyByAccount::<Runtime>::hashed_key_for(&voters[0], lock_id);
  let lock_key = GovernanceLocks::<Runtime>::hashed_key_for(&voters[0]);
  let participation_key =
    ParticipationTotalsByAccount::<Runtime>::hashed_key_for(domain, &voters[0]);
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(voters[0].clone()),
      domain,
      item_id,
      ProposalVoteKind::Pass,
    ));
  });
  ext.execute_with(|| {
    let votes =
      ProposalVotesByItem::<Runtime>::get(domain, item_id).expect("first vote creates votes");
    assert_eq!(votes.passes.len(), 1);
    assert!(VotePowerCustodyByAccount::<Runtime>::contains_key(
      &voters[0], lock_id
    ));
    assert!(GovernanceLocks::<Runtime>::contains_key(&voters[0]));
    assert!(ParticipationTotalsByAccount::<Runtime>::contains_key(
      domain, &voters[0]
    ));
  });
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  assert_eq!(
    read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &key, None, None).unwrap(),
    None
  );
  assert_eq!(
    read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &custody_key, None, None).unwrap(),
    None
  );
  assert_eq!(
    read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &lock_key, None, None).unwrap(),
    None
  );
  assert_eq!(
    read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &participation_key, None, None)
      .unwrap(),
    None
  );
}

#[test]
#[cfg(not(feature = "runtime-benchmarks"))]
fn governance_first_ordinary_aye_vote_authenticates_prior_vote_custody_lock_and_participation_absence()
 {
  use pallet_governance::{
    GovernanceLocks, ParticipationTotalsByAccount, ProposalCadenceMode, ProposalPayloadKind,
    ProposalVoteKind, ProposalVotesByItem, VotePowerCustodyByAccount,
  };
  use polkadot_sdk::{
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let domain = 0u32;
  let item_id = 151u32;
  let mut ext = new_test_ext();
  let receipt = ext.execute_with(|| {
    assert_ok!(create_test_asset(0, &ALICE));
    assert_ok!(Staking::register_staking_asset(RuntimeOrigin::root(), 0));
    assert_ok!(mint_tokens(0, &ALICE, &BOB, 1100));
    assert_ok!(Staking::stake(RuntimeOrigin::signed(BOB), 0, 1000));
    Governance::on_initialize(1);
    let hash = note_advisory_preimage(ALICE, b"first ordinary aye");
    prepare_payload_witness(BOB, domain, ProposalPayloadKind::Intent, hash);
    assert_ok!(Governance::submit_signed_proposal(
      RuntimeOrigin::signed(BOB),
      domain,
      item_id,
      ProposalCadenceMode::Ordinary,
      ProposalPayloadKind::Intent,
      hash,
    ));
    let timing = Governance::proposal_timing(domain, item_id).expect("signed proposal has timing");
    System::set_block_number(timing.effective_primary_open_epoch);
    assert!(!ProposalVotesByItem::<Runtime>::contains_key(
      domain, item_id
    ));
    assert!(!GovernanceLocks::<Runtime>::contains_key(&BOB));
    assert!(!ParticipationTotalsByAccount::<Runtime>::contains_key(
      domain, &BOB
    ));
    let receipt = Staking::staked_asset_id(0).expect("receipt asset exists");
    assert!(!VotePowerCustodyByAccount::<Runtime>::contains_key(
      &BOB, receipt
    ));
    receipt
  });
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let votes_key = ProposalVotesByItem::<Runtime>::hashed_key_for(domain, item_id);
  let custody_key = VotePowerCustodyByAccount::<Runtime>::hashed_key_for(&BOB, receipt);
  let lock_key = GovernanceLocks::<Runtime>::hashed_key_for(&BOB);
  let participation_key = ParticipationTotalsByAccount::<Runtime>::hashed_key_for(domain, &BOB);
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(BOB),
      domain,
      item_id,
      ProposalVoteKind::Aye,
    ));
  });
  ext.execute_with(|| {
    assert_eq!(
      ProposalVotesByItem::<Runtime>::get(domain, item_id)
        .expect("votes exist")
        .ayes
        .len(),
      1
    );
    assert!(VotePowerCustodyByAccount::<Runtime>::contains_key(
      &BOB, receipt
    ));
    assert!(GovernanceLocks::<Runtime>::contains_key(&BOB));
    assert_eq!(
      ParticipationTotalsByAccount::<Runtime>::get(domain, &BOB).total_participations,
      1
    );
  });
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  let read = |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
  assert_eq!(read(&votes_key).unwrap(), None);
  assert_eq!(read(&custody_key).unwrap(), None);
  assert_eq!(read(&lock_key).unwrap(), None);
  assert_eq!(read(&participation_key).unwrap(), None);
}

#[test]
#[cfg(not(feature = "runtime-benchmarks"))]
fn governance_force_resolve_winning_vote_inserts_primary_option_with_prior_absence() {
  use codec::Encode;
  use pallet_governance::{
    ActiveProposalIdsByDomain, ParticipationTotalsByAccount, ProposalAuthorsByItem,
    ProposalCadenceMode, ProposalMaturityReservedAt, ProposalPayloadKind,
    ProposalPrimaryTrackOption, ProposalVoteKind, ProposalVotesByItem,
    ProposalWinningPrimaryOptionByItem, WinningVoteResolutionWindows, WinningVoteWindows,
  };
  use polkadot_sdk::{
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let domain = 0u32;
  let item_id = 140u32;
  let mut ext = new_test_ext();
  let (old_votes, old_active, old_author, old_reservation, old_participation) =
    ext.execute_with(|| {
      assert_ok!(create_test_asset(0, &ALICE));
      assert_ok!(Staking::register_staking_asset(RuntimeOrigin::root(), 0));
      assert_ok!(mint_tokens(0, &ALICE, &BOB, 1100));
      assert_ok!(Staking::stake(RuntimeOrigin::signed(BOB), 0, 1000));
      Governance::on_initialize(1);
      let hash = note_advisory_preimage(ALICE, b"winning primary option");
      prepare_payload_witness(BOB, domain, ProposalPayloadKind::Intent, hash);
      assert_ok!(Governance::submit_signed_proposal(
        RuntimeOrigin::signed(BOB),
        domain,
        item_id,
        ProposalCadenceMode::Ordinary,
        ProposalPayloadKind::Intent,
        hash,
      ));
      let timing =
        Governance::proposal_timing(domain, item_id).expect("signed proposal has timing");
      System::set_block_number(timing.effective_primary_open_epoch);
      assert_ok!(Governance::cast_vote(
        RuntimeOrigin::signed(BOB),
        domain,
        item_id,
        ProposalVoteKind::Aye,
      ));
      assert!(!ProposalWinningPrimaryOptionByItem::<Runtime>::contains_key(domain, item_id));
      assert!(!WinningVoteResolutionWindows::<Runtime>::contains_key(
        domain
      ));
      assert!(!WinningVoteWindows::<Runtime>::contains_key(domain, &BOB));
      (
        ProposalVotesByItem::<Runtime>::get(domain, item_id)
          .expect("cast Aye ballot exists")
          .encode(),
        ActiveProposalIdsByDomain::<Runtime>::get(domain).encode(),
        ProposalAuthorsByItem::<Runtime>::get(domain, item_id)
          .expect("proposal author")
          .encode(),
        ProposalMaturityReservedAt::<Runtime>::get(domain, item_id)
          .expect("maturity reservation")
          .encode(),
        ParticipationTotalsByAccount::<Runtime>::get(domain, &BOB).encode(),
      )
    });
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let votes_key = ProposalVotesByItem::<Runtime>::hashed_key_for(domain, item_id);
  let active_key = ActiveProposalIdsByDomain::<Runtime>::hashed_key_for(domain);
  let author_key = ProposalAuthorsByItem::<Runtime>::hashed_key_for(domain, item_id);
  let reservation_key = ProposalMaturityReservedAt::<Runtime>::hashed_key_for(domain, item_id);
  let winning_option_key =
    ProposalWinningPrimaryOptionByItem::<Runtime>::hashed_key_for(domain, item_id);
  let participation_key = ParticipationTotalsByAccount::<Runtime>::hashed_key_for(domain, &BOB);
  let resolution_window_key = WinningVoteResolutionWindows::<Runtime>::hashed_key_for(domain);
  let winning_window_key = WinningVoteWindows::<Runtime>::hashed_key_for(domain, &BOB);
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    assert_ok!(Governance::force_resolve_proposal_from_votes(
      RuntimeOrigin::root(),
      domain,
      item_id,
    ));
  });
  ext.execute_with(|| {
    assert_eq!(
      ProposalWinningPrimaryOptionByItem::<Runtime>::get(domain, item_id),
      Some(ProposalPrimaryTrackOption::Aye)
    );
    assert!(!ActiveProposalIdsByDomain::<Runtime>::get(domain).contains(&item_id));
    assert!(!ProposalAuthorsByItem::<Runtime>::contains_key(
      domain, item_id
    ));
    assert!(!ProposalMaturityReservedAt::<Runtime>::contains_key(
      domain, item_id
    ));
    assert!(WinningVoteResolutionWindows::<Runtime>::contains_key(
      domain
    ));
    assert!(WinningVoteWindows::<Runtime>::contains_key(domain, &BOB));
    let participation = ParticipationTotalsByAccount::<Runtime>::get(domain, &BOB);
    assert_eq!(participation.total_participations, 1);
    assert_eq!(participation.winning_participations, 1);
    assert_ne!(participation.encode(), old_participation);
  });
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  let read = |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
  assert_eq!(read(&winning_option_key).unwrap(), None);
  assert_eq!(read(&votes_key).unwrap(), Some(old_votes));
  assert_eq!(read(&active_key).unwrap(), Some(old_active));
  assert_eq!(read(&author_key).unwrap(), Some(old_author));
  assert_eq!(read(&reservation_key).unwrap(), Some(old_reservation));
  assert_eq!(read(&participation_key).unwrap(), Some(old_participation));
  assert_eq!(read(&resolution_window_key).unwrap(), None);
  assert_eq!(read(&winning_window_key).unwrap(), None);
}

#[test]
#[cfg(not(feature = "runtime-benchmarks"))]
fn governance_reject_blindly_removes_proposal_votes_gap() {
  use pallet_governance::{ProposalVoteKind, ProposalVotesByItem};
  use polkadot_sdk::{
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let domain = PROTOCOL_GOVERNANCE_DOMAIN;
  let item_id = 125u32;
  let code_hash = crate::Hash::repeat_byte(47);
  let mut ext = new_test_ext();
  ext.execute_with(|| {
    let (voters, _) = prepare_funded_protection_voter_proposal(item_id, code_hash);
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(voters[0].clone()),
      domain,
      item_id,
      ProposalVoteKind::Pass,
    ));
    assert!(ProposalVotesByItem::<Runtime>::get(domain, item_id).is_some());
  });
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let key = ProposalVotesByItem::<Runtime>::hashed_key_for(domain, item_id);
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    assert_ok!(Governance::reject_proposal(
      RuntimeOrigin::root(),
      domain,
      item_id,
    ));
  });
  ext.execute_with(|| {
    assert!(!ProposalVotesByItem::<Runtime>::contains_key(
      domain, item_id
    ));
  });
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  assert!(read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &key, None, None).is_err());
}

#[test]
#[cfg(not(feature = "runtime-benchmarks"))]
fn governance_cast_vote_proves_original_proposal_votes_domain() {
  use pallet_governance::{ProposalVoteKind, ProposalVotesByItem};
  use polkadot_sdk::{
    frame_support::traits::StorageInfoTrait,
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let domain = PROTOCOL_GOVERNANCE_DOMAIN;
  let item_id = 117u32;
  let code_hash = crate::Hash::repeat_byte(41);
  let mut ext = new_test_ext();
  let (voters, old_votes) = ext.execute_with(|| {
    let (voters, _) = prepare_funded_protection_voter_proposal(item_id, code_hash);
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(voters[0].clone()),
      domain,
      item_id,
      ProposalVoteKind::Pass,
    ));
    let votes = ProposalVotesByItem::<Runtime>::get(domain, item_id)
      .expect("proposal votes exist")
      .encode();
    (voters, votes)
  });
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let key = ProposalVotesByItem::<Runtime>::hashed_key_for(domain, item_id);
  let info = <crate::AllPalletsWithSystem as StorageInfoTrait>::storage_info();
  let votes_info = info
    .iter()
    .find(|info| info.pallet_name == b"Governance" && info.storage_name == b"ProposalVotesByItem")
    .expect("Governance.ProposalVotesByItem storage info is declared");
  assert_eq!(votes_info.max_size, Some(171_574));
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(voters[1].clone()),
      domain,
      item_id,
      ProposalVoteKind::Pass,
    ));
  });
  ext.execute_with(|| {
    let votes =
      ProposalVotesByItem::<Runtime>::get(domain, item_id).expect("updated proposal votes");
    assert_ne!(votes.encode(), old_votes);
    assert_eq!(votes.passes.len(), 2);
  });
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  assert_eq!(
    read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &key, None, None).unwrap(),
    Some(old_votes)
  );
}

#[test]
#[cfg(not(feature = "runtime-benchmarks"))]
fn governance_pass_to_veto_replacement_proves_original_proposal_votes_domain() {
  use pallet_governance::{
    GovernanceLocks, ProposalVoteKind, ProposalVotesByItem, VotePowerCustodyByAccount,
  };
  use polkadot_sdk::{
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let domain = PROTOCOL_GOVERNANCE_DOMAIN;
  let item_id = 117u32;
  let code_hash = crate::Hash::repeat_byte(41);
  let lock_id: u32 = primitives::ecosystem::protocol_tokens::VETO_ASSET_ID;
  let mut ext = new_test_ext();
  let (voters, old_votes, old_custody, old_lock) = ext.execute_with(|| {
    let (voters, _) = prepare_funded_protection_voter_proposal(item_id, code_hash);
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(voters[0].clone()),
      domain,
      item_id,
      ProposalVoteKind::Pass,
    ));
    let votes = ProposalVotesByItem::<Runtime>::get(domain, item_id).expect("proposal votes exist");
    assert_eq!(votes.passes.len(), 1);
    assert!(votes.vetoes.is_empty());
    let custody = VotePowerCustodyByAccount::<Runtime>::get(&voters[0], lock_id)
      .expect("custody position")
      .encode();
    let lock = GovernanceLocks::<Runtime>::get(&voters[0])
      .expect("governance lock")
      .encode();
    (voters, votes.encode(), custody, lock)
  });
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let key = ProposalVotesByItem::<Runtime>::hashed_key_for(domain, item_id);
  let custody_key = VotePowerCustodyByAccount::<Runtime>::hashed_key_for(&voters[0], lock_id);
  let lock_key = GovernanceLocks::<Runtime>::hashed_key_for(&voters[0]);
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(voters[0].clone()),
      domain,
      item_id,
      ProposalVoteKind::Veto,
    ));
  });
  ext.execute_with(|| {
    let votes =
      ProposalVotesByItem::<Runtime>::get(domain, item_id).expect("replaced proposal votes");
    assert!(votes.passes.is_empty());
    assert_eq!(votes.vetoes.len(), 1);
    assert_ne!(votes.encode(), old_votes);
  });
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  let read = |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
  assert_eq!(read(&key).unwrap(), Some(old_votes));
  assert_eq!(read(&custody_key).unwrap(), Some(old_custody));
  assert_eq!(read(&lock_key).unwrap(), Some(old_lock));
}

#[test]
#[cfg(not(feature = "runtime-benchmarks"))]
fn governance_veto_to_pass_replacement_proves_original_proposal_votes_domain() {
  use pallet_governance::{
    GovernanceLocks, ProposalVoteKind, ProposalVotesByItem, VotePowerCustodyByAccount,
  };
  use polkadot_sdk::{
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let domain = PROTOCOL_GOVERNANCE_DOMAIN;
  let item_id = 118u32;
  let code_hash = crate::Hash::repeat_byte(42);
  let lock_id: u32 = primitives::ecosystem::protocol_tokens::VETO_ASSET_ID;
  let mut ext = new_test_ext();
  let (voters, old_votes, old_custody, old_lock) = ext.execute_with(|| {
    let (voters, _) = prepare_funded_protection_voter_proposal(item_id, code_hash);
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(voters[0].clone()),
      domain,
      item_id,
      ProposalVoteKind::Veto,
    ));
    let votes = ProposalVotesByItem::<Runtime>::get(domain, item_id).expect("proposal votes exist");
    assert_eq!(votes.vetoes.len(), 1);
    assert!(votes.passes.is_empty());
    let custody = VotePowerCustodyByAccount::<Runtime>::get(&voters[0], lock_id)
      .expect("custody position")
      .encode();
    let lock = GovernanceLocks::<Runtime>::get(&voters[0])
      .expect("governance lock")
      .encode();
    (voters, votes.encode(), custody, lock)
  });
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let key = ProposalVotesByItem::<Runtime>::hashed_key_for(domain, item_id);
  let custody_key = VotePowerCustodyByAccount::<Runtime>::hashed_key_for(&voters[0], lock_id);
  let lock_key = GovernanceLocks::<Runtime>::hashed_key_for(&voters[0]);
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(voters[0].clone()),
      domain,
      item_id,
      ProposalVoteKind::Pass,
    ));
  });
  ext.execute_with(|| {
    let votes =
      ProposalVotesByItem::<Runtime>::get(domain, item_id).expect("replaced proposal votes");
    assert!(votes.vetoes.is_empty());
    assert_eq!(votes.passes.len(), 1);
    assert_ne!(votes.encode(), old_votes);
  });
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  let read = |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
  assert_eq!(read(&key).unwrap(), Some(old_votes));
  assert_eq!(read(&custody_key).unwrap(), Some(old_custody));
  assert_eq!(read(&lock_key).unwrap(), Some(old_lock));
}

#[test]
#[cfg(not(feature = "runtime-benchmarks"))]
fn governance_first_submit_authenticates_prior_index_bucket_and_authorship_absence() {
  use pallet_governance::{
    ActiveProposalIdsByDomain, ProposalAuthorshipTotalsByAccount, ProposalMaturityBuckets,
  };
  use polkadot_sdk::{
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let domain = PROTOCOL_GOVERNANCE_DOMAIN;
  let item_id = 121u32;
  let encoded_payload = StrategicRuntimeUpgradePayload {
    code_hash: crate::Hash::repeat_byte(46),
  }
  .encode();
  let payload_hash = <Runtime as frame_system::Config>::Hashing::hash(&encoded_payload);
  let mut ext = new_test_ext();
  ext.execute_with(|| {
    assert_ok!(Preimage::note_preimage(
      RuntimeOrigin::signed(ALICE),
      encoded_payload
    ));
  });
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    submit_root_action_proposal(item_id, payload_hash);
  });
  let maturity_epoch = ext.execute_with(|| {
    assert!(ActiveProposalIdsByDomain::<Runtime>::get(domain).contains(&item_id));
    assert!(ProposalAuthorshipTotalsByAccount::<Runtime>::contains_key(
      domain, &ALICE
    ));
    Governance::proposal_scheduled_maturity_epoch(domain, item_id)
      .expect("first proposal has a maturity epoch")
  });
  let active_key = ActiveProposalIdsByDomain::<Runtime>::hashed_key_for(domain);
  let maturity_key = ProposalMaturityBuckets::<Runtime>::hashed_key_for(maturity_epoch);
  let authorship_key = ProposalAuthorshipTotalsByAccount::<Runtime>::hashed_key_for(domain, &ALICE);
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  let read = |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
  assert_eq!(read(&active_key).unwrap(), None);
  assert_eq!(read(&maturity_key).unwrap(), None);
  assert_eq!(read(&authorship_key).unwrap(), None);
}

#[test]
#[cfg(not(feature = "runtime-benchmarks"))]
fn governance_submit_proposal_proves_original_active_and_maturity_domains() {
  use pallet_governance::{
    ActiveProposalIdsByDomain, ProposalAuthorshipTotalsByAccount, ProposalMaturityBuckets,
    ProposalMetadataByItem,
  };
  use polkadot_sdk::{
    frame_support::traits::StorageInfoTrait,
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let domain = PROTOCOL_GOVERNANCE_DOMAIN;
  let first_item = 118u32;
  let second_item = 119u32;
  let first_hash = crate::Hash::repeat_byte(42);
  let second_hash = crate::Hash::repeat_byte(43);
  let mut ext = new_test_ext();
  let (maturity_epoch, old_active_ids, old_maturity_bucket, old_authorship) =
    ext.execute_with(|| {
      let _ = prepare_funded_protection_voter_proposal(first_item, first_hash);
      let maturity_epoch =
        Governance::proposal_scheduled_maturity_epoch(domain, first_item).unwrap();
      (
        maturity_epoch,
        ActiveProposalIdsByDomain::<Runtime>::get(domain).encode(),
        ProposalMaturityBuckets::<Runtime>::get(maturity_epoch).encode(),
        ProposalAuthorshipTotalsByAccount::<Runtime>::get(domain, &ALICE).encode(),
      )
    });
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let active_key = ActiveProposalIdsByDomain::<Runtime>::hashed_key_for(domain);
  let maturity_key = ProposalMaturityBuckets::<Runtime>::hashed_key_for(maturity_epoch);
  let authorship_key = ProposalAuthorshipTotalsByAccount::<Runtime>::hashed_key_for(domain, &ALICE);
  let metadata_key = ProposalMetadataByItem::<Runtime>::hashed_key_for(domain, second_item);
  assert_eq!((active_key.len(), maturity_key.len()), (52, 52));
  let info = <crate::AllPalletsWithSystem as StorageInfoTrait>::storage_info();
  for name in [
    b"ActiveProposalIdsByDomain".as_slice(),
    b"ProposalMaturityBuckets",
  ] {
    assert!(
      info
        .iter()
        .any(|info| { info.pallet_name == b"Governance" && info.storage_name == name })
    );
  }
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    let encoded_payload = StrategicRuntimeUpgradePayload {
      code_hash: second_hash,
    }
    .encode();
    let payload_hash = <Runtime as frame_system::Config>::Hashing::hash(&encoded_payload);
    assert_ok!(Preimage::note_preimage(
      RuntimeOrigin::signed(ALICE),
      encoded_payload
    ));
    submit_root_action_proposal(second_item, payload_hash);
  });
  ext.execute_with(|| {
    assert_ne!(
      ActiveProposalIdsByDomain::<Runtime>::get(domain).encode(),
      old_active_ids
    );
    assert_ne!(
      ProposalMaturityBuckets::<Runtime>::get(maturity_epoch).encode(),
      old_maturity_bucket
    );
    assert_ne!(
      ProposalAuthorshipTotalsByAccount::<Runtime>::get(domain, &ALICE).encode(),
      old_authorship
    );
    assert!(ProposalMetadataByItem::<Runtime>::contains_key(
      domain,
      second_item
    ));
  });
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  let read =
    |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None).unwrap();
  assert_eq!(read(&active_key), Some(old_active_ids));
  assert_eq!(read(&maturity_key), Some(old_maturity_bucket));
  assert_eq!(read(&authorship_key), Some(old_authorship));
  assert!(
    read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &metadata_key, None, None).is_err()
  );
}

#[test]
#[cfg(not(feature = "runtime-benchmarks"))]
fn governance_first_payload_witness_authenticates_prior_absence() {
  use pallet_governance::{PayloadAdmissionWitnesses, ProposalPayloadKind};
  use polkadot_sdk::{
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let domain = 0u32;
  let mut ext = new_test_ext();
  let (payload_hash, old_bob_account) = ext.execute_with(|| {
    let hash = note_advisory_preimage(ALICE, b"first witness");
    assert!(!PayloadAdmissionWitnesses::<Runtime>::contains_key(
      hash,
      (domain, ProposalPayloadKind::Intent),
    ));
    (hash, System::account(&BOB).encode())
  });
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let key = PayloadAdmissionWitnesses::<Runtime>::hashed_key_for(
    payload_hash,
    (domain, ProposalPayloadKind::Intent),
  );
  let bob_account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&BOB);
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    prepare_payload_witness(BOB, domain, ProposalPayloadKind::Intent, payload_hash);
  });
  ext.execute_with(|| {
    assert!(PayloadAdmissionWitnesses::<Runtime>::contains_key(
      payload_hash,
      (domain, ProposalPayloadKind::Intent),
    ));
    assert_ne!(System::account(&BOB).encode(), old_bob_account);
  });
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  assert_eq!(
    read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &key, None, None).unwrap(),
    None
  );
  assert_eq!(
    read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &bob_account_key, None, None).unwrap(),
    Some(old_bob_account)
  );
}

#[test]
#[cfg(not(feature = "runtime-benchmarks"))]
fn governance_prepare_witness_proves_original_payload_admission_witness_domain() {
  use pallet_governance::{PayloadAdmissionWitnesses, ProposalPayloadKind};
  use polkadot_sdk::{
    frame_support::traits::StorageInfoTrait,
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let domain = 0u32;
  let mut ext = new_test_ext();
  let (payload_hash, old_witness, old_alice_account, old_bob_account) = ext.execute_with(|| {
    let hash = note_advisory_preimage(ALICE, b"witness replacement");
    prepare_payload_witness(BOB, domain, ProposalPayloadKind::Intent, hash);
    let witness =
      Governance::payload_admission_witness(hash, (domain, ProposalPayloadKind::Intent))
        .expect("payload witness exists")
        .encode();
    (
      hash,
      witness,
      System::account(&ALICE).encode(),
      System::account(&BOB).encode(),
    )
  });
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let key = PayloadAdmissionWitnesses::<Runtime>::hashed_key_for(
    payload_hash,
    (domain, ProposalPayloadKind::Intent),
  );
  let alice_account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&ALICE);
  let bob_account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&BOB);
  let info = <crate::AllPalletsWithSystem as StorageInfoTrait>::storage_info();
  let witness_info = info
    .iter()
    .find(|info| {
      info.pallet_name == b"Governance" && info.storage_name == b"PayloadAdmissionWitnesses"
    })
    .expect("Governance.PayloadAdmissionWitnesses storage info is declared");
  assert_eq!(witness_info.max_size, Some(134));
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    prepare_payload_witness(ALICE, domain, ProposalPayloadKind::Intent, payload_hash);
  });
  ext.execute_with(|| {
    let witness =
      Governance::payload_admission_witness(payload_hash, (domain, ProposalPayloadKind::Intent))
        .expect("replacement payload witness exists");
    assert_eq!(witness.depositor, ALICE);
    assert_ne!(witness.encode(), old_witness);
    assert_ne!(System::account(&ALICE).encode(), old_alice_account);
    assert_ne!(System::account(&BOB).encode(), old_bob_account);
  });
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  let read = |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
  assert_eq!(read(&key).unwrap(), Some(old_witness));
  assert_eq!(read(&alice_account_key).unwrap(), Some(old_alice_account));
  assert_eq!(read(&bob_account_key).unwrap(), Some(old_bob_account));
}

#[test]
#[cfg(not(feature = "runtime-benchmarks"))]
fn governance_second_proposal_vote_proves_original_custody_position_domain() {
  use codec::Encode;
  use pallet_governance::{
    GovernanceLocks, ParticipationTotalsByAccount, ProposalVoteKind, VotePowerCustodyByAccount,
  };
  use polkadot_sdk::{
    frame_support::traits::StorageInfoTrait,
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let domain = PROTOCOL_GOVERNANCE_DOMAIN;
  let item_id = 130u32;
  let second_item = 131u32;
  let code_hash = crate::Hash::repeat_byte(45);
  let mut ext = new_test_ext();
  let (voter, lock_id, old_position, old_lock, old_participation) = ext.execute_with(|| {
    let (voters, _) = prepare_funded_protection_voter_proposal(item_id, code_hash);
    let voter = voters[0].clone();
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(voter.clone()),
      domain,
      item_id,
      ProposalVoteKind::Pass,
    ));
    let lock_id: u32 = primitives::ecosystem::protocol_tokens::VETO_ASSET_ID;
    let position = VotePowerCustodyByAccount::<Runtime>::get(&voter, lock_id)
      .expect("custody position exists")
      .encode();
    let old_lock = GovernanceLocks::<Runtime>::get(&voter)
      .expect("governance lock exists")
      .encode();
    let old_participation =
      ParticipationTotalsByAccount::<Runtime>::get(domain, &voter).encode();
    assert_ok!(
      <Assets as polkadot_sdk::frame_support::traits::fungibles::Mutate<crate::AccountId>>::mint_into(
        lock_id, &voter, 1
      )
    );
    let second_payload = StrategicRuntimeUpgradePayload {
      code_hash: crate::Hash::repeat_byte(46),
    }
    .encode();
    let second_hash = <Runtime as polkadot_sdk::frame_system::Config>::Hashing::hash(&second_payload);
    assert_ok!(Preimage::note_preimage(
      RuntimeOrigin::signed(ALICE),
      second_payload
    ));
    submit_root_action_proposal(second_item, second_hash);
    (voter, lock_id, position, old_lock, old_participation)
  });
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let key = VotePowerCustodyByAccount::<Runtime>::hashed_key_for(&voter, lock_id);
  let lock_key = GovernanceLocks::<Runtime>::hashed_key_for(&voter);
  let participation_key = ParticipationTotalsByAccount::<Runtime>::hashed_key_for(domain, &voter);
  assert_eq!(key.len(), 100);
  let info = <crate::AllPalletsWithSystem as StorageInfoTrait>::storage_info();
  let custody_info = info
    .iter()
    .find(|info| {
      info.pallet_name == b"Governance" && info.storage_name == b"VotePowerCustodyByAccount"
    })
    .expect("Governance.VotePowerCustodyByAccount storage info is declared");
  assert_eq!(custody_info.max_size, Some(88));
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(voter.clone()),
      domain,
      second_item,
      ProposalVoteKind::Pass,
    ));
  });
  ext.execute_with(|| {
    let position =
      VotePowerCustodyByAccount::<Runtime>::get(&voter, lock_id).expect("updated custody position");
    assert_eq!(position.amount, 2);
    assert_eq!(
      GovernanceLocks::<Runtime>::get(&voter)
        .expect("governance lock exists")
        .encode(),
      old_lock
    );
    let participation = ParticipationTotalsByAccount::<Runtime>::get(domain, &voter);
    assert_eq!(participation.total_participations, 2);
    assert_ne!(participation.encode(), old_participation);
  });
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  assert_eq!(
    read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &key, None, None).unwrap(),
    Some(old_position)
  );
  assert_eq!(
    read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &lock_key, None, None).unwrap(),
    Some(old_lock)
  );
  assert_eq!(
    read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &participation_key, None, None)
      .unwrap(),
    Some(old_participation)
  );
}

#[test]
#[cfg(not(feature = "runtime-benchmarks"))]
fn governance_unlock_vote_power_proves_original_custody_position_domain() {
  use crate::configs::governance_config::governance_vote_power_custody_account;
  use crate::pallet_assets::Account as AssetAccount;
  use codec::Encode;
  use pallet_governance::{VotePowerCustodyByAccount, VotePowerCustodyPosition};
  use polkadot_sdk::{
    frame_support::traits::StorageInfoTrait,
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let asset = 901_225u32;
  let amount = 100u128;
  let custody = governance_vote_power_custody_account();
  let mut ext = new_test_ext();
  let (old_position, old_custody_holding) = ext.execute_with(|| {
    assert_ok!(create_test_asset(asset, &ALICE));
    assert_ok!(mint_tokens(asset, &ALICE, &custody, amount));
    VotePowerCustodyByAccount::<Runtime>::insert(
      &BOB,
      asset,
      VotePowerCustodyPosition {
        amount,
        lock_until: 0,
      },
    );
    assert!(!AssetAccount::<Runtime>::contains_key(asset, &BOB));
    (
      VotePowerCustodyByAccount::<Runtime>::get(&BOB, asset)
        .expect("custody position")
        .encode(),
      AssetAccount::<Runtime>::get(asset, &custody)
        .expect("custody asset account")
        .encode(),
    )
  });
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let key = VotePowerCustodyByAccount::<Runtime>::hashed_key_for(&BOB, asset);
  let custody_account_key = AssetAccount::<Runtime>::hashed_key_for(asset, &custody);
  let bob_account_key = AssetAccount::<Runtime>::hashed_key_for(asset, &BOB);
  assert_eq!(key.len(), 100);
  let info = <crate::AllPalletsWithSystem as StorageInfoTrait>::storage_info();
  let custody_info = info
    .iter()
    .find(|info| {
      info.pallet_name == b"Governance" && info.storage_name == b"VotePowerCustodyByAccount"
    })
    .expect("Governance.VotePowerCustodyByAccount storage info is declared");
  assert_eq!(custody_info.max_size, Some(88));
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    assert_ok!(Governance::unlock_vote_power(
      RuntimeOrigin::signed(BOB),
      asset,
    ));
  });
  ext.execute_with(|| {
    assert!(VotePowerCustodyByAccount::<Runtime>::get(&BOB, asset).is_none());
    assert_eq!(Assets::balance(asset, &BOB), amount);
    assert_eq!(Assets::balance(asset, &custody), 0);
  });
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  assert_eq!(
    read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &key, None, None).unwrap(),
    Some(old_position)
  );
  assert_eq!(
    read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &custody_account_key, None, None)
      .unwrap(),
    Some(old_custody_holding)
  );
  assert_eq!(
    read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, &bob_account_key, None, None).unwrap(),
    None
  );
}

#[test]
#[cfg(not(feature = "runtime-benchmarks"))]
fn governance_first_signed_submission_proves_original_witness_and_absent_index_domains() {
  use pallet_governance::{
    ActiveProposalIdsByDomain, PayloadAdmissionWitnesses, ProposalAuthorshipTotalsByAccount,
    ProposalCadenceMode, ProposalMaturityBuckets, ProposalPayloadKind,
  };
  use polkadot_sdk::{
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let domain = 0u32;
  let item_id = 122u32;
  let mut ext = new_test_ext();
  let (payload_hash, old_witness) = ext.execute_with(|| {
    assert_ok!(create_test_asset(0, &ALICE));
    assert_ok!(Staking::register_staking_asset(RuntimeOrigin::root(), 0));
    assert_ok!(mint_tokens(0, &ALICE, &BOB, 1100));
    assert_ok!(Staking::stake(RuntimeOrigin::signed(BOB), 0, 1000));
    Governance::on_initialize(1);
    let hash = note_advisory_preimage(ALICE, b"first signed proposal");
    prepare_payload_witness(BOB, domain, ProposalPayloadKind::Intent, hash);
    let witness =
      Governance::payload_admission_witness(hash, (domain, ProposalPayloadKind::Intent))
        .expect("payload witness exists")
        .encode();
    (hash, witness)
  });
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let witness_key = PayloadAdmissionWitnesses::<Runtime>::hashed_key_for(
    payload_hash,
    (domain, ProposalPayloadKind::Intent),
  );
  let active_key = ActiveProposalIdsByDomain::<Runtime>::hashed_key_for(domain);
  let authorship_key = ProposalAuthorshipTotalsByAccount::<Runtime>::hashed_key_for(domain, &BOB);
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    assert_ok!(Governance::submit_signed_proposal(
      RuntimeOrigin::signed(BOB),
      domain,
      item_id,
      ProposalCadenceMode::Ordinary,
      ProposalPayloadKind::Intent,
      payload_hash,
    ));
  });
  let maturity_epoch = ext.execute_with(|| {
    assert!(ActiveProposalIdsByDomain::<Runtime>::contains_key(domain));
    assert!(ProposalAuthorshipTotalsByAccount::<Runtime>::contains_key(
      domain, &BOB
    ));
    assert!(!PayloadAdmissionWitnesses::<Runtime>::contains_key(
      payload_hash,
      (domain, ProposalPayloadKind::Intent),
    ));
    Governance::proposal_scheduled_maturity_epoch(domain, item_id)
      .expect("signed proposal has maturity epoch")
  });
  let maturity_key = ProposalMaturityBuckets::<Runtime>::hashed_key_for(maturity_epoch);
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  let read = |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
  assert_eq!(read(&witness_key).unwrap(), Some(old_witness));
  assert_eq!(read(&active_key).unwrap(), None);
  assert_eq!(read(&maturity_key).unwrap(), None);
  assert_eq!(read(&authorship_key).unwrap(), None);
}

#[test]
#[cfg(not(feature = "runtime-benchmarks"))]
fn governance_signed_submission_proves_original_payload_witness_removal() {
  use pallet_governance::{PayloadAdmissionWitnesses, ProposalCadenceMode, ProposalPayloadKind};
  use polkadot_sdk::{
    frame_support::traits::StorageInfoTrait,
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let domain = 0u32;
  let item_id = 120u32;
  let mut ext = new_test_ext();
  let (payload_hash, old_witness, old_bob_account, old_fee_sink_account) = ext.execute_with(|| {
    assert_ok!(create_test_asset(0, &ALICE));
    assert_ok!(Staking::register_staking_asset(RuntimeOrigin::root(), 0));
    assert_ok!(mint_tokens(0, &ALICE, &BOB, 1100));
    assert_ok!(Staking::stake(RuntimeOrigin::signed(BOB), 0, 1000));
    Governance::on_initialize(1);
    let hash = note_advisory_preimage(ALICE, b"witness removal");
    prepare_payload_witness(BOB, domain, ProposalPayloadKind::Intent, hash);
    let witness =
      Governance::payload_admission_witness(hash, (domain, ProposalPayloadKind::Intent))
        .expect("payload witness exists")
        .encode();
    (
      hash,
      witness,
      System::account(&BOB).encode(),
      System::account(&actor_fee_sink_account()).encode(),
    )
  });
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let key = PayloadAdmissionWitnesses::<Runtime>::hashed_key_for(
    payload_hash,
    (domain, ProposalPayloadKind::Intent),
  );
  let bob_account_key = polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&BOB);
  let fee_sink_account_key =
    polkadot_sdk::frame_system::Account::<Runtime>::hashed_key_for(&actor_fee_sink_account());
  let info = <crate::AllPalletsWithSystem as StorageInfoTrait>::storage_info();
  let witness_info = info
    .iter()
    .find(|info| {
      info.pallet_name == b"Governance" && info.storage_name == b"PayloadAdmissionWitnesses"
    })
    .expect("Governance.PayloadAdmissionWitnesses storage info is declared");
  assert_eq!(witness_info.max_size, Some(134));
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    assert_ok!(Governance::submit_signed_proposal(
      RuntimeOrigin::signed(BOB),
      domain,
      item_id,
      ProposalCadenceMode::Ordinary,
      ProposalPayloadKind::Intent,
      payload_hash,
    ));
  });
  ext.execute_with(|| {
    assert!(
      Governance::payload_admission_witness(payload_hash, (domain, ProposalPayloadKind::Intent))
        .is_none()
    );
    assert_ne!(System::account(&BOB).encode(), old_bob_account);
    assert_ne!(
      System::account(&actor_fee_sink_account()).encode(),
      old_fee_sink_account
    );
  });
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  let read = |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
  assert_eq!(read(&key).unwrap(), Some(old_witness));
  assert_eq!(read(&bob_account_key).unwrap(), Some(old_bob_account));
  assert_eq!(
    read(&fee_sink_account_key).unwrap(),
    Some(old_fee_sink_account)
  );
}

#[test]
fn full_protection_pass_vector_fold_authorizes_runtime_upgrade_immediately() {
  use crate::configs::governance_config::{
    ProposalEnactmentDelay, ProposalUrgentVotingPeriod, governance_vote_power_custody_account,
  };
  use pallet_governance::{
    GovernanceLock, MaturingProposalTouch, ProposalEnactmentOutcome, ProposalExecutionDetail,
    ProposalExecutionSuccessDetail, ProposalVoteKind, U256, VotePowerCustodyPosition,
  };

  new_test_ext().execute_with(|| {
    let domain = PROTOCOL_GOVERNANCE_DOMAIN;
    let item_id = 116;
    let veto_asset = primitives::ecosystem::protocol_tokens::VETO_ASSET_ID;
    let code_hash = crate::Hash::repeat_byte(23);
    let (voters, max) = prepare_funded_protection_voter_proposal(item_id, code_hash);
    assert_eq!(max, 256);

    let now = System::block_number();
    assert_eq!(now, 1);
    let timing = Governance::proposal_timing(domain, item_id).unwrap();
    assert_eq!(timing.submitted_epoch, now);
    let ordinary = Governance::proposal_scheduled_maturity_epoch(domain, item_id).unwrap();
    assert_eq!(ordinary, timing.ordinary_primary_close_epoch);
    let urgent = now + ProposalUrgentVotingPeriod::get();
    assert!(urgent < ordinary);
    let expected_lock_until = timing.ordinary_primary_close_epoch + ProposalEnactmentDelay::get();

    for voter in &voters[..voters.len() - 1] {
      assert_eq!(Assets::balance(veto_asset, voter), 1);
      assert_ok!(Governance::cast_vote(
        RuntimeOrigin::signed(voter.clone()),
        domain,
        item_id,
        ProposalVoteKind::Pass,
      ));
    }

    let pending = Governance::proposal_votes(domain, item_id).unwrap();
    assert_eq!(pending.passes.len(), (max - 1) as usize);
    assert_eq!(
      pending
        .passes
        .iter()
        .map(|ballot| ballot.account.clone())
        .collect::<Vec<_>>(),
      voters[..voters.len() - 1]
    );
    assert!(
      pending.ayes.is_empty()
        && pending.nays.is_empty()
        && pending.amplifies.is_empty()
        && pending.approves.is_empty()
        && pending.reduces.is_empty()
        && pending.vetoes.is_empty()
    );
    assert!(
      pending
        .passes
        .iter()
        .all(|ballot| U256::from(ballot.raw_power) == U256::from(1u128))
    );
    let pending_raw = pending
      .passes
      .iter()
      .try_fold(U256::zero(), |total, ballot| {
        total.checked_add(U256::from(ballot.raw_power))
      })
      .unwrap();
    assert_eq!(pending_raw, U256::from(u128::from(max - 1)));
    assert!(pallet_governance::ActiveProposals::<Runtime>::contains_key(
      domain, item_id
    ));
    assert_eq!(
      Governance::proposal_urgent_authorized_at(domain, item_id),
      None
    );
    assert_eq!(
      Governance::finalized_proposal_outcome(domain, item_id),
      None
    );
    assert_eq!(Governance::authorized_runtime_upgrade(), None);
    assert_eq!(
      Assets::balance(veto_asset, &governance_vote_power_custody_account()),
      u128::from(max - 1)
    );
    let events_before = System::events();
    assert_eq!(
      events_before
        .iter()
        .filter(|record| matches!(
          record.event,
          RuntimeEvent::Governance(pallet_governance::Event::ProposalVoteCast { .. })
        ))
        .count(),
      (max - 1) as usize
    );
    assert!(!events_before.iter().any(|record| matches!(
      record.event,
      RuntimeEvent::Governance(pallet_governance::Event::ProposalUrgentAuthorized { .. })
    )));
    assert!(!events_before.iter().any(|record| matches!(
      record.event,
      RuntimeEvent::Governance(pallet_governance::Event::ProposalUrgentAccelerationRefused { .. })
    )));
    let penultimate = &voters[voters.len() - 2];
    assert!(events_before.iter().any(|record| {
      record.event
        == RuntimeEvent::Governance(pallet_governance::Event::ProposalVoteCast {
          domain,
          item_id,
          account: penultimate.clone(),
          vote: ProposalVoteKind::Pass,
          replaced_vote: None,
          vote_epoch: now,
          aye_count: 0,
          nay_count: 0,
          veto_count: 0,
          pass_count: max - 1,
        })
    }));

    let last_voter = &voters[voters.len() - 1];
    assert_eq!(Assets::balance(veto_asset, last_voter), 1);
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(last_voter.clone()),
      domain,
      item_id,
      ProposalVoteKind::Pass,
    ));

    assert_eq!(
      Governance::finalized_proposal_outcome(domain, item_id),
      Some(approved_outcome(
        now,
        0,
        ProposalEnactmentOutcome::Enacted { epoch: now },
      ))
    );
    assert_eq!(
      Governance::authorized_runtime_upgrade(),
      Some(pallet_governance::AuthorizedRuntimeUpgrade {
        code_hash,
        check_version: true,
      })
    );
    assert_eq!(
      Governance::proposal_execution_detail(domain, item_id),
      Some(ProposalExecutionDetail::Succeeded(
        ProposalExecutionSuccessDetail::RuntimeUpgradeAuthorized { code_hash }
      ))
    );
    assert!(!pallet_governance::ActiveProposals::<Runtime>::contains_key(domain, item_id));
    assert!(Governance::proposal_votes(domain, item_id).is_none());
    assert_eq!(
      Governance::proposal_urgent_authorized_at(domain, item_id),
      None
    );
    assert_eq!(
      Governance::proposal_pending_enactment_at(domain, item_id),
      None
    );
    assert!(pallet_governance::PendingEnactments::<Runtime>::get().is_empty());
    assert_eq!(
      Governance::proposal_scheduled_maturity_epoch(domain, item_id),
      None
    );
    assert!(Governance::proposal_timing(domain, item_id).is_none());
    assert!(Governance::proposal_maturity_bucket(ordinary).is_empty());
    assert_eq!(
      Governance::proposal_maturity_bucket(urgent).as_slice(),
      &[MaturingProposalTouch { domain, item_id }]
    );

    let custody_account = governance_vote_power_custody_account();
    assert_eq!(
      Assets::balance(veto_asset, &custody_account),
      u128::from(max)
    );
    assert_eq!(Assets::total_issuance(veto_asset), u128::from(max));
    for voter in &voters {
      assert_eq!(Assets::balance(veto_asset, voter), 0);
      assert_eq!(
        Governance::vote_power_custody(voter, veto_asset),
        Some(VotePowerCustodyPosition {
          amount: 1,
          lock_until: expected_lock_until,
        })
      );
      assert_eq!(
        Governance::governance_lock(voter),
        Some(GovernanceLock {
          lock_until: expected_lock_until,
        })
      );
    }

    let events = System::events();
    assert_eq!(
      events
        .iter()
        .filter(|record| matches!(
          record.event,
          RuntimeEvent::Governance(pallet_governance::Event::ProposalVoteCast { .. })
        ))
        .count(),
      max as usize
    );
    assert!(events.iter().any(|record| {
      record.event
        == RuntimeEvent::Governance(pallet_governance::Event::ProposalVoteCast {
          domain,
          item_id,
          account: last_voter.clone(),
          vote: ProposalVoteKind::Pass,
          replaced_vote: None,
          vote_epoch: now,
          aye_count: 0,
          nay_count: 0,
          veto_count: 0,
          pass_count: max,
        })
    }));
    let urgent_authorizations = events
      .iter()
      .filter(|record| {
        matches!(
          record.event,
          RuntimeEvent::Governance(pallet_governance::Event::ProposalUrgentAuthorized { .. })
        )
      })
      .count();
    assert_eq!(urgent_authorizations, 1);
    assert!(events.iter().any(|record| {
      record.event
        == RuntimeEvent::Governance(pallet_governance::Event::ProposalUrgentAuthorized {
          domain,
          item_id,
          authorization_epoch: now,
          pass_weight: U256::from(u128::from(max)),
          total_protection_supply: U256::from(u128::from(max)),
        })
    }));
    assert!(!events.iter().any(|record| matches!(
      record.event,
      RuntimeEvent::Governance(pallet_governance::Event::ProposalUrgentAccelerationRefused { .. })
    )));
    assert!(events.iter().any(|record| {
      record.event
        == RuntimeEvent::Governance(pallet_governance::Event::ProposalRuntimeUpgradeAuthorized {
          domain,
          item_id,
          approved_epoch: now,
          executed_epoch: now,
          code_hash,
        })
    }));
  });
}

#[test]
#[cfg(not(feature = "runtime-benchmarks"))]
fn governance_urgent_authorization_with_reduced_supply_proves_prior_absent_domains() {
  use pallet_governance::{
    ActiveProposals, AuthorizedRuntimeUpgrade, ProposalUrgentAuthorizedAt, ProposalVoteKind,
  };
  use polkadot_sdk::{
    frame_support::storage::storage_prefix,
    sp_core::{Blake2Hasher, H256},
    sp_trie::{LayoutV1, read_trie_value, recorder::Recorder},
  };
  let domain = PROTOCOL_GOVERNANCE_DOMAIN;
  let item_id = 150u32;
  let code_hash = crate::Hash::repeat_byte(52);
  let veto_asset = primitives::ecosystem::protocol_tokens::VETO_ASSET_ID;
  let mut ext = new_test_ext();
  let first_voter = ext.execute_with(|| {
    let (voters, max) = prepare_funded_protection_voter_proposal(item_id, code_hash);
    assert_eq!(max, 256);
    assert_ok!(Assets::force_asset_status(
      RuntimeOrigin::root(),
      veto_asset,
      ALICE.into(),
      ALICE.into(),
      ALICE.into(),
      ALICE.into(),
      1,
      true,
      false,
    ));
    for voter in &voters[1..] {
      assert_ok!(Assets::burn(
        RuntimeOrigin::signed(ALICE),
        veto_asset,
        voter.clone().into(),
        1
      ));
    }
    assert_eq!(Assets::total_issuance(veto_asset), 1);
    assert!(!ProposalUrgentAuthorizedAt::<Runtime>::contains_key(
      domain, item_id
    ));
    voters[0].clone()
  });
  ext.commit_all().unwrap();
  let root: H256 = *ext.as_backend().root();
  let urgent_key = ProposalUrgentAuthorizedAt::<Runtime>::hashed_key_for(domain, item_id);
  let authorized_key = storage_prefix(b"System", b"AuthorizedUpgrade");
  let recorder = Recorder::<Blake2Hasher>::default();
  ext.execute_with_recorder(recorder.clone(), || {
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(first_voter.clone()),
      domain,
      item_id,
      ProposalVoteKind::Pass,
    ));
  });
  ext.execute_with(|| {
    assert_eq!(
      Governance::authorized_runtime_upgrade(),
      Some(AuthorizedRuntimeUpgrade {
        code_hash,
        check_version: true,
      })
    );
    assert!(!ProposalUrgentAuthorizedAt::<Runtime>::contains_key(
      domain, item_id
    ));
    assert!(!ActiveProposals::<Runtime>::contains_key(domain, item_id));
  });
  let proof = recorder.to_storage_proof();
  let db = proof.to_memory_db::<Blake2Hasher>();
  let read = |key: &[u8]| read_trie_value::<LayoutV1<Blake2Hasher>, _>(&db, &root, key, None, None);
  assert_eq!(read(&urgent_key).unwrap(), None);
  assert_eq!(read(&authorized_key).unwrap(), None);
}

#[test]
fn full_terminal_bucket_refuses_256th_protection_pass_then_recovers_next_epoch() {
  check_terminal_pass_recovery(256, 1, false, PassPolicy::Normalized);
}

#[test]
fn wide_terminal_bucket_refuses_256th_protection_pass_then_recovers_next_epoch() {
  check_terminal_pass_recovery(PROTECTION_CAP, WIDE_SCALE, false, PassPolicy::Normalized);
}

#[test]
fn full_urgent_and_expiry_buckets_roll_back_last_protection_pass_then_recover() {
  check_terminal_pass_recovery(PROTECTION_CAP, WIDE_SCALE, true, PassPolicy::Normalized);
}

#[test]
fn exact_pass_can_coexist_with_full_binary_companions_at_primary_open() {
  use crate::configs::governance_config::{
    governance_vote_power_custody_account, with_exact_unanimity,
  };
  use pallet_governance::{ProposalVoteKind, U256};

  // Signed-origin dispatch geometry only: synthetic issuance, no transaction fees,
  // and a clock jump, not 1,024 extrinsics admitted in a single block.
  with_exact_unanimity(|| {
    // Replacement trades a longer source search for fewer shifted Veto elements.
    for (unvoted, replace_at) in [
      (false, None),
      (true, None),
      (false, Some(0)),
      (false, Some(255)),
    ] {
      new_test_ext().execute_with(|| {
        let domain = PROTOCOL_GOVERNANCE_DOMAIN;
        let item = 204;
        let hash = crate::Hash::repeat_byte(52);
        let asset = primitives::ecosystem::protocol_tokens::VETO_ASSET_ID;
        let (voters, max) = prepare_funded_protection_voter_proposal(item, hash);
        assert_eq!(max, 256);
        if unvoted {
          assert_ok!(<Assets as FungiblesMutate<_>>::mint_into(
            asset, &CHARLIE, 1
          ));
        }
        let now = advance_to_primary_open();
        let vote =
          |who, kind| Governance::cast_vote(RuntimeOrigin::signed(who), domain, item, kind);
        let (last, prefix) = voters.split_last().unwrap();
        // Only the replacement source holds VETO among the companion accounts.
        // Benchmark builds substitute one unit of primary power for every account.
        for (tag, kind) in [
          (1, ProposalVoteKind::Aye),
          (2, ProposalVoteKind::Nay),
          (3, ProposalVoteKind::Veto),
        ] {
          for index in 0..max {
            let mut bytes = [0x57; 32];
            bytes[0] = tag;
            bytes[28..].copy_from_slice(&index.to_le_bytes());
            let account = if kind == ProposalVoteKind::Veto && replace_at == Some(index) {
              last.clone()
            } else {
              crate::AccountId::new(bytes)
            };
            assert_ok!(vote(account, kind));
          }
        }
        for voter in prefix {
          assert_ok!(vote(voter.clone(), ProposalVoteKind::Pass));
        }
        let before = Governance::proposal_votes(domain, item).unwrap();
        assert_eq!(
          (
            before.ayes.len(),
            before.nays.len(),
            before.vetoes.len(),
            before.passes.len()
          ),
          (256, 256, 256, 255)
        );
        let primary = U256::from(u8::from(cfg!(feature = "runtime-benchmarks")));
        assert!(
          before
            .ayes
            .iter()
            .chain(&before.nays)
            .all(|b| b.raw_power == primary)
        );
        for (index, ballot) in before.vetoes.iter().enumerate() {
          let source = replace_at == Some(index as u32);
          assert_eq!(&ballot.account == last, source);
          assert_eq!(ballot.raw_power, u64::from(source));
          assert_eq!(ballot.exact_backing, None);
        }
        assert!(
          before
            .passes
            .iter()
            .all(|b| b.exact_backing == Some(U256::one()))
        );
        assert_eq!(before.encoded_size(), 86_454);
        if replace_at.is_some() {
          // Existing position plus a fresh transfer, not the reuse-only path.
          assert_eq!(
            Governance::vote_power_custody(last, asset).unwrap().amount,
            1
          );
          assert_ok!(<Assets as FungiblesMutate<_>>::mint_into(asset, last, 1));
        }
        let represented = u128::from(max) + u128::from(replace_at.is_some());
        assert_eq!(Assets::balance(asset, last), 1);
        assert_ok!(vote(last.clone(), ProposalVoteKind::Pass));
        assert_eq!(Assets::balance(asset, last), 0);
        assert_eq!(
          Governance::vote_power_custody(last, asset).unwrap().amount,
          1 + u128::from(replace_at.is_some())
        );
        assert_eq!(
          Governance::govxp_counters(domain, last.clone()).total_participations,
          1
        );
        if replace_at.is_some() {
          assert!(System::events().iter().any(|e| matches!(&e.event,
            RuntimeEvent::Governance(pallet_governance::Event::ProposalVoteCast {
              account, vote: ProposalVoteKind::Pass, replaced_vote: Some(ProposalVoteKind::Veto),
              veto_count: 255, pass_count: 256, ..
            }) if account == last
          )));
        }
        assert_eq!(
          Assets::balance(asset, &governance_vote_power_custody_account()),
          represented
        );
        if unvoted {
          let full = Governance::proposal_votes(domain, item).unwrap();
          assert_eq!(full.passes.len(), 256);
          assert_eq!(full.encoded_size(), 86_539);
          assert_noop!(
            vote(CHARLIE, ProposalVoteKind::Pass),
            pallet_governance::Error::<Runtime>::ProposalVoteSetFull
          );
          assert_eq!(Assets::balance(asset, &CHARLIE), 1);
          assert_eq!(Governance::authorized_runtime_upgrade(), None);
          assert!(urgency_decisions().is_empty());
        } else {
          assert!(Governance::proposal_votes(domain, item).is_none());
          assert_eq!(
            Governance::authorized_runtime_upgrade(),
            Some(pallet_governance::AuthorizedRuntimeUpgrade {
              code_hash: hash,
              check_version: true
            })
          );
          assert_eq!(
            urgency_decisions(),
            vec![RuntimeEvent::Governance(
              pallet_governance::Event::ProposalExactUrgentAuthorized {
                domain,
                item_id: item,
                authorization_epoch: now,
                exact_pass_backing: U256::from(represented),
                exact_eligible_supply: U256::from(represented),
              }
            )]
          );
        }
      });
    }
  });
}

#[test]
fn exact_normalization_cap_terminal_refusal_rolls_back_256th_pass_then_recovers() {
  crate::configs::governance_config::with_exact_unanimity(|| {
    for full_urgent in [false, true] {
      check_terminal_pass_recovery(PROTECTION_CAP, WIDE_SCALE, full_urgent, PassPolicy::Exact);
    }
  });
}

enum PassPolicy {
  Normalized,
  Exact,
}

// Use the largest multiple of the cap fitting u128. Integral normalized shares
// isolate calendar and terminal behavior from floor loss.
const PROTECTION_CAP: u128 = (u64::MAX / 7) as u128;
const WIDE_SCALE: u128 = u128::MAX / PROTECTION_CAP;

struct FundedPassHistory {
  voters: Vec<crate::AccountId>,
  max: u32,
  units: u128,
  voter_power: u128,
  last_power: u128,
  supply: u128,
}

fn prepare_pass_history(
  item_id: u32,
  code_hash: crate::Hash,
  normalized_supply: u128,
  scale: u128,
) -> FundedPassHistory {
  let veto_asset = primitives::ecosystem::protocol_tokens::VETO_ASSET_ID;
  let count =
    u128::from(<Runtime as pallet_governance::Config>::MaxWinningVoteAccountsPerCall::get());
  let units = normalized_supply / count;
  let voter_power = units * scale;
  let (voters, max) =
    prepare_funded_protection_voter_proposal_with_power(item_id, code_hash, voter_power);
  let extra = (normalized_supply % count) * scale;
  let last_power = voter_power + extra;
  if extra > 0 {
    assert_ok!(<Assets as FungiblesMutate<_>>::mint_into(
      veto_asset,
      voters.last().unwrap(),
      extra,
    ));
  }
  let supply = normalized_supply * scale;
  assert_eq!(Assets::total_issuance(veto_asset), supply);
  FundedPassHistory {
    voters,
    max,
    units,
    voter_power,
    last_power,
    supply,
  }
}

fn fill_urgent_destination(urgent: u32) {
  use crate::configs::governance_config::MaxMaturingProposalsPerEpoch;
  use pallet_governance::{MaturingProposalTouch, ProposalMaturityBuckets};

  let domain = PROTOCOL_GOVERNANCE_DOMAIN;
  // Prepared saturation only: direct occupancy of the full urgent maturity bucket isolates
  // the refusal path; it is not claimed to be reachable public scheduling history.
  let mut peers = Governance::proposal_maturity_bucket(urgent);
  assert!(peers.is_empty());
  for offset in 0..MaxMaturingProposalsPerEpoch::get() {
    peers
      .try_push(MaturingProposalTouch {
        domain,
        item_id: 900 + offset,
      })
      .unwrap();
  }
  ProposalMaturityBuckets::<Runtime>::insert(urgent, &peers);
  assert_eq!(Governance::proposal_maturity_bucket(urgent), peers);
}

fn check_terminal_pass_recovery(
  normalized_supply: u128,
  scale: u128,
  full_urgent: bool,
  policy: PassPolicy,
) {
  use crate::configs::governance_config::{
    ProposalEnactmentDelay, ProposalUrgentVotingPeriod, governance_vote_power_custody_account,
  };
  use pallet_governance::{
    FinalizedProposalOutcomeExpiryBuckets, FinalizedProposalTouch, GovernanceLock,
    MaturingProposalTouch, PendingEnactments, ProposalEnactmentOutcome, ProposalExecutionDetail,
    ProposalExecutionSuccessDetail, ProposalMaturityBuckets, ProposalMaturityReservedAt,
    ProposalUrgentAuthorizedAt, ProposalVoteKind, U256, VotePowerCustodyPosition,
  };
  use polkadot_sdk::sp_core::storage::StateVersion;

  new_test_ext().execute_with(|| {
    let domain = PROTOCOL_GOVERNANCE_DOMAIN;
    let item_id = 117;
    let veto_asset = primitives::ecosystem::protocol_tokens::VETO_ASSET_ID;
    let code_hash = crate::Hash::repeat_byte(24);
    let FundedPassHistory {
      voters,
      max,
      units,
      voter_power,
      last_power,
      supply,
    } = prepare_pass_history(item_id, code_hash, normalized_supply, scale);
    let capacity =
      <Runtime as pallet_governance::Config>::MaxFinalizedProposalOutcomesPerEpoch::get();
    let retention =
      <Runtime as pallet_governance::Config>::FinalizedProposalOutcomeRetentionEpochs::get();
    assert_eq!((max, capacity, retention), (256, 1024, 16));

    let now = System::block_number();
    assert_eq!(now, 1);
    let timing = Governance::proposal_timing(domain, item_id).unwrap();
    let ordinary = Governance::proposal_scheduled_maturity_epoch(domain, item_id).unwrap();
    assert_eq!(timing.submitted_epoch, now);
    assert_eq!(ordinary, timing.ordinary_primary_close_epoch);
    let urgent = now + ProposalUrgentVotingPeriod::get();
    assert!(urgent < ordinary);
    let expected_lock_until = timing.ordinary_primary_close_epoch + ProposalEnactmentDelay::get();
    assert_eq!(
      Governance::proposal_maturity_bucket(ordinary).as_slice(),
      &[MaturingProposalTouch { domain, item_id }]
    );
    if full_urgent {
      fill_urgent_destination(urgent);
    } else {
      assert!(Governance::proposal_maturity_bucket(urgent).is_empty());
    }

    // After synthetic issuance setup: the 255-voter prefix uses real funded custody and ballots.
    for voter in &voters[..voters.len() - 1] {
      assert_eq!(Assets::balance(veto_asset, voter), voter_power);
      assert_ok!(Governance::cast_vote(
        RuntimeOrigin::signed(voter.clone()),
        domain,
        item_id,
        ProposalVoteKind::Pass,
      ));
    }
    let pending = Governance::proposal_votes(domain, item_id).unwrap();
    assert_eq!(pending.passes.len(), (max - 1) as usize);
    assert_eq!(
      pending
        .passes
        .iter()
        .map(|ballot| ballot.account.clone())
        .collect::<Vec<_>>(),
      voters[..voters.len() - 1]
    );
    assert!(
      pending
        .passes
        .iter()
        .all(|ballot| U256::from(ballot.raw_power) == U256::from(units))
    );
    assert!(
      pending.ayes.is_empty()
        && pending.nays.is_empty()
        && pending.amplifies.is_empty()
        && pending.approves.is_empty()
        && pending.reduces.is_empty()
        && pending.vetoes.is_empty()
    );
    let expected_backing = match policy {
      PassPolicy::Normalized => None,
      PassPolicy::Exact => Some(U256::from(voter_power)),
    };
    assert!(
      pending
        .passes
        .iter()
        .all(|ballot| ballot.exact_backing == expected_backing)
    );
    let prefix_events = System::events();
    assert_eq!(
      prefix_events
        .iter()
        .filter(|record| matches!(
          record.event,
          RuntimeEvent::Governance(pallet_governance::Event::ProposalVoteCast { .. })
        ))
        .count(),
      (max - 1) as usize
    );
    assert!(!prefix_events.iter().any(|record| matches!(
      record.event,
      RuntimeEvent::Governance(
        pallet_governance::Event::ProposalUrgentAuthorized { .. }
          | pallet_governance::Event::ProposalExactUrgentAuthorized { .. }
          | pallet_governance::Event::ProposalExactUrgencyUnavailable { .. }
      )
    )));
    let custody_account = governance_vote_power_custody_account();
    assert_eq!(
      Assets::balance(veto_asset, &custody_account),
      voter_power * u128::from(max - 1)
    );
    for voter in &voters[..voters.len() - 1] {
      assert_eq!(Assets::balance(veto_asset, voter), 0);
      assert_eq!(
        Governance::vote_power_custody(voter, veto_asset),
        Some(VotePowerCustodyPosition {
          amount: voter_power,
          lock_until: expected_lock_until,
        })
      );
      assert_eq!(
        Governance::governance_lock(voter),
        Some(GovernanceLock {
          lock_until: expected_lock_until,
        })
      );
    }
    let last_voter = &voters[voters.len() - 1];
    assert_eq!(Assets::balance(veto_asset, last_voter), last_power);
    assert_eq!(Governance::vote_power_custody(last_voter, veto_asset), None);
    assert_eq!(Governance::governance_lock(last_voter), None);
    assert_eq!(
      Governance::govxp_counters(domain, last_voter.clone()),
      pallet_governance::GovXpCounters {
        rolling_winning_participation: 0,
        total_participations: 0,
        total_winning_participations: 0,
        total_authored_proposals: 0,
        total_successful_authored_proposals: 0,
      }
    );
    assert_eq!(
      Governance::proposal_urgent_authorized_at(domain, item_id),
      None
    );
    assert_eq!(
      Governance::finalized_proposal_outcome(domain, item_id),
      None
    );
    assert_eq!(Governance::authorized_runtime_upgrade(), None);
    assert_eq!(
      Governance::proposal_scheduled_maturity_epoch(domain, item_id),
      Some(ordinary)
    );
    assert!(pallet_governance::ActiveProposals::<Runtime>::contains_key(
      domain, item_id
    ));
    assert!(PendingEnactments::<Runtime>::get().is_empty());

    // Prepared saturation only: direct occupancy of the terminal expiry bucket proves the
    // refusal path, not that public history fills 1024 outcomes before this vote.
    let expiry = now + retention;
    assert_eq!(expiry, 17);
    let saturation_domain = 8u32;
    let saturation_base = 1000u32;
    fill_terminal_expiry(expiry, saturation_base);
    let saturated = FinalizedProposalOutcomeExpiryBuckets::<Runtime>::get(expiry);
    assert!(
      pallet_governance::FinalizedProposals::<Runtime>::get(saturation_domain, saturation_base)
        .is_none()
    );
    assert!(
      Governance::finalized_proposal_ids(saturation_domain).is_empty(),
      "prepared bucket occupancy is not finalized proposal history"
    );
    assert!(Governance::finalized_proposal_ids(domain).is_empty());
    assert_eq!(
      FinalizedProposalOutcomeExpiryBuckets::<Runtime>::get(expiry),
      saturated
    );
    assert!(FinalizedProposalOutcomeExpiryBuckets::<Runtime>::get(expiry + 1).is_empty());

    let votes_before = Governance::proposal_votes(domain, item_id)
      .unwrap()
      .encode();
    let asset_balances_before = voters
      .iter()
      .map(|voter| Assets::balance(veto_asset, voter))
      .collect::<Vec<_>>();
    let custody_before = Assets::balance(veto_asset, &custody_account);
    let ordinary_bucket_before = ProposalMaturityBuckets::<Runtime>::get(ordinary);
    let urgent_bucket_before = ProposalMaturityBuckets::<Runtime>::get(urgent);
    let reservation_before = ProposalMaturityReservedAt::<Runtime>::get(domain, item_id);
    let upgrade_before = Governance::authorized_runtime_upgrade();
    let outcome_before = Governance::finalized_proposal_outcome(domain, item_id);
    let execution_before = Governance::proposal_execution_detail(domain, item_id);
    let events_before = System::events();
    let root_before = polkadot_sdk::sp_io::storage::root(StateVersion::V1);

    assert_noop!(
      Governance::cast_vote(
        RuntimeOrigin::signed(last_voter.clone()),
        domain,
        item_id,
        ProposalVoteKind::Pass,
      ),
      pallet_governance::Error::<Runtime>::FinalizedProposalOutcomeExpiryBucketFull
    );

    assert_eq!(
      polkadot_sdk::sp_io::storage::root(StateVersion::V1),
      root_before
    );
    assert_eq!(System::events(), events_before);
    assert_eq!(
      Governance::proposal_votes(domain, item_id)
        .unwrap()
        .encode(),
      votes_before
    );
    assert_eq!(
      voters
        .iter()
        .map(|voter| Assets::balance(veto_asset, voter))
        .collect::<Vec<_>>(),
      asset_balances_before
    );
    assert_eq!(
      Assets::balance(veto_asset, &custody_account),
      custody_before
    );
    assert_eq!(Assets::total_issuance(veto_asset), supply);
    assert_eq!(Governance::vote_power_custody(last_voter, veto_asset), None);
    assert_eq!(Governance::governance_lock(last_voter), None);
    assert_eq!(
      Governance::govxp_counters(domain, last_voter.clone()),
      pallet_governance::GovXpCounters {
        rolling_winning_participation: 0,
        total_participations: 0,
        total_winning_participations: 0,
        total_authored_proposals: 0,
        total_successful_authored_proposals: 0,
      }
    );
    assert_eq!(
      Governance::proposal_scheduled_maturity_epoch(domain, item_id),
      reservation_before
    );
    assert_eq!(reservation_before, Some(ordinary));
    assert_eq!(
      ProposalMaturityBuckets::<Runtime>::get(ordinary),
      ordinary_bucket_before
    );
    assert_eq!(
      ProposalMaturityBuckets::<Runtime>::get(urgent),
      urgent_bucket_before
    );
    assert_eq!(
      ProposalUrgentAuthorizedAt::<Runtime>::get(domain, item_id),
      None
    );
    assert_eq!(Governance::authorized_runtime_upgrade(), upgrade_before);
    assert_eq!(
      Governance::finalized_proposal_outcome(domain, item_id),
      outcome_before
    );
    assert_eq!(
      Governance::proposal_execution_detail(domain, item_id),
      execution_before
    );
    assert!(pallet_governance::ActiveProposals::<Runtime>::contains_key(
      domain, item_id
    ));
    assert_eq!(
      FinalizedProposalOutcomeExpiryBuckets::<Runtime>::get(expiry),
      saturated
    );
    assert!(FinalizedProposalOutcomeExpiryBuckets::<Runtime>::get(expiry + 1).is_empty());
    assert!(PendingEnactments::<Runtime>::get().is_empty());

    let next_epoch = now + 1;
    System::set_block_number(next_epoch);
    for _ in 0..128 {
      if pallet_governance::LastProcessedEpoch::<Runtime>::get() >= next_epoch
        && pallet_governance::CurrentEpochServicePhase::<Runtime>::get()
          == pallet_governance::EpochServicePhase::Maturing
      {
        break;
      }
      let _ = Governance::on_initialize(next_epoch);
    }
    assert!(pallet_governance::LastProcessedEpoch::<Runtime>::get() >= next_epoch);
    assert_eq!(
      pallet_governance::CurrentEpochServicePhase::<Runtime>::get(),
      pallet_governance::EpochServicePhase::Maturing
    );
    assert!(
      FinalizedProposalOutcomeExpiryBuckets::<Runtime>::get(next_epoch + retention).is_empty()
    );
    assert_eq!(
      ProposalMaturityBuckets::<Runtime>::get(urgent),
      urgent_bucket_before
    );
    let recovery_urgent = next_epoch + ProposalUrgentVotingPeriod::get();
    assert!(ProposalMaturityBuckets::<Runtime>::get(recovery_urgent).is_empty());
    let event_start = System::events().len();

    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(last_voter.clone()),
      domain,
      item_id,
      ProposalVoteKind::Pass,
    ));

    assert_eq!(
      Governance::finalized_proposal_outcome(domain, item_id),
      Some(approved_outcome(
        next_epoch,
        0,
        ProposalEnactmentOutcome::Enacted { epoch: next_epoch },
      ))
    );
    assert_eq!(
      Governance::authorized_runtime_upgrade(),
      Some(pallet_governance::AuthorizedRuntimeUpgrade {
        code_hash,
        check_version: true,
      })
    );
    assert_eq!(
      Governance::proposal_execution_detail(domain, item_id),
      Some(ProposalExecutionDetail::Succeeded(
        ProposalExecutionSuccessDetail::RuntimeUpgradeAuthorized { code_hash }
      ))
    );
    assert!(!pallet_governance::ActiveProposals::<Runtime>::contains_key(domain, item_id));
    assert!(Governance::proposal_votes(domain, item_id).is_none());
    assert_eq!(
      ProposalUrgentAuthorizedAt::<Runtime>::get(domain, item_id),
      None
    );
    assert_eq!(
      Governance::proposal_scheduled_maturity_epoch(domain, item_id),
      None
    );
    assert_eq!(
      Governance::proposal_pending_enactment_at(domain, item_id),
      None
    );
    assert!(PendingEnactments::<Runtime>::get().is_empty());
    assert_eq!(
      Governance::vote_power_custody(last_voter, veto_asset),
      Some(VotePowerCustodyPosition {
        amount: last_power,
        lock_until: expected_lock_until,
      })
    );
    assert_eq!(
      Governance::governance_lock(last_voter),
      Some(GovernanceLock {
        lock_until: expected_lock_until,
      })
    );
    assert_eq!(Assets::balance(veto_asset, &custody_account), supply);
    assert_eq!(Assets::total_issuance(veto_asset), supply);
    for voter in &voters {
      assert_eq!(Assets::balance(veto_asset, voter), 0);
      assert_eq!(
        Governance::vote_power_custody(voter, veto_asset),
        Some(VotePowerCustodyPosition {
          amount: if voter == last_voter {
            last_power
          } else {
            voter_power
          },
          lock_until: expected_lock_until,
        })
      );
    }
    assert!(ProposalMaturityBuckets::<Runtime>::get(ordinary).is_empty());
    assert_eq!(
      ProposalMaturityBuckets::<Runtime>::get(urgent),
      urgent_bucket_before
    );
    assert_eq!(
      ProposalMaturityBuckets::<Runtime>::get(recovery_urgent).as_slice(),
      &[MaturingProposalTouch { domain, item_id }]
    );
    assert_eq!(
      FinalizedProposalOutcomeExpiryBuckets::<Runtime>::get(expiry),
      saturated
    );
    assert_eq!(
      FinalizedProposalOutcomeExpiryBuckets::<Runtime>::get(next_epoch + retention).as_slice(),
      &[FinalizedProposalTouch { domain, item_id }]
    );
    // Only committed retry events are observable; the failed dispatch left none.
    let events = System::events();
    let recovery_events = events[event_start..]
      .iter()
      .filter_map(|record| match &record.event {
        RuntimeEvent::Governance(
          event @ (pallet_governance::Event::ProposalVoteCast { .. }
          | pallet_governance::Event::ProposalUrgentAuthorized { .. }
          | pallet_governance::Event::ProposalExactUrgentAuthorized { .. }
          | pallet_governance::Event::ProposalExactUrgencyUnavailable { .. }
          | pallet_governance::Event::ProposalUrgentAccelerationRefused { .. }
          | pallet_governance::Event::ProposalRuntimeUpgradeAuthorized { .. }),
        ) => Some(event.clone()),
        _ => None,
      })
      .collect::<Vec<_>>();
    assert_eq!(
      recovery_events,
      vec![
        pallet_governance::Event::ProposalVoteCast {
          domain,
          item_id,
          account: last_voter.clone(),
          vote: ProposalVoteKind::Pass,
          replaced_vote: None,
          vote_epoch: next_epoch,
          aye_count: 0,
          nay_count: 0,
          veto_count: 0,
          pass_count: max,
        },
        match policy {
          PassPolicy::Exact => pallet_governance::Event::ProposalExactUrgentAuthorized {
            domain,
            item_id,
            authorization_epoch: next_epoch,
            exact_pass_backing: U256::from(supply),
            exact_eligible_supply: U256::from(supply),
          },
          PassPolicy::Normalized => pallet_governance::Event::ProposalUrgentAuthorized {
            domain,
            item_id,
            authorization_epoch: next_epoch,
            pass_weight: U256::from(normalized_supply),
            total_protection_supply: U256::from(normalized_supply),
          },
        },
        pallet_governance::Event::ProposalRuntimeUpgradeAuthorized {
          domain,
          item_id,
          approved_epoch: next_epoch,
          executed_epoch: next_epoch,
          code_hash,
        },
      ]
    );
  });
}

#[test]
fn full_funded_protection_pass_refuses_full_urgent_bucket_and_enacts_immediately() {
  check_full_urgent_destination(512, 1, 0);
}

#[test]
fn wide_funded_protection_pass_refuses_full_urgent_bucket_and_enacts_immediately() {
  check_full_urgent_destination(PROTECTION_CAP, WIDE_SCALE, 0);
}

// Diagnostic of the current rounding discrepancy, not the intended unanimity rule.
#[test]
fn max_supply_protection_pass_loses_unanimity_before_urgent_bucket_refusal() {
  assert_eq!(u128::MAX % PROTECTION_CAP, 3);
  check_full_urgent_destination(PROTECTION_CAP, WIDE_SCALE, 3);
}

fn check_full_urgent_destination(normalized_supply: u128, scale: u128, remainder: u128) {
  use crate::configs::governance_config::{
    ProposalEnactmentDelay, ProposalUrgentVotingPeriod, governance_vote_power_custody_account,
  };
  use pallet_governance::{
    GovernanceLock, MaturingProposalTouch, ProposalEnactmentOutcome, ProposalExecutionDetail,
    ProposalExecutionSuccessDetail, ProposalVoteKind, U256, VotePowerCustodyPosition,
  };

  new_test_ext().execute_with(|| {
    let domain = PROTOCOL_GOVERNANCE_DOMAIN;
    let item_id = 118;
    let veto_asset = primitives::ecosystem::protocol_tokens::VETO_ASSET_ID;
    let code_hash = crate::Hash::repeat_byte(25);
    let FundedPassHistory {
      voters,
      max,
      units,
      voter_power,
      last_power,
      supply,
    } = prepare_pass_history(item_id, code_hash, normalized_supply, scale);
    assert_eq!(max, 256);
    // Top up only the last voter before voting. With denominator C*scale+3,
    // each unchanged prefix share floors one unit lower; the last retains its units.
    if remainder != 0 {
      assert_ok!(<Assets as FungiblesMutate<_>>::mint_into(
        veto_asset,
        voters.last().unwrap(),
        remainder,
      ));
      assert_eq!(supply + remainder, u128::MAX);
    }
    let last_units = last_power / scale;
    let last_power = last_power + remainder;
    let supply = supply + remainder;
    let units = units - u128::from(remainder != 0);
    let total_supply = U256::from(normalized_supply);

    let now = System::block_number();
    assert_eq!(now, 1);
    let timing = Governance::proposal_timing(domain, item_id).unwrap();
    assert_eq!(timing.submitted_epoch, now);
    let ordinary = Governance::proposal_scheduled_maturity_epoch(domain, item_id).unwrap();
    assert_eq!(ordinary, timing.ordinary_primary_close_epoch);
    let urgent = now + ProposalUrgentVotingPeriod::get();
    assert!(urgent < ordinary);
    let expected_lock_until = timing.ordinary_primary_close_epoch + ProposalEnactmentDelay::get();
    assert_eq!(
      Governance::proposal_maturity_bucket(ordinary).as_slice(),
      &[MaturingProposalTouch { domain, item_id }]
    );

    fill_urgent_destination(urgent);
    let peers = Governance::proposal_maturity_bucket(urgent);

    for voter in &voters[..voters.len() - 1] {
      assert_eq!(Assets::balance(veto_asset, voter), voter_power);
      assert_ok!(Governance::cast_vote(
        RuntimeOrigin::signed(voter.clone()),
        domain,
        item_id,
        ProposalVoteKind::Pass,
      ));
    }

    let pending = Governance::proposal_votes(domain, item_id).unwrap();
    assert_eq!(pending.passes.len(), (max - 1) as usize);
    assert_eq!(
      pending
        .passes
        .iter()
        .map(|ballot| ballot.account.clone())
        .collect::<Vec<_>>(),
      voters[..voters.len() - 1]
    );
    assert!(
      pending
        .passes
        .iter()
        .all(|ballot| U256::from(ballot.raw_power) == U256::from(units))
    );
    let pending_raw = pending
      .passes
      .iter()
      .try_fold(U256::zero(), |total, ballot| {
        total.checked_add(U256::from(ballot.raw_power))
      })
      .unwrap();
    assert_eq!(pending_raw, U256::from(units * u128::from(max - 1)));
    assert!(
      pending.ayes.is_empty()
        && pending.nays.is_empty()
        && pending.amplifies.is_empty()
        && pending.approves.is_empty()
        && pending.reduces.is_empty()
        && pending.vetoes.is_empty()
    );
    assert!(
      pending_raw < total_supply,
      "prefix leaves one funded voter short of unanimity"
    );
    assert!(pallet_governance::ActiveProposals::<Runtime>::contains_key(
      domain, item_id
    ));
    assert_eq!(
      Governance::proposal_urgent_authorized_at(domain, item_id),
      None
    );
    assert_eq!(
      Governance::finalized_proposal_outcome(domain, item_id),
      None
    );
    assert_eq!(Governance::authorized_runtime_upgrade(), None);
    assert_eq!(
      Governance::proposal_scheduled_maturity_epoch(domain, item_id),
      Some(ordinary)
    );
    assert_eq!(
      Governance::proposal_maturity_bucket(ordinary).as_slice(),
      &[MaturingProposalTouch { domain, item_id }]
    );
    assert_eq!(Governance::proposal_maturity_bucket(urgent), peers);
    let custody_account = governance_vote_power_custody_account();
    assert_eq!(
      Assets::balance(veto_asset, &custody_account),
      voter_power * u128::from(max - 1)
    );
    assert_eq!(Assets::total_issuance(veto_asset), supply);
    for voter in &voters[..voters.len() - 1] {
      assert_eq!(Assets::balance(veto_asset, voter), 0);
      assert_eq!(
        Governance::vote_power_custody(voter, veto_asset),
        Some(VotePowerCustodyPosition {
          amount: voter_power,
          lock_until: expected_lock_until,
        })
      );
      assert_eq!(
        Governance::governance_lock(voter),
        Some(GovernanceLock {
          lock_until: expected_lock_until,
        })
      );
    }
    let last_voter = &voters[voters.len() - 1];
    assert_eq!(Assets::balance(veto_asset, last_voter), last_power);
    assert_eq!(Governance::vote_power_custody(last_voter, veto_asset), None);
    assert_eq!(Governance::governance_lock(last_voter), None);
    let prefix_events = System::events();
    assert_eq!(
      prefix_events
        .iter()
        .filter(|record| matches!(
          record.event,
          RuntimeEvent::Governance(pallet_governance::Event::ProposalVoteCast { .. })
        ))
        .count(),
      (max - 1) as usize
    );
    assert!(!prefix_events.iter().any(|record| matches!(
      record.event,
      RuntimeEvent::Governance(pallet_governance::Event::ProposalUrgentAuthorized { .. })
    )));
    assert!(!prefix_events.iter().any(|record| matches!(
      record.event,
      RuntimeEvent::Governance(pallet_governance::Event::ProposalUrgentAccelerationRefused { .. })
    )));
    assert!(!prefix_events.iter().any(|record| matches!(
      record.event,
      RuntimeEvent::Governance(pallet_governance::Event::ProposalRuntimeUpgradeAuthorized { .. })
    )));
    let penultimate = &voters[voters.len() - 2];
    assert!(prefix_events.iter().any(|record| {
      record.event
        == RuntimeEvent::Governance(pallet_governance::Event::ProposalVoteCast {
          domain,
          item_id,
          account: penultimate.clone(),
          vote: ProposalVoteKind::Pass,
          replaced_vote: None,
          vote_epoch: now,
          aye_count: 0,
          nay_count: 0,
          veto_count: 0,
          pass_count: max - 1,
        })
    }));

    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(last_voter.clone()),
      domain,
      item_id,
      ProposalVoteKind::Pass,
    ));

    if remainder != 0 {
      let votes = Governance::proposal_votes(domain, item_id).unwrap();
      assert_eq!(votes.passes.len(), max as usize);
      let last = votes.passes.last().unwrap();
      assert_eq!(&last.account, last_voter);
      assert_eq!(U256::from(last.raw_power), U256::from(last_units));
      assert_eq!(
        pending_raw + U256::from(last.raw_power),
        total_supply - U256::from(max - 1)
      );
      assert_eq!(Assets::balance(veto_asset, &custody_account), supply);
      assert_eq!(Assets::total_issuance(veto_asset), supply);
      assert_eq!(Governance::proposal_maturity_bucket(urgent), peers);
      assert_eq!(
        Governance::proposal_scheduled_maturity_epoch(domain, item_id),
        Some(ordinary)
      );
      assert_eq!(
        Governance::proposal_urgent_authorized_at(domain, item_id),
        None
      );
      assert_eq!(Governance::authorized_runtime_upgrade(), None);
      assert_eq!(
        Governance::finalized_proposal_outcome(domain, item_id),
        None
      );
      assert!(!System::events().iter().any(|record| matches!(
        record.event,
        RuntimeEvent::Governance(
          pallet_governance::Event::ProposalUrgentAuthorized { .. }
            | pallet_governance::Event::ProposalUrgentAccelerationRefused { .. }
            | pallet_governance::Event::ProposalRuntimeUpgradeAuthorized { .. }
        )
      )));
      return;
    }

    assert_eq!(
      Governance::finalized_proposal_outcome(domain, item_id),
      Some(approved_outcome(
        now,
        0,
        ProposalEnactmentOutcome::Enacted { epoch: now },
      ))
    );
    assert_eq!(
      Governance::authorized_runtime_upgrade(),
      Some(pallet_governance::AuthorizedRuntimeUpgrade {
        code_hash,
        check_version: true,
      })
    );
    assert_eq!(
      Governance::proposal_execution_detail(domain, item_id),
      Some(ProposalExecutionDetail::Succeeded(
        ProposalExecutionSuccessDetail::RuntimeUpgradeAuthorized { code_hash }
      ))
    );
    assert!(!pallet_governance::ActiveProposals::<Runtime>::contains_key(domain, item_id));
    assert!(Governance::proposal_votes(domain, item_id).is_none());
    assert_eq!(
      Governance::proposal_urgent_authorized_at(domain, item_id),
      None
    );
    assert_eq!(
      Governance::proposal_pending_enactment_at(domain, item_id),
      None
    );
    assert!(pallet_governance::PendingEnactments::<Runtime>::get().is_empty());
    assert_eq!(
      Governance::proposal_scheduled_maturity_epoch(domain, item_id),
      None
    );
    assert!(Governance::proposal_timing(domain, item_id).is_none());
    assert_eq!(
      Governance::proposal_maturity_bucket(ordinary).as_slice(),
      &[MaturingProposalTouch { domain, item_id }]
    );
    assert_eq!(Governance::proposal_maturity_bucket(urgent), peers);

    assert_eq!(Assets::balance(veto_asset, &custody_account), supply);
    assert_eq!(Assets::total_issuance(veto_asset), supply);
    for voter in &voters {
      assert_eq!(Assets::balance(veto_asset, voter), 0);
      assert_eq!(
        Governance::vote_power_custody(voter, veto_asset),
        Some(VotePowerCustodyPosition {
          amount: if voter == last_voter {
            last_power
          } else {
            voter_power
          },
          lock_until: expected_lock_until,
        })
      );
      assert_eq!(
        Governance::governance_lock(voter),
        Some(GovernanceLock {
          lock_until: expected_lock_until,
        })
      );
    }

    let events = System::events();
    assert_eq!(
      events
        .iter()
        .filter(|record| matches!(
          record.event,
          RuntimeEvent::Governance(pallet_governance::Event::ProposalVoteCast { .. })
        ))
        .count(),
      max as usize
    );
    assert!(events.iter().any(|record| {
      record.event
        == RuntimeEvent::Governance(pallet_governance::Event::ProposalVoteCast {
          domain,
          item_id,
          account: last_voter.clone(),
          vote: ProposalVoteKind::Pass,
          replaced_vote: None,
          vote_epoch: now,
          aye_count: 0,
          nay_count: 0,
          veto_count: 0,
          pass_count: max,
        })
    }));
    assert_eq!(
      events
        .iter()
        .filter(|record| matches!(
          record.event,
          RuntimeEvent::Governance(pallet_governance::Event::ProposalUrgentAuthorized { .. })
        ))
        .count(),
      1
    );
    assert!(events.iter().any(|record| {
      record.event
        == RuntimeEvent::Governance(pallet_governance::Event::ProposalUrgentAuthorized {
          domain,
          item_id,
          authorization_epoch: now,
          pass_weight: total_supply,
          total_protection_supply: total_supply,
        })
    }));
    assert_eq!(
      events
        .iter()
        .filter(|record| matches!(
          record.event,
          RuntimeEvent::Governance(
            pallet_governance::Event::ProposalUrgentAccelerationRefused { .. }
          )
        ))
        .count(),
      1
    );
    assert!(events.iter().any(|record| {
      record.event
        == RuntimeEvent::Governance(
          pallet_governance::Event::ProposalUrgentAccelerationRefused {
            domain,
            item_id,
            authorization_epoch: now,
            reserved_maturity_epoch: Some(ordinary),
          },
        )
    }));
    assert_eq!(
      events
        .iter()
        .filter(|record| matches!(
          record.event,
          RuntimeEvent::Governance(
            pallet_governance::Event::ProposalRuntimeUpgradeAuthorized { .. }
          )
        ))
        .count(),
      1
    );
    assert!(events.iter().any(|record| {
      record.event
        == RuntimeEvent::Governance(pallet_governance::Event::ProposalRuntimeUpgradeAuthorized {
          domain,
          item_id,
          approved_epoch: now,
          executed_epoch: now,
          code_hash,
        })
    }));
  });
}

fn prepare_veto_holder_runtime_upgrade_proposal(item_id: u32) -> crate::Hash {
  let code_hash = crate::Hash::repeat_byte(22);
  let encoded_payload = StrategicRuntimeUpgradePayload { code_hash }.encode();
  let payload_hash = <Runtime as frame_system::Config>::Hashing::hash(&encoded_payload);
  let veto_asset = primitives::ecosystem::protocol_tokens::VETO_ASSET_ID;
  assert_ok!(Preimage::note_preimage(
    RuntimeOrigin::signed(ALICE),
    encoded_payload,
  ));
  if !<Assets as FungiblesInspect<_>>::asset_exists(veto_asset) {
    assert_ok!(Assets::force_create(
      RuntimeOrigin::root(),
      veto_asset,
      MultiAddress::Id(ALICE),
      true,
      1,
    ));
  }
  assert_ok!(<Assets as FungiblesMutate<_>>::mint_into(
    veto_asset, &ALICE, 100,
  ));
  submit_root_action_proposal(item_id, payload_hash);
  code_hash
}

fn governance_metadata_v16() -> RuntimeMetadataV16 {
  use codec::DecodeAll;
  use polkadot_sdk::frame_support::__private::metadata::{
    RuntimeMetadata, RuntimeMetadataPrefixed,
  };
  let bytes = Runtime::metadata_at_version(16).expect("native v16 metadata");
  let RuntimeMetadataPrefixed(_, RuntimeMetadata::V16(metadata)) =
    RuntimeMetadataPrefixed::decode_all(&mut &bytes[..]).unwrap()
  else {
    panic!("expected runtime metadata v16")
  };
  metadata
}

fn assert_protection_views_v16(domain: u32, item: u32, account: crate::AccountId) {
  use codec::DecodeAll;
  use polkadot_sdk::frame_support::view_functions::ViewFunctionId;
  let metadata = governance_metadata_v16();
  let pallet = metadata
    .pallets
    .iter()
    .find(|p| p.name == "Governance")
    .unwrap();
  for (name, args, expected) in [
    (
      "account_governance_power_view",
      (domain, item, &account).encode(),
      Governance::account_governance_power_view(domain, item, account).encode(),
    ),
    (
      "proposal_vote_tally",
      (domain, item).encode(),
      Governance::proposal_vote_tally(domain, item).encode(),
    ),
    (
      "proposal_urgent_eligibility",
      (domain, item).encode(),
      Governance::proposal_urgent_eligibility(domain, item).encode(),
    ),
  ] {
    let view = pallet
      .view_functions
      .iter()
      .find(|v| v.name == name)
      .expect(name);
    let id = ViewFunctionId::decode_all(&mut &view.id[..]).unwrap();
    assert_eq!(
      Runtime::execute_view_function(id, args).expect(name),
      expected,
      "{name}"
    );
  }
}

// A normalized and an exact authorization have the same SCALE payload shape.
// Resolve the emitted indices in metadata before interpreting either pair.
fn assert_single_urgency_v16(expected: RuntimeEvent) {
  use pallet_governance::Event;
  use polkadot_sdk::frame_support::__private::scale_info::TypeDef;
  let events = urgency_decisions();
  assert_eq!(events.as_slice(), std::slice::from_ref(&expected));
  let wire = events[0].encode();
  let metadata = governance_metadata_v16();
  let pallet = metadata
    .pallets
    .iter()
    .find(|p| p.index == wire[0])
    .unwrap();
  assert_eq!(pallet.name, "Governance");
  let ty = metadata
    .types
    .resolve(pallet.event.as_ref().unwrap().ty.id)
    .unwrap();
  let TypeDef::Variant(variants) = &ty.type_def else {
    panic!("Governance event enum")
  };
  let variant = variants
    .variants
    .iter()
    .find(|v| v.index == wire[1])
    .unwrap();
  let (name, fields, payload): (_, &[&str], _) = match expected {
    RuntimeEvent::Governance(Event::ProposalUrgentAuthorized {
      domain,
      item_id,
      authorization_epoch,
      pass_weight,
      total_protection_supply,
    }) => (
      "ProposalUrgentAuthorized",
      &[
        "domain",
        "item_id",
        "authorization_epoch",
        "pass_weight",
        "total_protection_supply",
      ],
      (
        domain,
        item_id,
        authorization_epoch,
        pass_weight,
        total_protection_supply,
      )
        .encode(),
    ),
    RuntimeEvent::Governance(Event::ProposalExactUrgentAuthorized {
      domain,
      item_id,
      authorization_epoch,
      exact_pass_backing,
      exact_eligible_supply,
    }) => (
      "ProposalExactUrgentAuthorized",
      &[
        "domain",
        "item_id",
        "authorization_epoch",
        "exact_pass_backing",
        "exact_eligible_supply",
      ],
      (
        domain,
        item_id,
        authorization_epoch,
        exact_pass_backing,
        exact_eligible_supply,
      )
        .encode(),
    ),
    RuntimeEvent::Governance(Event::ProposalExactUrgencyUnavailable {
      domain,
      item_id,
      reason,
    }) => (
      "ProposalExactUrgencyUnavailable",
      &["domain", "item_id", "reason"],
      (domain, item_id, reason).encode(),
    ),
    _ => panic!("expected an urgency decision"),
  };
  assert_eq!(variant.name, name);
  let names: Vec<_> = variant
    .fields
    .iter()
    .map(|f| f.name.as_deref().unwrap())
    .collect();
  assert_eq!(names, fields, "{name}");
  assert_eq!(&wire[2..], payload);
}

fn urgency_decisions() -> Vec<RuntimeEvent> {
  use pallet_governance::Event;

  System::events()
    .into_iter()
    .map(|record| record.event)
    .filter(|event| {
      matches!(
        event,
        RuntimeEvent::Governance(
          Event::ProposalExactUrgentAuthorized { .. }
            | Event::ProposalUrgentAuthorized { .. }
            | Event::ProposalExactUrgencyUnavailable { .. }
        )
      )
    })
    .collect()
}

#[test]
fn exact_pass_uses_live_veto_supply_and_frozen_custody_across_normalization_cap() {
  use crate::configs::governance_config::{
    RuntimeProposalUrgentPolicyProvider as Policy, governance_vote_power_custody_account,
    with_exact_unanimity,
  };
  use pallet_governance::{
    Event, ProposalPayloadKind, ProposalUrgentPolicyProvider, ProposalVoteKind, U256,
  };

  let domain = PROTOCOL_GOVERNANCE_DOMAIN;
  let item_id = 134;
  let asset = primitives::ecosystem::protocol_tokens::VETO_ASSET_ID;
  let cap = u128::from(u64::MAX / 7);
  let enabled = || Policy::requires_exact_unanimity(domain, ProposalPayloadKind::L1RootAction);
  assert!(!enabled());
  with_exact_unanimity(|| {
    assert!(enabled());
    assert!(!Policy::requires_exact_unanimity(
      domain,
      ProposalPayloadKind::Intent
    ));
    assert!(!Policy::requires_exact_unanimity(
      TACTICAL_GOVERNANCE_DOMAIN,
      ProposalPayloadKind::L1RootAction
    ));
    // Same splits as the normalized controls, plus a full-width supply.
    for (high, low, grow) in [
      (cap, 1, false),
      (cap - 1, 2, false),
      (u128::MAX - 1, 1, false),
      (cap - 1, 1, true),
    ] {
      new_test_ext().execute_with(|| {
        let code_hash = prepare_veto_holder_runtime_upgrade_proposal(item_id);
        let ordinary = Governance::proposal_scheduled_maturity_epoch(domain, item_id).unwrap();
        let custody = governance_vote_power_custody_account();
        let mint = |who, amount| <Assets as FungiblesMutate<_>>::mint_into(asset, who, amount);
        let pass = |who| {
          Governance::cast_vote(
            RuntimeOrigin::signed(who),
            domain,
            item_id,
            ProposalVoteKind::Pass,
          )
        };
        assert_ok!(mint(&ALICE, high - 100));
        assert_ok!(mint(&BOB, low));
        assert_ok!(pass(ALICE));
        let first = Governance::proposal_votes(domain, item_id).unwrap();
        assert_eq!(first.passes[0].exact_backing, Some(U256::from(high)));
        assert_eq!(Assets::balance(asset, &custody), high);
        assert_eq!(
          Governance::proposal_urgent_authorized_at(domain, item_id),
          None
        );
        if grow {
          assert_ok!(mint(&BOB, 1));
          assert_ok!(mint(&CHARLIE, 1));
        }
        let supply = <Assets as FungiblesInspect<_>>::total_issuance(asset);
        assert_eq!(supply, high + low + if grow { 2 } else { 0 });
        assert_ok!(pass(BOB));
        assert_eq!(
          Governance::vote_power_custody(ALICE, asset).unwrap().amount,
          high
        );
        assert_eq!(
          Governance::vote_power_custody(BOB, asset).unwrap().amount,
          low + u128::from(grow)
        );
        assert_eq!(Assets::balance(asset, &custody), supply - u128::from(grow));
        if grow {
          let votes = Governance::proposal_votes(domain, item_id).unwrap();
          assert_eq!(votes.passes.len(), 2);
          assert_eq!(votes.passes[0], first.passes[0]);
          assert_eq!(votes.passes[1].exact_backing, Some(U256::from(2)));
          assert_eq!(
            u128::from(votes.passes[0].raw_power + votes.passes[1].raw_power),
            cap
          );
          assert_eq!(Assets::balance(asset, &CHARLIE), 1);
          assert_eq!(
            Governance::proposal_scheduled_maturity_epoch(domain, item_id),
            Some(ordinary)
          );
          assert_eq!(
            Governance::proposal_urgent_authorized_at(domain, item_id),
            None
          );
          assert_eq!(Governance::authorized_runtime_upgrade(), None);
          assert_eq!(
            Governance::finalized_proposal_outcome(domain, item_id),
            None
          );
          assert!(!System::events().iter().any(|e| matches!(
            e.event,
            RuntimeEvent::Governance(Event::ProposalExactUrgentAuthorized { .. })
          )));
          assert_ok!(pass(CHARLIE));
          assert_eq!(Assets::balance(asset, &custody), supply);
        }
        assert_eq!(
          Governance::authorized_runtime_upgrade(),
          Some(pallet_governance::AuthorizedRuntimeUpgrade {
            code_hash,
            check_version: true
          })
        );
        assert!(Governance::proposal_votes(domain, item_id).is_none());
        assert!(Governance::active_proposal(domain, item_id).is_none());
        assert!(
          pallet_governance::ProposalMaturityReservedAt::<Runtime>::get(domain, item_id).is_none()
        );
        assert_eq!(
          urgency_decisions(),
          vec![RuntimeEvent::Governance(
            Event::ProposalExactUrgentAuthorized {
              domain,
              item_id,
              authorization_epoch: 1,
              exact_pass_backing: U256::from(supply),
              exact_eligible_supply: U256::from(supply),
            }
          )]
        );
      });
    }
  });
  assert!(!enabled());
}

// Boundary discriminator for the protection normalization cap. This pins the current
// accepted-zero-ballot behavior at T=C+1; it does not claim that behavior is intended policy.
#[test]
fn protection_normalization_cap_boundary_accepts_zero_unit_ballot_without_unanimity() {
  use crate::configs::governance_config::{
    ProposalEnactmentDelay, RuntimeVetoVotePowerProvider, governance_vote_power_custody_account,
  };
  use pallet_governance::{
    ProposalEnactmentOutcome, ProposalExecutionDetail, ProposalExecutionSuccessDetail,
    ProposalVoteKind, U256, VetoVotePowerProvider, VotePowerCustodyPosition,
  };

  let cap = u64::MAX / 7;
  for (item_id, total_issuance, high_balance, expected_high_raw, expected_unit_raw) in [
    (131u32, u128::from(cap), u128::from(cap - 1), cap - 1, 1u64),
    (132u32, u128::from(cap) + 1, u128::from(cap), cap - 1, 0u64),
  ] {
    new_test_ext().execute_with(|| {
      let domain = PROTOCOL_GOVERNANCE_DOMAIN;
      let veto_asset = primitives::ecosystem::protocol_tokens::VETO_ASSET_ID;
      let code_hash = prepare_veto_holder_runtime_upgrade_proposal(item_id);
      assert_eq!(Assets::balance(veto_asset, &ALICE), 100);
      assert_ok!(<Assets as FungiblesMutate<_>>::mint_into(
        veto_asset,
        &ALICE,
        high_balance - 100,
      ));
      assert_ok!(<Assets as FungiblesMutate<_>>::mint_into(
        veto_asset, &BOB, 1,
      ));
      assert_eq!(
        <Assets as FungiblesInspect<_>>::total_issuance(veto_asset),
        total_issuance
      );
      assert_eq!(RuntimeVetoVotePowerProvider::total_issuance(domain), cap);
      assert_eq!(
        RuntimeVetoVotePowerProvider::raw_vote_weight(domain, &ALICE),
        expected_high_raw
      );
      assert_eq!(
        RuntimeVetoVotePowerProvider::raw_vote_weight(domain, &BOB),
        expected_unit_raw
      );

      let now = System::block_number();
      assert_eq!(now, 1);
      let timing = Governance::proposal_timing(domain, item_id).unwrap();
      let expected_lock_until = timing.ordinary_primary_close_epoch + ProposalEnactmentDelay::get();
      let custody_account = governance_vote_power_custody_account();
      assert_eq!(Assets::balance(veto_asset, &custody_account), 0);

      assert_ok!(Governance::cast_vote(
        RuntimeOrigin::signed(ALICE),
        domain,
        item_id,
        ProposalVoteKind::Pass,
      ));
      assert_eq!(Assets::balance(veto_asset, &ALICE), 0);
      assert_eq!(Assets::balance(veto_asset, &BOB), 1);
      assert_eq!(Assets::balance(veto_asset, &custody_account), high_balance);
      assert_eq!(
        Governance::vote_power_custody(ALICE, veto_asset),
        Some(VotePowerCustodyPosition {
          amount: high_balance,
          lock_until: expected_lock_until,
        })
      );
      let after_high =
        Governance::proposal_votes(domain, item_id).expect("high holder ballot is stored");
      assert_eq!(after_high.passes.len(), 1);
      assert_eq!(after_high.passes[0].account, ALICE);
      assert_eq!(
        U256::from(after_high.passes[0].raw_power),
        U256::from(expected_high_raw)
      );
      assert_eq!(
        U256::from(after_high.passes[0].weight),
        U256::from(expected_high_raw) * U256::from(7u64)
      );
      assert_eq!(
        Governance::finalized_proposal_outcome(domain, item_id),
        None
      );
      assert_eq!(
        Governance::proposal_urgent_authorized_at(domain, item_id),
        None
      );
      assert_eq!(Governance::authorized_runtime_upgrade(), None);
      assert!(!System::events().iter().any(|record| matches!(
        record.event,
        RuntimeEvent::Governance(pallet_governance::Event::ProposalUrgentAuthorized { .. })
      )));

      assert_ok!(Governance::cast_vote(
        RuntimeOrigin::signed(BOB),
        domain,
        item_id,
        ProposalVoteKind::Pass,
      ));
      assert_eq!(Assets::balance(veto_asset, &ALICE), 0);
      assert_eq!(Assets::balance(veto_asset, &BOB), 0);
      assert_eq!(
        Assets::balance(veto_asset, &custody_account),
        total_issuance
      );
      assert_eq!(
        Governance::vote_power_custody(ALICE, veto_asset),
        Some(VotePowerCustodyPosition {
          amount: high_balance,
          lock_until: expected_lock_until,
        })
      );
      assert_eq!(
        Governance::vote_power_custody(BOB, veto_asset),
        Some(VotePowerCustodyPosition {
          amount: 1,
          lock_until: expected_lock_until,
        })
      );

      let events = System::events();
      if total_issuance == u128::from(cap) {
        assert_eq!(
          Governance::finalized_proposal_outcome(domain, item_id),
          Some(approved_outcome(
            now,
            0,
            ProposalEnactmentOutcome::Enacted { epoch: now },
          ))
        );
        assert_eq!(
          Governance::authorized_runtime_upgrade(),
          Some(pallet_governance::AuthorizedRuntimeUpgrade {
            code_hash,
            check_version: true,
          })
        );
        assert_eq!(
          Governance::proposal_execution_detail(domain, item_id),
          Some(ProposalExecutionDetail::Succeeded(
            ProposalExecutionSuccessDetail::RuntimeUpgradeAuthorized { code_hash }
          ))
        );
        assert!(Governance::proposal_votes(domain, item_id).is_none());
        assert!(!pallet_governance::ActiveProposals::<Runtime>::contains_key(domain, item_id));
        assert!(events.iter().any(|record| {
          record.event
            == RuntimeEvent::Governance(pallet_governance::Event::ProposalUrgentAuthorized {
              domain,
              item_id,
              authorization_epoch: now,
              pass_weight: U256::from(cap),
              total_protection_supply: U256::from(cap),
            })
        }));
      } else {
        let votes = Governance::proposal_votes(domain, item_id)
          .expect("zero-normalized unit ballot is accepted, not refused or rolled back");
        assert_eq!(votes.passes.len(), 2);
        assert_eq!(votes.passes[0].account, ALICE);
        assert_eq!(votes.passes[1].account, BOB);
        assert_eq!(U256::from(votes.passes[1].raw_power), U256::zero());
        assert_eq!(U256::from(votes.passes[1].weight), U256::zero());
        let pass_raw = votes
          .passes
          .iter()
          .try_fold(U256::zero(), |total, ballot| {
            total.checked_add(U256::from(ballot.raw_power))
          })
          .unwrap();
        assert_eq!(pass_raw, U256::from(cap - 1));
        assert_eq!(
          U256::from(RuntimeVetoVotePowerProvider::total_issuance(domain)),
          U256::from(cap)
        );
        assert!(pass_raw < U256::from(cap));
        assert_eq!(
          Governance::finalized_proposal_outcome(domain, item_id),
          None
        );
        assert_eq!(
          Governance::proposal_urgent_authorized_at(domain, item_id),
          None
        );
        assert_eq!(Governance::authorized_runtime_upgrade(), None);
        assert!(pallet_governance::ActiveProposals::<Runtime>::contains_key(
          domain, item_id
        ));
        assert!(!events.iter().any(|record| matches!(
          record.event,
          RuntimeEvent::Governance(
            pallet_governance::Event::ProposalUrgentAuthorized { .. }
              | pallet_governance::Event::ProposalUrgentAccelerationRefused { .. }
              | pallet_governance::Event::ProposalRuntimeUpgradeAuthorized { .. }
          )
        )));
        assert!(events.iter().any(|record| matches!(
          &record.event,
          RuntimeEvent::Governance(pallet_governance::Event::ProposalVoteCast {
            domain: event_domain,
            item_id: event_item_id,
            account,
            vote: ProposalVoteKind::Pass,
            replaced_vote: None,
            pass_count: 2,
            ..
          }) if *event_domain == domain && *event_item_id == item_id && account == &BOB
        )));
      }
    });
  }
}

// Synthetic issuance constructed solely to expose normalization floor arithmetic at T=C+1.
// Both holders produce positive normalized power yet still cannot reach the normalized cap.
// This pins the current arithmetic behavior; it does not endorse it as intended policy.
#[test]
fn protection_normalization_cap_boundary_separates_floor_loss_from_zero_ballot() {
  use crate::configs::governance_config::{
    ProposalEnactmentDelay, RuntimeVetoVotePowerProvider, governance_vote_power_custody_account,
  };
  use pallet_governance::{
    ProposalVoteKind, U256, VetoVotePowerProvider, VotePowerCustodyPosition,
  };

  let cap = u64::MAX / 7;
  let total_issuance = u128::from(cap) + 1;
  let high_balance = u128::from(cap - 1);
  let expected_high_raw = cap - 2;
  let expected_low_raw = 1u64;

  new_test_ext().execute_with(|| {
    let domain = PROTOCOL_GOVERNANCE_DOMAIN;
    let item_id = 133;
    let veto_asset = primitives::ecosystem::protocol_tokens::VETO_ASSET_ID;
    let _code_hash = prepare_veto_holder_runtime_upgrade_proposal(item_id);
    assert_eq!(Assets::balance(veto_asset, &ALICE), 100);
    assert_ok!(<Assets as FungiblesMutate<_>>::mint_into(
      veto_asset,
      &ALICE,
      high_balance - 100,
    ));
    assert_ok!(<Assets as FungiblesMutate<_>>::mint_into(
      veto_asset, &BOB, 2,
    ));
    assert_eq!(
      <Assets as FungiblesInspect<_>>::total_issuance(veto_asset),
      total_issuance
    );
    assert_eq!(RuntimeVetoVotePowerProvider::total_issuance(domain), cap);
    assert_eq!(
      RuntimeVetoVotePowerProvider::raw_vote_weight(domain, &ALICE),
      expected_high_raw
    );
    assert_eq!(
      RuntimeVetoVotePowerProvider::raw_vote_weight(domain, &BOB),
      expected_low_raw
    );
    assert!(expected_high_raw > 0);
    assert!(expected_low_raw > 0);

    let now = System::block_number();
    assert_eq!(now, 1);
    let timing = Governance::proposal_timing(domain, item_id).unwrap();
    let expected_lock_until = timing.ordinary_primary_close_epoch + ProposalEnactmentDelay::get();
    let custody_account = governance_vote_power_custody_account();
    assert_eq!(Assets::balance(veto_asset, &custody_account), 0);

    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(ALICE),
      domain,
      item_id,
      ProposalVoteKind::Pass,
    ));
    assert_eq!(Assets::balance(veto_asset, &ALICE), 0);
    assert_eq!(Assets::balance(veto_asset, &BOB), 2);
    assert_eq!(Assets::balance(veto_asset, &custody_account), high_balance);
    assert_eq!(
      Governance::vote_power_custody(ALICE, veto_asset),
      Some(VotePowerCustodyPosition {
        amount: high_balance,
        lock_until: expected_lock_until,
      })
    );
    let after_high =
      Governance::proposal_votes(domain, item_id).expect("high holder ballot is stored");
    assert_eq!(after_high.passes.len(), 1);
    assert_eq!(
      U256::from(after_high.passes[0].raw_power),
      U256::from(expected_high_raw)
    );
    assert_eq!(
      Governance::finalized_proposal_outcome(domain, item_id),
      None
    );
    assert_eq!(
      Governance::proposal_urgent_authorized_at(domain, item_id),
      None
    );
    assert_eq!(Governance::authorized_runtime_upgrade(), None);
    assert!(pallet_governance::ActiveProposals::<Runtime>::contains_key(
      domain, item_id
    ));

    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(BOB),
      domain,
      item_id,
      ProposalVoteKind::Pass,
    ));
    assert_eq!(Assets::balance(veto_asset, &ALICE), 0);
    assert_eq!(Assets::balance(veto_asset, &BOB), 0);
    assert_eq!(
      Assets::balance(veto_asset, &custody_account),
      total_issuance
    );
    assert_eq!(
      Governance::vote_power_custody(ALICE, veto_asset),
      Some(VotePowerCustodyPosition {
        amount: high_balance,
        lock_until: expected_lock_until,
      })
    );
    assert_eq!(
      Governance::vote_power_custody(BOB, veto_asset),
      Some(VotePowerCustodyPosition {
        amount: 2,
        lock_until: expected_lock_until,
      })
    );

    let votes = Governance::proposal_votes(domain, item_id)
      .expect("both positive normalized holders remain on the active proposal");
    assert_eq!(votes.passes.len(), 2);
    assert_eq!(votes.passes[0].account, ALICE);
    assert_eq!(
      U256::from(votes.passes[0].raw_power),
      U256::from(expected_high_raw)
    );
    assert_eq!(votes.passes[1].account, BOB);
    assert_eq!(
      U256::from(votes.passes[1].raw_power),
      U256::from(expected_low_raw)
    );
    let pass_raw = votes
      .passes
      .iter()
      .try_fold(U256::zero(), |total, ballot| {
        total.checked_add(U256::from(ballot.raw_power))
      })
      .unwrap();
    assert_eq!(pass_raw, U256::from(cap - 1));
    assert_eq!(
      U256::from(RuntimeVetoVotePowerProvider::total_issuance(domain)),
      U256::from(cap)
    );
    assert!(pass_raw < U256::from(cap));
    assert_eq!(
      Governance::finalized_proposal_outcome(domain, item_id),
      None
    );
    assert_eq!(
      Governance::proposal_urgent_authorized_at(domain, item_id),
      None
    );
    assert_eq!(Governance::authorized_runtime_upgrade(), None);
    assert!(pallet_governance::ActiveProposals::<Runtime>::contains_key(
      domain, item_id
    ));
    let events = System::events();
    assert!(!events.iter().any(|record| matches!(
      record.event,
      RuntimeEvent::Governance(
        pallet_governance::Event::ProposalUrgentAuthorized { .. }
          | pallet_governance::Event::ProposalUrgentAccelerationRefused { .. }
          | pallet_governance::Event::ProposalRuntimeUpgradeAuthorized { .. }
      )
    )));
    assert!(events.iter().any(|record| matches!(
      &record.event,
      RuntimeEvent::Governance(pallet_governance::Event::ProposalVoteCast {
        domain: event_domain,
        item_id: event_item_id,
        account,
        vote: ProposalVoteKind::Pass,
        replaced_vote: None,
        pass_count: 2,
        ..
      }) if *event_domain == domain && *event_item_id == item_id && account == &BOB
    )));
  });
}

// At supply 2C, 100 and 101 both normalize to 50. A second proposal can bring
// aggregate custody to 101 without changing the first proposal's frozen ballot.
fn prepare_normalization_collision(early: bool) -> crate::Hash {
  use pallet_governance::ProposalVoteKind;
  let supply = 2 * u128::from(u64::MAX / 7);
  let asset = primitives::ecosystem::protocol_tokens::VETO_ASSET_ID;
  let domain = PROTOCOL_GOVERNANCE_DOMAIN;
  let code_hash = prepare_veto_holder_runtime_upgrade_proposal(135);
  submit_root_action_proposal(136, crate::Hash::repeat_byte(27));
  assert_ok!(<Assets as FungiblesMutate<_>>::mint_into(
    asset,
    &BOB,
    supply - 101,
  ));
  assert_ok!(<Assets as FungiblesMutate<_>>::mint_into(
    asset, &CHARLIE, 1
  ));
  let transfer = || {
    assert_ok!(<Assets as FungiblesMutate<_>>::transfer(
      asset,
      &CHARLIE,
      &ALICE,
      1,
      Preservation::Expendable,
    ));
  };
  if early {
    transfer();
  }
  let pass = |item| {
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(ALICE),
      domain,
      item,
      ProposalVoteKind::Pass,
    ));
  };
  pass(135);
  let frozen = Governance::vote_power_custody(ALICE, asset).unwrap().amount;
  if !early {
    transfer();
  }
  pass(136);
  let position = Governance::vote_power_custody(ALICE, asset).unwrap();
  assert_eq!(position.amount, 101);
  assert_eq!(Assets::balance(asset, &ALICE), 0);
  assert_eq!(
    <Assets as FungiblesInspect<_>>::total_issuance(asset),
    supply
  );
  assert_eq!(frozen + Assets::balance(asset, &BOB) == supply, early);
  code_hash
}

#[test]
fn protection_normalization_cap_boundary_custody_cannot_recover_frozen_backing() {
  let history = |early: bool| {
    new_test_ext().execute_with(|| {
      prepare_normalization_collision(early);
      let asset = primitives::ecosystem::protocol_tokens::VETO_ASSET_ID;
      let position = Governance::vote_power_custody(ALICE, asset).unwrap();
      let ballot = Governance::proposal_votes(PROTOCOL_GOVERNANCE_DOMAIN, 135)
        .unwrap()
        .passes[0]
        .clone();
      assert_eq!(ballot.raw_power, 50u64);
      assert_eq!(ballot.exact_backing, None);
      (ballot, position)
    })
  };
  assert_eq!(history(true), history(false));
}

#[test]
fn exact_policy_switch_cannot_backfill_a_live_normalized_pass() {
  use crate::configs::governance_config::with_exact_unanimity;
  use pallet_governance::{Event, ExactUrgencyUnavailable, ProposalVoteKind, U256};

  let domain = PROTOCOL_GOVERNANCE_DOMAIN;
  let item_id = 135;
  let asset = primitives::ecosystem::protocol_tokens::VETO_ASSET_ID;
  for early in [true, false] {
    new_test_ext().execute_with(|| {
      // Same storage layout throughout. Change only the test policy, not the ballots.
      prepare_normalization_collision(early);
      let first = Governance::proposal_votes(domain, item_id).unwrap().passes[0].clone();
      assert_eq!(first.exact_backing, None);
      let ordinary = Governance::proposal_scheduled_maturity_epoch(domain, item_id).unwrap();
      let remaining = Assets::balance(asset, &BOB);
      with_exact_unanimity(|| {
        assert_ok!(Governance::cast_vote(
          RuntimeOrigin::signed(BOB),
          domain,
          item_id,
          ProposalVoteKind::Pass,
        ));
        let votes = Governance::proposal_votes(domain, item_id).unwrap();
        assert_eq!(votes.passes.len(), 2);
        assert_eq!(votes.passes[0], first);
        assert_eq!(votes.passes[1].exact_backing, Some(U256::from(remaining)));
        assert_eq!(
          Governance::vote_power_custody(BOB, asset).unwrap().amount,
          remaining
        );
        assert_eq!(
          Governance::proposal_scheduled_maturity_epoch(domain, item_id),
          Some(ordinary)
        );
        assert_eq!(
          Governance::proposal_urgent_authorized_at(domain, item_id),
          None
        );
        assert_eq!(Governance::authorized_runtime_upgrade(), None);
        assert_single_urgency_v16(RuntimeEvent::Governance(
          Event::ProposalExactUrgencyUnavailable {
            domain,
            item_id,
            reason: ExactUrgencyUnavailable::Backing,
          },
        ));
      });
    });
  }
}

#[test]
fn exact_pass_normalization_cap_collision_requires_replacement_to_refresh_backing() {
  use crate::configs::governance_config::{
    governance_vote_power_custody_account, with_exact_unanimity,
  };
  use pallet_governance::{Event, ProposalVoteKind, U256};
  let domain = PROTOCOL_GOVERNANCE_DOMAIN;
  let asset = primitives::ecosystem::protocol_tokens::VETO_ASSET_ID;
  let custody = governance_vote_power_custody_account();
  with_exact_unanimity(|| {
    for early in [true, false] {
      new_test_ext().execute_with(|| {
        let code_hash = prepare_normalization_collision(early);
        let supply = <Assets as FungiblesInspect<_>>::total_issuance(asset);
        let position = Governance::vote_power_custody(ALICE, asset).unwrap();
        let other = Governance::proposal_votes(domain, 136).unwrap();
        assert_eq!(other.passes[0].exact_backing, Some(U256::from(101)));
        let first = Governance::proposal_votes(domain, 135).unwrap().passes[0].clone();
        assert_eq!(first.raw_power, 50);
        assert_eq!(
          first.exact_backing,
          Some(U256::from(if early { 101 } else { 100 }))
        );
        // Both histories project the same normalized raw and time-weighted power.
        // Neither the widened fields nor eligibility disclose the exact decision.
        let power = Governance::account_governance_power_view(domain, 135, ALICE).unwrap();
        let frozen = power.frozen_protection_ballot.unwrap();
        assert_eq!(frozen.vote, ProposalVoteKind::Pass);
        assert_eq!(frozen.raw_power, U256::from(50));
        assert_eq!(frozen.weight, U256::from(350));
        assert_eq!(power.current_protection_raw_power, frozen.raw_power);
        assert_eq!(power.current_protection_weight, frozen.weight);
        let tally = Governance::proposal_vote_tally(domain, 135).unwrap();
        assert_eq!(tally.pass_weight, frozen.weight);
        assert_eq!(tally.veto_turnout_weight, frozen.weight);
        assert_eq!(
          Governance::proposal_urgent_eligibility(domain, 135),
          Some(true)
        );
        assert!(urgency_decisions().is_empty());
        assert_protection_views_v16(domain, 135, ALICE);
        let vote = |who, kind| Governance::cast_vote(RuntimeOrigin::signed(who), domain, 135, kind);
        // Charlie transferred his only unit. No custody position means no snapshot to freeze.
        assert_noop!(
          vote(CHARLIE, ProposalVoteKind::Pass),
          pallet_governance::Error::<Runtime>::ExactPassBackingUnavailable
        );
        assert_ok!(vote(BOB, ProposalVoteKind::Pass));
        assert_eq!(Assets::balance(asset, &custody), supply);
        if !early {
          // All issuance is in custody, but one unit backs only the second proposal.
          let votes = Governance::proposal_votes(domain, 135).unwrap();
          assert_eq!(votes.passes[0], first);
          assert_eq!(
            votes.passes[1].exact_backing,
            Some(U256::from(supply - 101))
          );
          assert_eq!(Governance::proposal_urgent_authorized_at(domain, 135), None);
          assert_eq!(Governance::authorized_runtime_upgrade(), None);
          assert_noop!(
            vote(ALICE, ProposalVoteKind::Pass),
            pallet_governance::Error::<Runtime>::ProposalVoteAlreadyCast
          );
          assert_ok!(vote(ALICE, ProposalVoteKind::Veto));
          let replaced = Governance::proposal_votes(domain, 135).unwrap();
          assert_eq!(replaced.passes.as_slice(), &votes.passes[1..]);
          assert_eq!(replaced.vetoes.len(), 1);
          assert_eq!(replaced.vetoes[0].account, ALICE);
          assert_eq!(replaced.vetoes[0].exact_backing, None);
          assert_eq!(Governance::authorized_runtime_upgrade(), None);
          assert!(urgency_decisions().is_empty());
          assert_ok!(vote(ALICE, ProposalVoteKind::Pass));
        }
        assert_eq!(Governance::vote_power_custody(ALICE, asset), Some(position));
        assert_eq!(Assets::balance(asset, &custody), supply);
        assert_eq!(
          Governance::proposal_votes(domain, 136).unwrap().encode(),
          other.encode()
        );
        assert!(Governance::proposal_votes(domain, 135).is_none());
        assert_eq!(
          Governance::authorized_runtime_upgrade(),
          Some(pallet_governance::AuthorizedRuntimeUpgrade {
            code_hash,
            check_version: true
          })
        );
        let authorization = RuntimeEvent::Governance(Event::ProposalExactUrgentAuthorized {
          domain,
          item_id: 135,
          authorization_epoch: 1,
          exact_pass_backing: U256::from(supply),
          exact_eligible_supply: U256::from(supply),
        });
        assert_single_urgency_v16(authorization);
        // Eligibility follows retained metadata, not active ballots or an outstanding decision.
        assert_eq!(
          Governance::proposal_urgent_eligibility(domain, 135),
          Some(true)
        );
        assert_protection_views_v16(domain, 135, ALICE);
        assert!(Governance::proposal_vote_tally(domain, 135).is_none());
        assert!(Governance::account_governance_power_view(domain, 135, ALICE).is_none());
      });
    }
  });
}

// Synthetic issuance growth between signed Pass ballots exposes the gap between stored
// per-vote numerators and the live denominator while an unvoted holder keeps one unit.
// This pins the current arithmetic behavior; it does not endorse it as intended policy.
#[test]
fn protection_normalization_cap_boundary_accepts_unvoted_holder_after_issuance_growth() {
  use crate::configs::governance_config::{
    ProposalEnactmentDelay, RuntimeVetoVotePowerProvider, governance_vote_power_custody_account,
  };
  use pallet_governance::{
    ProposalEnactmentOutcome, ProposalExecutionDetail, ProposalExecutionSuccessDetail,
    ProposalVoteKind, U256, VetoVotePowerProvider, VotePowerCustodyPosition,
  };

  let cap = u64::MAX / 7;
  let high_balance = u128::from(cap - 1);
  let initial_issuance = u128::from(cap);
  let grown_issuance = u128::from(cap) + 2;

  new_test_ext().execute_with(|| {
    let domain = PROTOCOL_GOVERNANCE_DOMAIN;
    let item_id = 134;
    let veto_asset = primitives::ecosystem::protocol_tokens::VETO_ASSET_ID;
    let code_hash = prepare_veto_holder_runtime_upgrade_proposal(item_id);
    assert_eq!(Assets::balance(veto_asset, &ALICE), 100);
    assert_ok!(<Assets as FungiblesMutate<_>>::mint_into(
      veto_asset,
      &ALICE,
      high_balance - 100,
    ));
    assert_ok!(<Assets as FungiblesMutate<_>>::mint_into(
      veto_asset, &BOB, 1,
    ));
    assert_eq!(
      <Assets as FungiblesInspect<_>>::total_issuance(veto_asset),
      initial_issuance
    );
    assert_eq!(RuntimeVetoVotePowerProvider::total_issuance(domain), cap);
    assert_eq!(
      RuntimeVetoVotePowerProvider::raw_vote_weight(domain, &ALICE),
      cap - 1
    );
    assert_eq!(
      RuntimeVetoVotePowerProvider::raw_vote_weight(domain, &BOB),
      1
    );

    let now = System::block_number();
    assert_eq!(now, 1);
    let timing = Governance::proposal_timing(domain, item_id).unwrap();
    let expected_lock_until = timing.ordinary_primary_close_epoch + ProposalEnactmentDelay::get();
    let custody_account = governance_vote_power_custody_account();
    assert_eq!(Assets::balance(veto_asset, &custody_account), 0);

    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(ALICE),
      domain,
      item_id,
      ProposalVoteKind::Pass,
    ));
    assert_eq!(Assets::balance(veto_asset, &ALICE), 0);
    assert_eq!(Assets::balance(veto_asset, &BOB), 1);
    assert_eq!(Assets::balance(veto_asset, &CHARLIE), 0);
    assert_eq!(Assets::balance(veto_asset, &custody_account), high_balance);
    assert_eq!(
      Governance::vote_power_custody(ALICE, veto_asset),
      Some(VotePowerCustodyPosition {
        amount: high_balance,
        lock_until: expected_lock_until,
      })
    );
    let after_high =
      Governance::proposal_votes(domain, item_id).expect("first pass ballot is stored");
    assert_eq!(after_high.passes.len(), 1);
    assert_eq!(after_high.passes[0].account, ALICE);
    assert_eq!(
      U256::from(after_high.passes[0].raw_power),
      U256::from(cap - 1)
    );
    assert_eq!(
      U256::from(after_high.passes[0].weight),
      U256::from(cap - 1) * U256::from(7u64)
    );
    assert_eq!(
      Governance::finalized_proposal_outcome(domain, item_id),
      None
    );
    assert_eq!(
      Governance::proposal_urgent_authorized_at(domain, item_id),
      None
    );
    assert_eq!(Governance::authorized_runtime_upgrade(), None);

    // Grow issuance after Alice's ballot while leaving an unvoted holder positive.
    assert_ok!(<Assets as FungiblesMutate<_>>::mint_into(
      veto_asset, &BOB, 1,
    ));
    assert_ok!(<Assets as FungiblesMutate<_>>::mint_into(
      veto_asset, &CHARLIE, 1,
    ));
    assert_eq!(
      <Assets as FungiblesInspect<_>>::total_issuance(veto_asset),
      grown_issuance
    );
    assert_eq!(Assets::balance(veto_asset, &BOB), 2);
    assert_eq!(Assets::balance(veto_asset, &CHARLIE), 1);
    assert_eq!(RuntimeVetoVotePowerProvider::total_issuance(domain), cap);
    // A live re-normalization would shrink Alice's power; the stored ballot keeps its old value.
    assert_eq!(
      RuntimeVetoVotePowerProvider::raw_vote_weight(domain, &ALICE),
      cap - 3
    );
    assert_eq!(
      RuntimeVetoVotePowerProvider::raw_vote_weight(domain, &BOB),
      1
    );
    assert_eq!(
      RuntimeVetoVotePowerProvider::raw_vote_weight(domain, &CHARLIE),
      0
    );
    let after_mint =
      Governance::proposal_votes(domain, item_id).expect("stored ballot survives issuance growth");
    assert_eq!(after_mint.passes.len(), 1);
    assert_eq!(
      U256::from(after_mint.passes[0].raw_power),
      U256::from(cap - 1)
    );
    assert_eq!(
      Governance::finalized_proposal_outcome(domain, item_id),
      None
    );

    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(BOB),
      domain,
      item_id,
      ProposalVoteKind::Pass,
    ));
    assert_eq!(Assets::balance(veto_asset, &ALICE), 0);
    assert_eq!(Assets::balance(veto_asset, &BOB), 0);
    assert_eq!(Assets::balance(veto_asset, &CHARLIE), 1);
    assert_eq!(
      Assets::balance(veto_asset, &custody_account),
      u128::from(cap) + 1
    );
    assert_eq!(
      <Assets as FungiblesInspect<_>>::total_issuance(veto_asset),
      grown_issuance
    );
    assert_eq!(
      Governance::vote_power_custody(ALICE, veto_asset),
      Some(VotePowerCustodyPosition {
        amount: high_balance,
        lock_until: expected_lock_until,
      })
    );
    assert_eq!(
      Governance::vote_power_custody(BOB, veto_asset),
      Some(VotePowerCustodyPosition {
        amount: 2,
        lock_until: expected_lock_until,
      })
    );
    assert!(Governance::vote_power_custody(CHARLIE, veto_asset).is_none());
    // Represented custody C+1 and unvoted balance 1 remain below grown issuance C+2, yet
    // stored numerators (C-1) + 1 equal the clamped normalized supply C.
    assert!(Assets::balance(veto_asset, &custody_account) < grown_issuance);
    assert_eq!(
      Governance::finalized_proposal_outcome(domain, item_id),
      Some(approved_outcome(
        now,
        0,
        ProposalEnactmentOutcome::Enacted { epoch: now },
      ))
    );
    assert_eq!(
      Governance::authorized_runtime_upgrade(),
      Some(pallet_governance::AuthorizedRuntimeUpgrade {
        code_hash,
        check_version: true,
      })
    );
    assert_eq!(
      Governance::proposal_execution_detail(domain, item_id),
      Some(ProposalExecutionDetail::Succeeded(
        ProposalExecutionSuccessDetail::RuntimeUpgradeAuthorized { code_hash }
      ))
    );
    assert!(Governance::proposal_votes(domain, item_id).is_none());
    assert!(!pallet_governance::ActiveProposals::<Runtime>::contains_key(domain, item_id));
    assert_single_urgency_v16(RuntimeEvent::Governance(
      pallet_governance::Event::ProposalUrgentAuthorized {
        domain,
        item_id,
        authorization_epoch: now,
        pass_weight: U256::from(cap),
        total_protection_supply: U256::from(cap),
      },
    ));
    let events = System::events();
    assert!(events.iter().any(|record| {
      record.event
        == RuntimeEvent::Governance(pallet_governance::Event::ProposalRuntimeUpgradeAuthorized {
          domain,
          item_id,
          approved_epoch: now,
          executed_epoch: now,
          code_hash,
        })
    }));
  });
}

#[test]
fn unanimous_runtime_upgrade_pass_survives_full_urgent_calendar() {
  use crate::configs::governance_config::{
    MaxMaturingProposalsPerEpoch, ProposalUrgentVotingPeriod,
  };
  use pallet_governance::{MaturingProposalTouch, ProposalMaturityBuckets};

  new_test_ext().execute_with(|| {
    let domain = PROTOCOL_GOVERNANCE_DOMAIN;
    let item_id = 115;
    let code_hash = prepare_veto_holder_runtime_upgrade_proposal(item_id);
    let ordinary = Governance::proposal_scheduled_maturity_epoch(domain, item_id).unwrap();
    let now = System::block_number();
    let urgent = now + ProposalUrgentVotingPeriod::get();
    assert!(urgent < ordinary);
    // Synthetic occupancy isolates the writer; no claim about signed saturation.
    let mut peers = Governance::proposal_maturity_bucket(urgent);
    assert!(peers.is_empty());
    for i in 0..MaxMaturingProposalsPerEpoch::get() {
      peers
        .try_push(MaturingProposalTouch {
          domain,
          item_id: 900 + i,
        })
        .unwrap();
    }
    ProposalMaturityBuckets::<Runtime>::insert(urgent, &peers);
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(ALICE),
      domain,
      item_id,
      pallet_governance::ProposalVoteKind::Pass,
    ));
    System::assert_has_event(RuntimeEvent::Governance(
      pallet_governance::Event::ProposalUrgentAccelerationRefused {
        domain,
        item_id,
        authorization_epoch: now,
        reserved_maturity_epoch: Some(ordinary),
      },
    ));
    assert_eq!(Governance::proposal_maturity_bucket(urgent), peers);
    assert_eq!(
      Governance::proposal_scheduled_maturity_epoch(domain, item_id),
      None
    );
    let stale = Governance::proposal_maturity_bucket(ordinary);
    assert_eq!(stale.len(), 1);
    assert_eq!((stale[0].domain, stale[0].item_id), (domain, item_id));
    assert_eq!(
      Governance::finalized_proposal_outcome(domain, item_id),
      Some(approved_outcome(
        now,
        0,
        pallet_governance::ProposalEnactmentOutcome::Enacted { epoch: now },
      ))
    );
    assert_eq!(
      Governance::authorized_runtime_upgrade().unwrap().code_hash,
      code_hash
    );
  });
}

#[test]
fn veto_supply_locked_in_keyless_account_retires_unanimous_runtime_upgrade_path() {
  use polkadot_sdk::sp_runtime::traits::AccountIdConversion;

  new_test_ext().execute_with(|| {
    let veto_asset = primitives::ecosystem::protocol_tokens::VETO_ASSET_ID;
    prepare_veto_holder_runtime_upgrade_proposal(113);
    let keyless: crate::AccountId =
      polkadot_sdk::frame_support::PalletId(*b"deos/nul").into_account_truncating();
    assert_ok!(<Assets as FungiblesMutate<_>>::transfer(
      veto_asset,
      &ALICE,
      &keyless,
      1,
      Preservation::Expendable,
    ));
    assert_eq!(
      <Assets as FungiblesInspect<_>>::total_issuance(veto_asset),
      100
    );

    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(ALICE),
      PROTOCOL_GOVERNANCE_DOMAIN,
      113,
      pallet_governance::ProposalVoteKind::Pass,
    ));

    assert_eq!(
      Governance::finalized_proposal_outcome(PROTOCOL_GOVERNANCE_DOMAIN, 113),
      None
    );
    assert_eq!(Governance::authorized_runtime_upgrade(), None);
    assert!(!System::events().iter().any(|record| matches!(
      record.event,
      RuntimeEvent::Governance(pallet_governance::Event::ProposalUrgentAuthorized { .. })
    )));
  });
}

#[test]
fn burned_veto_supply_preserves_unanimous_runtime_upgrade_path() {
  use polkadot_sdk::frame_support::traits::tokens::{Fortitude, Precision};

  new_test_ext().execute_with(|| {
    let veto_asset = primitives::ecosystem::protocol_tokens::VETO_ASSET_ID;
    let code_hash = prepare_veto_holder_runtime_upgrade_proposal(114);
    assert_ok!(<Assets as FungiblesMutate<_>>::burn_from(
      veto_asset,
      &ALICE,
      1,
      Preservation::Expendable,
      Precision::Exact,
      Fortitude::Polite,
    ));
    assert_eq!(
      <Assets as FungiblesInspect<_>>::total_issuance(veto_asset),
      99
    );

    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(ALICE),
      PROTOCOL_GOVERNANCE_DOMAIN,
      114,
      pallet_governance::ProposalVoteKind::Pass,
    ));

    assert_eq!(
      Governance::finalized_proposal_outcome(PROTOCOL_GOVERNANCE_DOMAIN, 114),
      Some(approved_outcome(
        1,
        0,
        pallet_governance::ProposalEnactmentOutcome::Enacted { epoch: 1 },
      ))
    );
    assert_eq!(
      Governance::authorized_runtime_upgrade(),
      Some(pallet_governance::AuthorizedRuntimeUpgrade {
        code_hash,
        check_version: true,
      })
    );
  });
}

#[test]
fn runtime_exact_protection_backing_is_protocol_veto_scoped() {
  use crate::configs::governance_config::RuntimeVotePowerCustody;

  let veto_asset = primitives::ecosystem::protocol_tokens::VETO_ASSET_ID;
  let backing = |domain, lock_id, amount| {
    <RuntimeVotePowerCustody as pallet_governance::VotePowerCustody<
      crate::AccountId,
      u32,
      u32,
      crate::Balance,
    >>::exact_protection_backing(domain, lock_id, amount)
  };
  assert_eq!(
    backing(PROTOCOL_GOVERNANCE_DOMAIN, veto_asset, 0),
    Some(pallet_governance::U256::from(0u128))
  );
  assert_eq!(
    backing(PROTOCOL_GOVERNANCE_DOMAIN, veto_asset, u128::MAX),
    Some(pallet_governance::U256::from(u128::MAX))
  );
  assert_eq!(
    backing(
      PROTOCOL_GOVERNANCE_DOMAIN,
      primitives::ecosystem::protocol_tokens::BLDR_ASSET_ID,
      7
    ),
    None
  );
  assert_eq!(backing(TACTICAL_GOVERNANCE_DOMAIN, veto_asset, 7), None);
  assert_eq!(backing(PROTOCOL_GOVERNANCE_DOMAIN, 0, 7), None);
}

#[test]
fn immediate_veto_terminal_bucket_refusal_restores_state_then_recovers_next_epoch() {
  check_immediate_veto_recovery(PassPolicy::Normalized);
}

#[test]
fn exact_immediate_veto_terminal_refusal_and_retry_skip_supply_after_funded_pass() {
  crate::configs::governance_config::with_exact_unanimity(|| {
    check_immediate_veto_recovery(PassPolicy::Exact);
  });
}

fn check_immediate_veto_recovery(policy: PassPolicy) {
  use crate::configs::governance_config::{
    exact_supply_calls, governance_vote_power_custody_account,
  };
  use pallet_governance::{
    Event, FinalizedProposalOutcome, FinalizedProposalOutcomeExpiryBuckets, ProposalVoteKind, U256,
    VetoCancellationMode,
  };
  use polkadot_sdk::sp_core::storage::StateVersion;

  new_test_ext().execute_with(|| {
    let domain = PROTOCOL_GOVERNANCE_DOMAIN;
    let item_id = 200u32;
    let veto_asset = primitives::ecosystem::protocol_tokens::VETO_ASSET_ID;
    let (veto, pass) = match policy {
      PassPolicy::Normalized => (1, 0),
      PassPolicy::Exact => (2, 1),
    };
    assert_ok!(<Assets as FungiblesMutate<_>>::mint_into(
      veto_asset, &ALICE, veto,
    ));
    submit_root_action_proposal(item_id, crate::Hash::repeat_byte(50));

    if pass > 0 {
      assert_ok!(<Assets as FungiblesMutate<_>>::mint_into(
        veto_asset, &BOB, pass
      ));
      assert_ok!(Governance::cast_vote(
        RuntimeOrigin::signed(BOB),
        domain,
        item_id,
        ProposalVoteKind::Pass
      ));
      let votes = Governance::proposal_votes(domain, item_id).unwrap();
      assert_eq!(votes.passes.len(), 1);
      assert_eq!(votes.passes[0].account, BOB);
      assert_eq!(votes.passes[0].exact_backing, Some(U256::from(pass)));
      assert_eq!(Assets::balance(veto_asset, &BOB), 0);
    }
    // A reverted Veto would still increment the test-only supply observation count.
    let calls = (pass > 0).then_some(1);
    assert_eq!(exact_supply_calls(), calls);
    let prior = Governance::vote_power_custody(BOB, veto_asset);
    assert_eq!(
      prior.as_ref().map(|position| position.amount),
      (pass > 0).then_some(pass)
    );
    let retention =
      <Runtime as pallet_governance::Config>::FinalizedProposalOutcomeRetentionEpochs::get();
    let now = System::block_number();
    assert_eq!(now, 1);
    let expiry = now + retention;
    fill_terminal_expiry(expiry, 2_000);
    let saturated = FinalizedProposalOutcomeExpiryBuckets::<Runtime>::get(expiry);

    let root_before = polkadot_sdk::sp_io::storage::root(StateVersion::V1);
    let events_before = System::events();
    let votes_before = Governance::proposal_votes(domain, item_id);
    assert_eq!(votes_before.is_none(), pass == 0);
    assert_noop!(
      Governance::cast_vote(
        RuntimeOrigin::signed(ALICE),
        domain,
        item_id,
        ProposalVoteKind::Veto,
      ),
      pallet_governance::Error::<Runtime>::FinalizedProposalOutcomeExpiryBucketFull
    );
    assert_eq!(
      polkadot_sdk::sp_io::storage::root(StateVersion::V1),
      root_before
    );
    assert_eq!(System::events(), events_before);
    assert_eq!(
      Governance::proposal_votes(domain, item_id).encode(),
      votes_before.encode()
    );
    assert!(pallet_governance::ActiveProposals::<Runtime>::contains_key(
      domain, item_id
    ));
    assert!(Governance::finalized_proposal_outcome(domain, item_id).is_none());
    assert_eq!(Assets::balance(veto_asset, &ALICE), veto);
    assert_eq!(
      Assets::balance(veto_asset, &governance_vote_power_custody_account()),
      pass
    );
    assert!(Governance::vote_power_custody(ALICE, veto_asset).is_none());
    assert!(Governance::governance_lock(ALICE).is_none());
    assert_eq!(
      Governance::govxp_counters(domain, ALICE).total_participations,
      0
    );

    System::set_block_number(2);
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(ALICE),
      domain,
      item_id,
      ProposalVoteKind::Veto,
    ));
    assert!(matches!(
      Governance::finalized_proposal_outcome(domain, item_id),
      Some(FinalizedProposalOutcome::VetoCancelled {
        finalized_epoch: 2,
        veto_weight,
      }) if !veto_weight.is_zero()
    ));
    assert_eq!(exact_supply_calls(), calls);
    assert_eq!(Governance::vote_power_custody(BOB, veto_asset), prior);
    assert_eq!(
      Governance::vote_power_custody(ALICE, veto_asset)
        .unwrap()
        .amount,
      veto
    );
    assert_eq!(
      Assets::balance(veto_asset, &governance_vote_power_custody_account()),
      veto + pass
    );
    assert_eq!(Governance::authorized_runtime_upgrade(), None);
    let events = System::events();
    assert!(events.iter().any(|record| matches!(&record.event,
      RuntimeEvent::Governance(Event::ProposalVetoCancelled {
        mode: VetoCancellationMode::ImmediateThreshold, epoch: 2, pass_weight, ..
      }) if pass_weight.is_zero() == (pass == 0)
    )));
    assert!(!events.iter().any(|record| matches!(
      record.event,
      RuntimeEvent::Governance(
        Event::ProposalUrgentAuthorized { .. }
          | Event::ProposalExactUrgentAuthorized { .. }
          | Event::ProposalExactUrgencyUnavailable { .. }
      )
    )));
    assert!(!pallet_governance::ActiveProposals::<Runtime>::contains_key(domain, item_id));
    assert!(Governance::proposal_votes(domain, item_id).is_none());
    assert_eq!(
      FinalizedProposalOutcomeExpiryBuckets::<Runtime>::get(expiry),
      saturated
    );
  });
}

#[test]
fn exact_supply_unavailable_commits_unanimous_pass_until_eligible_replacement() {
  use crate::configs::governance_config::{
    exact_supply_calls, governance_vote_power_custody_account, with_exact_unanimity,
    withhold_next_exact_supply,
  };
  use pallet_governance::{Event, ExactUrgencyUnavailable, ProposalVoteKind, U256};

  with_exact_unanimity(|| {
    new_test_ext().execute_with(|| {
      let domain = PROTOCOL_GOVERNANCE_DOMAIN;
      let item_id = 202;
      let asset = primitives::ecosystem::protocol_tokens::VETO_ASSET_ID;
      let custody = governance_vote_power_custody_account();
      let code_hash = prepare_veto_holder_runtime_upgrade_proposal(item_id);
      let ordinary = Governance::proposal_scheduled_maturity_epoch(domain, item_id).unwrap();
      assert_ok!(<Assets as FungiblesMutate<_>>::mint_into(asset, &BOB, 40));
      let vote =
        |who, kind| Governance::cast_vote(RuntimeOrigin::signed(who), domain, item_id, kind);
      assert_ok!(vote(ALICE, ProposalVoteKind::Pass));
      assert_eq!(exact_supply_calls(), Some(1));
      assert!(urgency_decisions().is_empty());

      // Even normalized unanimity cannot substitute for the missing exact observation.
      withhold_next_exact_supply();
      assert_ok!(vote(BOB, ProposalVoteKind::Pass));
      assert_eq!(exact_supply_calls(), Some(2));
      let votes = Governance::proposal_votes(domain, item_id).unwrap();
      assert_eq!(votes.passes.len(), 2);
      for (ballot, (account, amount)) in votes.passes.iter().zip([(ALICE, 100u64), (BOB, 40)]) {
        assert_eq!(ballot.account, account);
        assert_eq!(ballot.raw_power, amount);
        assert_eq!(ballot.exact_backing, Some(U256::from(amount)));
        assert_eq!(Assets::balance(asset, &account), 0);
        assert_eq!(
          Governance::vote_power_custody(account, asset)
            .unwrap()
            .amount,
          u128::from(amount)
        );
      }
      assert_eq!(Assets::total_issuance(asset), 140);
      assert_eq!(Assets::balance(asset, &custody), 140);
      assert_eq!(
        Governance::proposal_scheduled_maturity_epoch(domain, item_id),
        Some(ordinary)
      );
      assert_eq!(
        Governance::proposal_urgent_authorized_at(domain, item_id),
        None
      );
      assert_eq!(
        Governance::finalized_proposal_outcome(domain, item_id),
        None
      );
      assert_eq!(Governance::authorized_runtime_upgrade(), None);
      let unavailable = RuntimeEvent::Governance(Event::ProposalExactUrgencyUnavailable {
        domain,
        item_id,
        reason: ExactUrgencyUnavailable::Supply,
      });
      assert_single_urgency_v16(unavailable.clone());

      // A duplicate is not an evaluation point. A minority Veto leaves 100/140.
      assert_noop!(
        vote(BOB, ProposalVoteKind::Pass),
        pallet_governance::Error::<Runtime>::ProposalVoteAlreadyCast
      );
      assert_eq!(exact_supply_calls(), Some(2));
      assert_ok!(vote(BOB, ProposalVoteKind::Veto));
      assert_eq!(exact_supply_calls(), Some(3));
      assert_eq!(urgency_decisions(), vec![unavailable.clone()]);
      assert_eq!(Governance::authorized_runtime_upgrade(), None);

      assert_ok!(vote(BOB, ProposalVoteKind::Pass));
      assert_eq!(exact_supply_calls(), Some(4));
      assert_eq!(
        urgency_decisions(),
        vec![
          unavailable,
          RuntimeEvent::Governance(Event::ProposalExactUrgentAuthorized {
            domain,
            item_id,
            authorization_epoch: 1,
            exact_pass_backing: U256::from(140),
            exact_eligible_supply: U256::from(140)
          })
        ]
      );
      assert_eq!(Assets::balance(asset, &custody), 140);
      assert_eq!(
        Governance::govxp_counters(domain, BOB).total_participations,
        1
      );
      assert!(Governance::proposal_votes(domain, item_id).is_none());
      assert_eq!(
        Governance::authorized_runtime_upgrade(),
        Some(pallet_governance::AuthorizedRuntimeUpgrade {
          code_hash,
          check_version: true
        })
      );
    });
  });
}

#[test]
fn exact_pass_capture_failure_restores_veto_and_incremental_custody_before_retry() {
  use crate::configs::governance_config::{
    VotePowerCustodyFault, exact_supply_calls, governance_vote_power_custody_account,
    set_vote_power_custody_fault, with_exact_unanimity,
  };
  use pallet_governance::{ProposalVoteKind, U256};
  use polkadot_sdk::sp_runtime::DispatchError;

  new_test_ext().execute_with(|| {
    with_exact_unanimity(|| {
      let domain = PROTOCOL_GOVERNANCE_DOMAIN;
      let item_id = 201;
      let asset = primitives::ecosystem::protocol_tokens::VETO_ASSET_ID;
      let custody = governance_vote_power_custody_account();
      let mint = |who, amount| <Assets as FungiblesMutate<_>>::mint_into(asset, who, amount);
      assert_ok!(mint(&ALICE, 40));
      assert_ok!(mint(&BOB, 60));
      submit_root_action_proposal(item_id, crate::Hash::repeat_byte(51));
      let vote = |kind| Governance::cast_vote(RuntimeOrigin::signed(ALICE), domain, item_id, kind);
      assert_ok!(vote(ProposalVoteKind::Veto));
      assert_ok!(mint(&ALICE, 10));
      let position = Governance::vote_power_custody(ALICE, asset).unwrap();
      assert_eq!(position.amount, 40);
      let before = Governance::proposal_votes(domain, item_id).unwrap();
      assert_eq!(before.vetoes.len(), 1);
      assert_eq!(before.vetoes[0].account, ALICE);
      assert!(before.passes.is_empty());
      let events = System::events();
      assert_eq!(exact_supply_calls(), Some(0));

      // Both failures follow the incremental transfer. Only the second reaches capture.
      for (fault, error) in [
        (
          VotePowerCustodyFault::LockAfterTransfer,
          DispatchError::Other("Forced custody lock failure after transfer"),
        ),
        (
          VotePowerCustodyFault::ExactBackingUnavailable {
            expected_custody: 50,
          },
          pallet_governance::Error::<Runtime>::ExactPassBackingUnavailable.into(),
        ),
      ] {
        set_vote_power_custody_fault(Some(fault));
        assert_noop!(vote(ProposalVoteKind::Pass), error);
        set_vote_power_custody_fault(None);
        assert_eq!(exact_supply_calls(), Some(0));
        assert_eq!(System::events(), events);
        assert_eq!(
          Governance::proposal_votes(domain, item_id)
            .unwrap()
            .encode(),
          before.encode()
        );
        assert_eq!(
          Governance::vote_power_custody(ALICE, asset).as_ref(),
          Some(&position)
        );
        assert_eq!(Assets::balance(asset, &ALICE), 10);
        assert_eq!(Assets::balance(asset, &custody), 40);
      }

      assert_ok!(vote(ProposalVoteKind::Pass));
      assert_eq!(exact_supply_calls(), Some(1));
      let votes = Governance::proposal_votes(domain, item_id).unwrap();
      assert!(votes.vetoes.is_empty());
      assert_eq!(votes.passes.len(), 1);
      assert_eq!(votes.passes[0].account, ALICE);
      assert_eq!(votes.passes[0].exact_backing, Some(U256::from(50)));
      assert_eq!(
        Governance::vote_power_custody(ALICE, asset).unwrap().amount,
        50
      );
      assert_eq!(Assets::balance(asset, &ALICE), 0);
      assert_eq!(Assets::balance(asset, &custody), 50);
      assert_eq!(Assets::total_issuance(asset), 110);
      assert_eq!(
        Governance::proposal_urgent_authorized_at(domain, item_id),
        None
      );
      assert_eq!(Governance::authorized_runtime_upgrade(), None);
    });
  });
}

#[test]
fn governance_custody_late_lock_and_unlock_failures_restore_exact_root() {
  new_test_ext().execute_with(|| {
    use crate::configs::governance_config::RuntimeVotePowerCustody;
    use crate::configs::governance_config::{
      VotePowerCustodyFault, governance_vote_power_custody_account,
      set_vote_power_custody_fault,
    };

    let veto_asset = primitives::ecosystem::protocol_tokens::VETO_ASSET_ID;
    assert_ok!(<Assets as FungiblesMutate<_>>::mint_into(
      veto_asset, &ALICE, 40,
    ));
    assert_eq!(
      <RuntimeVotePowerCustody as pallet_governance::VotePowerCustody<
        crate::AccountId,
        u32,
        u32,
        crate::Balance,
      >>::target_amount(
        PROTOCOL_GOVERNANCE_DOMAIN,
        pallet_governance::ProposalTrackFamily::Veto,
        &ALICE,
        u128::MAX,
      ),
      Err(polkadot_sdk::sp_runtime::DispatchError::Arithmetic(
        polkadot_sdk::sp_runtime::ArithmeticError::Overflow,
      ))
    );
    assert_ok!(<Assets as FungiblesMutate<_>>::mint_into(
      veto_asset, &BOB, 60,
    ));
    submit_root_action_proposal(125, crate::Hash::repeat_byte(25));
    System::reset_events();
    set_vote_power_custody_fault(Some(VotePowerCustodyFault::LockAfterTransfer));
    let root_before_lock =
      polkadot_sdk::sp_io::storage::root(polkadot_sdk::sp_runtime::StateVersion::V1);
    assert_noop!(
      Governance::cast_vote(
        RuntimeOrigin::signed(ALICE),
        PROTOCOL_GOVERNANCE_DOMAIN,
        125,
        pallet_governance::ProposalVoteKind::Veto,
      ),
      polkadot_sdk::sp_runtime::DispatchError::Other(
        "Forced custody lock failure after transfer"
      )
    );
    set_vote_power_custody_fault(None);
    assert_eq!(
      polkadot_sdk::sp_io::storage::root(polkadot_sdk::sp_runtime::StateVersion::V1),
      root_before_lock,
      "lock fault restores voter/custody ledgers, ballot sets, locks, participation, events, and proposal state"
    );

    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(ALICE),
      PROTOCOL_GOVERNANCE_DOMAIN,
      125,
      pallet_governance::ProposalVoteKind::Veto,
    ));
    let position = Governance::vote_power_custody(ALICE, veto_asset)
      .expect("successful vote creates custody position");
    System::set_block_number(position.lock_until);
    System::reset_events();
    set_vote_power_custody_fault(Some(VotePowerCustodyFault::UnlockAfterTransfer));
    let root_before_unlock =
      polkadot_sdk::sp_io::storage::root(polkadot_sdk::sp_runtime::StateVersion::V1);
    assert_noop!(
      Governance::unlock_vote_power(RuntimeOrigin::signed(ALICE), veto_asset),
      polkadot_sdk::sp_runtime::DispatchError::Other(
        "Forced custody unlock failure after transfer"
      )
    );
    set_vote_power_custody_fault(None);
    assert_eq!(
      polkadot_sdk::sp_io::storage::root(polkadot_sdk::sp_runtime::StateVersion::V1),
      root_before_unlock,
      "unlock fault restores voter/custody ledgers, aggregate position, events, and locks"
    );
    assert_eq!(Assets::balance(veto_asset, &ALICE), 0);
    assert_eq!(
      Assets::balance(veto_asset, &governance_vote_power_custody_account()),
      40
    );
  });
}

#[test]
fn transferable_veto_power_is_custodied_reused_and_increased_without_revote_amplification() {
  new_test_ext().execute_with(|| {
    let veto_asset = primitives::ecosystem::protocol_tokens::VETO_ASSET_ID;
    assert_ok!(<Assets as FungiblesMutate<_>>::mint_into(
      veto_asset, &ALICE, 40,
    ));
    assert_ok!(<Assets as FungiblesMutate<_>>::mint_into(
      veto_asset, &BOB, 60,
    ));
    for item_id in 120..=122 {
      submit_root_action_proposal(item_id, crate::Hash::repeat_byte(item_id as u8));
    }

    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(ALICE),
      PROTOCOL_GOVERNANCE_DOMAIN,
      120,
      pallet_governance::ProposalVoteKind::Veto,
    ));
    let custody = crate::configs::governance_config::governance_vote_power_custody_account();
    assert_eq!(Assets::balance(veto_asset, &ALICE), 0);
    assert_eq!(Assets::balance(veto_asset, &custody), 40);
    assert_eq!(
      Governance::account_governance_power_view(PROTOCOL_GOVERNANCE_DOMAIN, 120, ALICE)
        .expect("first proposal remains active")
        .frozen_protection_ballot
        .expect("first veto ballot is frozen")
        .raw_power,
      pallet_governance::U256::from(40)
    );

    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(ALICE),
      PROTOCOL_GOVERNANCE_DOMAIN,
      121,
      pallet_governance::ProposalVoteKind::Veto,
    ));
    assert_eq!(Assets::balance(veto_asset, &custody), 40);
    assert_eq!(
      Governance::account_governance_power_view(PROTOCOL_GOVERNANCE_DOMAIN, 121, ALICE)
        .expect("second proposal remains active")
        .frozen_protection_ballot
        .expect("second veto ballot is frozen")
        .raw_power,
      pallet_governance::U256::from(40)
    );

    assert_ok!(<Assets as FungiblesMutate<_>>::mint_into(
      veto_asset, &ALICE, 20,
    ));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(ALICE),
      PROTOCOL_GOVERNANCE_DOMAIN,
      122,
      pallet_governance::ProposalVoteKind::Veto,
    ));
    let position = Governance::vote_power_custody(ALICE, veto_asset)
      .expect("transferable vote power remains in one aggregate source position");
    assert_eq!(position.amount, 60);
    assert_eq!(Assets::balance(veto_asset, &ALICE), 0);
    assert_eq!(Assets::balance(veto_asset, &custody), 60);
    assert_noop!(
      Governance::unlock_vote_power(RuntimeOrigin::signed(ALICE), veto_asset),
      pallet_governance::Error::<Runtime>::VotePowerCustodyLockActive
    );

    System::set_block_number(position.lock_until);
    assert_ok!(Governance::unlock_vote_power(
      RuntimeOrigin::signed(ALICE),
      veto_asset,
    ));
    assert!(Governance::vote_power_custody(ALICE, veto_asset).is_none());
    assert_eq!(Assets::balance(veto_asset, &ALICE), 60);
    assert_eq!(Assets::balance(veto_asset, &custody), 0);
  });
}

#[test]
fn veto_pass_replacement_reuses_one_position_and_extends_only_to_the_maximum_horizon() {
  new_test_ext().execute_with(|| {
    let veto_asset = primitives::ecosystem::protocol_tokens::VETO_ASSET_ID;
    assert_ok!(<Assets as FungiblesMutate<_>>::mint_into(
      veto_asset, &ALICE, 40,
    ));
    assert_ok!(<Assets as FungiblesMutate<_>>::mint_into(
      veto_asset, &BOB, 60,
    ));
    submit_root_action_proposal(126, crate::Hash::repeat_byte(26));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(ALICE),
      PROTOCOL_GOVERNANCE_DOMAIN,
      126,
      pallet_governance::ProposalVoteKind::Veto,
    ));
    let first_position = Governance::vote_power_custody(ALICE, veto_asset)
      .expect("first protection ballot creates aggregate custody");
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(ALICE),
      PROTOCOL_GOVERNANCE_DOMAIN,
      126,
      pallet_governance::ProposalVoteKind::Pass,
    ));
    let votes = Governance::proposal_votes(PROTOCOL_GOVERNANCE_DOMAIN, 126)
      .expect("replacement ballot remains stored");
    assert!(votes.vetoes.is_empty());
    assert_eq!(votes.passes.len(), 1);
    assert_eq!(
      Governance::vote_power_custody(ALICE, veto_asset),
      Some(first_position.clone())
    );
    assert_noop!(
      Governance::cast_vote(
        RuntimeOrigin::signed(ALICE),
        PROTOCOL_GOVERNANCE_DOMAIN,
        126,
        pallet_governance::ProposalVoteKind::Pass,
      ),
      pallet_governance::Error::<Runtime>::ProposalVoteAlreadyCast
    );

    System::set_block_number(2);
    submit_root_action_proposal(127, crate::Hash::repeat_byte(27));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(ALICE),
      PROTOCOL_GOVERNANCE_DOMAIN,
      127,
      pallet_governance::ProposalVoteKind::Pass,
    ));
    let extended_position = Governance::vote_power_custody(ALICE, veto_asset)
      .expect("second proposal reuses aggregate custody");
    assert_eq!(extended_position.amount, 40);
    assert!(extended_position.lock_until > first_position.lock_until);
    assert_eq!(
      Assets::balance(
        veto_asset,
        &crate::configs::governance_config::governance_vote_power_custody_account(),
      ),
      40
    );
  });
}

#[cfg(not(feature = "runtime-benchmarks"))]
#[test]
fn production_primary_power_preserves_raw_base_units_above_u32() {
  use pallet_governance::ProposalVoteWeightProvider;
  new_test_ext().execute_with(|| {
    assert_ok!(create_test_asset(0, &ALICE));
    let amount = 1_000_000_000_000u128;
    assert_ok!(mint_tokens(0, &ALICE, &ALICE, amount + 100));
    assert_ok!(Staking::register_staking_asset(RuntimeOrigin::root(), 0));
    assert_ok!(Staking::stake(RuntimeOrigin::signed(ALICE), 0, amount));
    let context = pallet_governance::ProposalVoteContext {
      item_id: 128,
      current_epoch: 1,
      submitted_epoch: 1,
      maturity_epoch: 8,
      vote_epoch: 1,
    };
    let power = crate::configs::governance_config::RuntimeProposalVoteWeightProvider::vote_weight(
      0, &context, &ALICE,
    );
    assert_eq!(power, (7 * amount).into());
    let minority = amount / 2 + 1;
    assert_ok!(mint_tokens(0, &ALICE, &BOB, minority + 100));
    assert_ok!(Staking::stake(RuntimeOrigin::signed(BOB), 0, minority));
    submit_root_action_proposal(128, crate::Hash::repeat_byte(28));
    advance_to_primary_open();
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(ALICE),
      0,
      128,
      pallet_governance::ProposalVoteKind::Aye
    ));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(BOB),
      0,
      128,
      pallet_governance::ProposalVoteKind::Nay
    ));
    let tally = Governance::proposal_vote_tally(0, 128).unwrap();
    assert_eq!(
      (tally.aye_weight, tally.nay_weight),
      ((7 * amount).into(), (7 * minority).into())
    );
    assert_eq!(tally.turnout_weight, (7 * (amount + minority)).into());
    let receipt = Staking::staked_asset_id(0).unwrap();
    assert_eq!(Assets::balance(receipt, &ALICE), 0);
    assert_eq!(
      Governance::vote_power_custody(ALICE, receipt)
        .unwrap()
        .amount,
      amount
    );
    // Custody does not erase or duplicate the source value for later ballots.
    assert_eq!(
      crate::configs::governance_config::RuntimeProposalVoteWeightProvider::vote_weight(
        0, &context, &ALICE
      ),
      (7 * amount).into()
    );
    assert_ok!(Governance::force_resolve_proposal_from_votes(
      RuntimeOrigin::root(),
      0,
      128
    ));
    assert!(matches!(
      Governance::finalized_proposal_outcome(0, 128),
      Some(pallet_governance::FinalizedProposalOutcome::Approved { .. })
    ));
    pallet_governance::ProposalUrgentAuthorizedAt::<Runtime>::insert(
      0,
      129,
      System::block_number(),
    );
    let urgent_context = pallet_governance::ProposalVoteContext {
      item_id: 129,
      ..context
    };
    assert_eq!(
      crate::configs::governance_config::RuntimeProposalVoteWeightProvider::vote_weight(
        0,
        &urgent_context,
        &ALICE
      ),
      amount.into()
    );
  });
}

#[cfg(not(feature = "runtime-benchmarks"))]
#[test]
fn production_funded_binary_max_winners_and_vote_set_refusal() {
  use crate::configs::governance_config::{
    PayloadAdmissionWitnessDeposit, ProposalEnactmentDelay, ProposalOpeningFee,
    RuntimeProposalVoteWeightProvider, governance_vote_power_custody_account,
  };
  use pallet_deos_actors::GenesisSystemActors;
  use pallet_governance::{
    ProposalCadenceMode, ProposalEnactmentOutcome, ProposalPayloadKind, ProposalPrimaryTrackOption,
    ProposalVoteContext, ProposalVoteKind, ProposalVoteWeightProvider, U256,
  };
  use polkadot_sdk::sp_core::storage::StateVersion;
  use std::collections::BTreeSet;

  const DOMAIN: u32 = PROTOCOL_GOVERNANCE_DOMAIN;
  const ITEM: u32 = 0;
  let advance = |through| {
    for block in System::block_number() + 1..=through {
      System::set_block_number(block);
      Governance::on_initialize(block);
    }
  };
  let mut ext = new_test_ext();
  ext.state_version = StateVersion::V1;
  let (voters, receipt) = ext.execute_with(|| {
    assert_eq!(
      <Runtime as pallet_governance::Config>::MaxWinningVoteAccountsPerCall::get(),
      256
    );
    assert_eq!(
      <Runtime as pallet_governance::Config>::WinningVoteLookbackEpochs::get(),
      3
    );
    assert_eq!(
      <Runtime as pallet_governance::Config>::MaxExpiringAccountsPerEpoch::get(),
      1024
    );
    let ed = crate::EXISTENTIAL_DEPOSIT;
    let initial_native_issuance = Balances::total_issuance();
    let initial_alice = Balances::free_balance(ALICE);
    assert_eq!(initial_alice, super::common::INITIAL_BALANCE);
    assert_eq!(initial_alice, 10_000_000 * ed);
    let funding = 512u128.checked_mul(ed).unwrap();
    assert!(
      initial_alice
        > funding + ProposalOpeningFee::get() + PayloadAdmissionWitnessDeposit::get() + ed
    );
    let mut voters = vec![ALICE];
    for index in 0u32..256 {
      let mut bytes = [0x96; 32];
      bytes[..16].copy_from_slice(b"deos/n256/voter/");
      bytes[28..].copy_from_slice(&index.to_le_bytes());
      voters.push(crate::AccountId::new(bytes));
    }
    assert_eq!(voters.iter().cloned().collect::<BTreeSet<_>>().len(), 257);
    type GenesisActors = <Runtime as pallet_deos_actors::Config>::GenesisSystemActors;
    let system_accounts = GenesisActors::system_actors()
      .into_iter()
      .map(|(_, account, _, _)| account)
      .chain(
        GenesisActors::dormant_system_actors()
          .into_iter()
          .map(|(_, account, _)| account),
      )
      .collect::<BTreeSet<_>>();
    for account in &voters {
      assert!(!system_accounts.contains(account));
      assert_ne!(account, &Staking::pool_account_for(DOMAIN));
      assert_ne!(account, &governance_vote_power_custody_account());
    }
    for account in &voters[1..] {
      // Empty System state also excludes the other endowed native fixture identities.
      assert_eq!(System::account(account), Default::default());
      assert_ok!(Balances::transfer_keep_alive(
        RuntimeOrigin::signed(ALICE),
        account.clone().into(),
        2 * ed
      ));
      assert_eq!(Balances::free_balance(account), 2 * ed);
    }
    assert_eq!(Balances::free_balance(ALICE), initial_alice - funding);
    assert_eq!(Balances::total_issuance(), initial_native_issuance);
    assert_ok!(create_test_asset(DOMAIN, &ALICE));
    assert_ok!(Staking::register_staking_asset(
      RuntimeOrigin::root(),
      DOMAIN
    ));
    for account in &voters {
      assert_ok!(mint_tokens(DOMAIN, &ALICE, account, 1100));
      assert_ok!(Staking::stake(
        RuntimeOrigin::signed(account.clone()),
        DOMAIN,
        1000
      ));
    }
    let receipt = Staking::staked_asset_id(DOMAIN).unwrap();
    let pool = Staking::pool(DOMAIN).unwrap();
    assert_eq!(
      (pool.total_shares, pool.accounted_balance),
      (257_000, 257_000)
    );
    assert_eq!(
      Assets::balance(DOMAIN, &Staking::pool_account_for(DOMAIN)),
      257_000
    );
    assert_eq!(Assets::total_issuance(DOMAIN), 282_700);
    assert_eq!(Assets::total_issuance(receipt), 257_000);
    for account in &voters {
      assert_eq!(Assets::balance(DOMAIN, account), 100);
      assert_eq!(Assets::balance(receipt, account), 1000);
      assert!(System::account(account).providers > 0);
    }
    assert_eq!(Balances::total_issuance(), initial_native_issuance);
    Governance::on_initialize(1);
    let free_before_preimage = Balances::free_balance(ALICE);
    let reserved_before_preimage = Balances::reserved_balance(ALICE);
    let hash = note_advisory_preimage(ALICE, b"funded binary N256 winner fanout");
    let preimage_deposit = Balances::reserved_balance(ALICE) - reserved_before_preimage;
    assert!(preimage_deposit > 0);
    assert_eq!(
      Balances::free_balance(ALICE),
      free_before_preimage - preimage_deposit
    );
    assert!(
      initial_alice
        > funding
          + preimage_deposit
          + PayloadAdmissionWitnessDeposit::get()
          + ProposalOpeningFee::get()
          + ed
    );
    let free = Balances::free_balance(ALICE);
    let reserved = Balances::reserved_balance(ALICE);
    let sink = Balances::free_balance(actor_fee_sink_account());
    prepare_payload_witness(ALICE, DOMAIN, ProposalPayloadKind::Intent, hash);
    assert_eq!(
      Balances::free_balance(ALICE),
      free - PayloadAdmissionWitnessDeposit::get()
    );
    assert_eq!(
      Balances::reserved_balance(ALICE),
      reserved + PayloadAdmissionWitnessDeposit::get()
    );
    assert_ok!(Governance::submit_signed_proposal(
      RuntimeOrigin::signed(ALICE),
      DOMAIN,
      ITEM,
      ProposalCadenceMode::Ordinary,
      ProposalPayloadKind::Intent,
      hash,
    ));
    assert!(
      Governance::payload_admission_witness(hash, (DOMAIN, ProposalPayloadKind::Intent)).is_none()
    );
    assert_eq!(
      Balances::free_balance(ALICE),
      free - ProposalOpeningFee::get()
    );
    assert_eq!(Balances::reserved_balance(ALICE), reserved);
    assert_eq!(
      Balances::free_balance(actor_fee_sink_account()),
      sink + ProposalOpeningFee::get()
    );
    assert_eq!(
      Balances::free_balance(ALICE),
      initial_alice - funding - preimage_deposit - ProposalOpeningFee::get()
    );
    assert!(Balances::free_balance(ALICE) >= ed);
    for account in &voters[1..] {
      assert_eq!(Balances::free_balance(account), 2 * ed);
    }
    assert_eq!(Balances::total_issuance(), initial_native_issuance);
    assert_eq!(Governance::proposal_author(DOMAIN, ITEM), Some(ALICE));
    assert_eq!(Governance::active_proposal_ids(DOMAIN).as_slice(), &[ITEM]);
    assert!(pallet_governance::ActiveProposals::<Runtime>::contains_key(
      DOMAIN, ITEM
    ));
    assert_eq!(
      Governance::proposal_authorship_totals(DOMAIN, ALICE).authored_proposals,
      1
    );
    let timing = Governance::proposal_timing(DOMAIN, ITEM).unwrap();
    assert_eq!(timing.submitted_epoch, 1);
    assert_eq!(
      Governance::proposal_maturity_bucket(timing.ordinary_primary_close_epoch).len(),
      1
    );
    assert_eq!(
      Governance::proposal_metadata(DOMAIN, ITEM)
        .unwrap()
        .payload_hash,
      hash
    );
    assert!(System::events().iter().any(|record| record.event
      == RuntimeEvent::Governance(pallet_governance::Event::ProposalOpeningFeeCollected {
        domain: DOMAIN,
        item_id: ITEM,
        proposer: ALICE,
        amount: ProposalOpeningFee::get(),
      })));
    advance(timing.effective_primary_open_epoch);
    let mut expected_sum = U256::zero();
    for (index, account) in voters[..256].iter().enumerate() {
      advance(timing.effective_primary_open_epoch + u32::try_from(index).unwrap());
      let now = System::block_number();
      assert!(now < timing.effective_primary_close_epoch);
      let context = ProposalVoteContext {
        item_id: ITEM,
        current_epoch: now,
        submitted_epoch: timing.effective_primary_open_epoch,
        maturity_epoch: timing.effective_primary_close_epoch,
        vote_epoch: now,
      };
      let period = context.maturity_epoch - context.submitted_epoch;
      let elapsed = now - context.submitted_epoch;
      let expected = if u64::from(elapsed) * 7 >= u64::from(period) * 6 {
        U256::from(1000u128)
      } else {
        U256::from(1000u128) * U256::from(u64::from(period - elapsed) * 7) / U256::from(period)
      };
      assert_eq!(
        RuntimeProposalVoteWeightProvider::vote_weight(DOMAIN, &context, account),
        expected
      );
      expected_sum = expected_sum.checked_add(expected).unwrap();
      assert_ok!(Governance::cast_vote(
        RuntimeOrigin::signed(account.clone()),
        DOMAIN,
        ITEM,
        ProposalVoteKind::Aye
      ));
      let votes = Governance::proposal_votes(DOMAIN, ITEM).unwrap();
      assert_eq!(votes.ayes.len(), index + 1);
      let ballot = &votes.ayes[index];
      assert_eq!(&ballot.account, account);
      assert_eq!(
        (ballot.vote_epoch, ballot.weight, ballot.raw_power),
        (now, expected, expected)
      );
      assert_eq!(Assets::balance(receipt, account), 0);
      let custody = Governance::vote_power_custody(account, receipt).unwrap();
      assert_eq!(custody.amount, 1000);
      assert_eq!(
        custody.lock_until,
        timing.effective_primary_close_epoch + ProposalEnactmentDelay::get()
      );
      assert_eq!(
        Governance::governance_lock(account).unwrap().lock_until,
        custody.lock_until
      );
      let participation = Governance::participation_totals(DOMAIN, account);
      assert_eq!(
        (
          participation.total_participations,
          participation.winning_participations
        ),
        (1, 0)
      );
    }
    let votes = Governance::proposal_votes(DOMAIN, ITEM).unwrap();
    assert_eq!(
      votes
        .ayes
        .iter()
        .map(|ballot| ballot.account.clone())
        .collect::<Vec<_>>(),
      voters[..256]
    );
    assert!(
      votes.nays.is_empty()
        && votes.amplifies.is_empty()
        && votes.approves.is_empty()
        && votes.reduces.is_empty()
        && votes.vetoes.is_empty()
        && votes.passes.is_empty()
    );
    assert_eq!(
      Governance::proposal_vote_tally(DOMAIN, ITEM)
        .unwrap()
        .turnout_weight,
      expected_sum
    );
    assert!(expected_sum > U256::from(200));
    assert_eq!(
      Assets::balance(receipt, &governance_vote_power_custody_account()),
      256_000
    );
    assert_eq!(Assets::balance(receipt, &voters[256]), 1000);
    assert!(Governance::vote_power_custody(&voters[256], receipt).is_none());
    assert!(Governance::governance_lock(&voters[256]).is_none());
    assert_eq!(
      Governance::participation_totals(DOMAIN, &voters[256]).total_participations,
      0
    );
    assert!(Governance::winning_vote_window(DOMAIN, &voters[256]).is_none());
    (voters, receipt)
  });
  // Commit the funded parent without advancing the clock or clearing events.
  ext.commit_all().unwrap();
  ext.execute_with(|| {
    let economics = || {
      let mut accounts = voters.clone();
      accounts.extend([
        governance_vote_power_custody_account(),
        Staking::pool_account_for(DOMAIN),
        actor_fee_sink_account(),
      ]);
      (
        Staking::pool(DOMAIN),
        accounts
          .iter()
          .map(|account| {
            (
              System::account(account),
              Assets::balance(DOMAIN, account),
              Assets::balance(receipt, account),
              Governance::vote_power_custody(account, receipt),
              Governance::governance_lock(account),
            )
          })
          .collect::<Vec<_>>(),
        Assets::total_issuance(DOMAIN),
        Assets::total_issuance(receipt),
        Balances::total_issuance(),
      )
        .encode()
    };
    let governance_snapshot = || {
      (
        Governance::proposal_votes(DOMAIN, ITEM),
        Governance::proposal_vote_tally(DOMAIN, ITEM),
        voters
          .iter()
          .map(|account| {
            (
              Governance::participation_totals(DOMAIN, account),
              Governance::winning_vote_window(DOMAIN, account),
            )
          })
          .collect::<Vec<_>>(),
        Governance::proposal_author(DOMAIN, ITEM),
        Governance::proposal_metadata(DOMAIN, ITEM),
        Governance::proposal_timing(DOMAIN, ITEM),
        Governance::active_proposal_ids(DOMAIN),
        Governance::proposal_authorship_totals(DOMAIN, ALICE),
        pallet_governance::PendingEnactments::<Runtime>::get(),
        Governance::finalized_proposal_ids(DOMAIN),
        Governance::winning_vote_resolution_window(DOMAIN),
      )
        .encode()
    };
    let before_economics = economics();
    let before_governance = governance_snapshot();
    let before_events = System::events();
    let before_block = System::block_number();
    let before_root = polkadot_sdk::sp_io::storage::root(StateVersion::V1);
    assert_eq!(
      Governance::cast_vote(
        RuntimeOrigin::signed(voters[256].clone()),
        DOMAIN,
        ITEM,
        ProposalVoteKind::Aye,
      ),
      Err(pallet_governance::Error::<Runtime>::ProposalVoteSetFull.into())
    );
    assert_eq!(
      polkadot_sdk::sp_io::storage::root(StateVersion::V1),
      before_root
    );
    assert_eq!(System::block_number(), before_block);
    assert_eq!(System::events(), before_events);
    assert_eq!(economics(), before_economics);
    assert_eq!(governance_snapshot(), before_governance);
    // The full-direction refusal precedes custody; it is not a late-write failure witness.
    advance(before_block + 1);
    let epoch = System::block_number();
    let timing = Governance::proposal_timing(DOMAIN, ITEM).unwrap();
    assert!(epoch < timing.effective_primary_close_epoch);
    let before_resolution = economics();
    assert_ok!(Governance::force_resolve_proposal_from_votes(
      RuntimeOrigin::root(),
      DOMAIN,
      ITEM
    ));
    assert_eq!(economics(), before_resolution);
    assert_eq!(economics(), before_economics);
    assert!(!pallet_governance::ActiveProposals::<Runtime>::contains_key(DOMAIN, ITEM));
    assert!(Governance::proposal_votes(DOMAIN, ITEM).is_none());
    assert!(Governance::proposal_author(DOMAIN, ITEM).is_none());
    assert!(Governance::active_proposal_ids(DOMAIN).is_empty());
    assert_eq!(
      Governance::proposal_winning_primary_option(DOMAIN, ITEM),
      Some(ProposalPrimaryTrackOption::Aye)
    );
    assert_eq!(
      Governance::finalized_proposal_outcome(DOMAIN, ITEM),
      Some(approved_outcome(
        epoch,
        256,
        ProposalEnactmentOutcome::NotAttempted
      ))
    );
    let authorship = Governance::proposal_authorship_totals(DOMAIN, ALICE);
    assert_eq!(
      (
        authorship.authored_proposals,
        authorship.successful_authored_proposals
      ),
      (1, 1)
    );
    for account in &voters[..256] {
      let window = Governance::winning_vote_window(DOMAIN, account).unwrap();
      assert_eq!(window.last_epoch, epoch);
      assert_eq!(window.rolling_sum, 1);
      assert_eq!(
        window
          .epochs
          .iter()
          .flat_map(|slot| slot.item_ids.iter().copied())
          .collect::<Vec<_>>(),
        vec![ITEM]
      );
      let participation = Governance::participation_totals(DOMAIN, account);
      assert_eq!(
        (
          participation.total_participations,
          participation.winning_participations
        ),
        (1, 1)
      );
      assert_eq!(Assets::balance(receipt, account), 0);
      assert_eq!(
        Governance::vote_power_custody(account, receipt)
          .unwrap()
          .amount,
        1000
      );
    }
    let spare = &voters[256];
    assert!(Governance::winning_vote_window(DOMAIN, spare).is_none());
    let participation = Governance::participation_totals(DOMAIN, spare);
    assert_eq!(
      (
        participation.total_participations,
        participation.winning_participations
      ),
      (0, 0)
    );
    assert!(Governance::vote_power_custody(spare, receipt).is_none());
    assert!(Governance::governance_lock(spare).is_none());
    assert_eq!(Assets::balance(receipt, spare), 1000);
    let global = Governance::winning_vote_resolution_window(DOMAIN).unwrap();
    assert_eq!(global.last_epoch, epoch);
    assert_eq!(
      global
        .epochs
        .iter()
        .flat_map(|slot| slot.item_ids.iter().copied())
        .collect::<Vec<_>>(),
      vec![ITEM]
    );
    let touches = Governance::expiry_bucket(epoch + 3);
    assert_eq!(touches.len(), 256);
    assert!(touches.iter().all(|touch| touch.domain == DOMAIN));
    assert_eq!(
      touches
        .iter()
        .map(|touch| touch.account.clone())
        .collect::<BTreeSet<_>>(),
      voters[..256].iter().cloned().collect::<BTreeSet<_>>()
    );
    assert!(touches.len() <= 1024);
    assert_eq!(
      Governance::finalized_proposal_ids(DOMAIN).as_slice(),
      &[ITEM]
    );
    let pending = pallet_governance::PendingEnactments::<Runtime>::get();
    assert_eq!(pending.len(), 1);
    assert_eq!((pending[0].domain, pending[0].item_id), (DOMAIN, ITEM));
    assert_eq!(
      Governance::proposal_pending_enactment_at(DOMAIN, ITEM),
      Some(epoch + ProposalEnactmentDelay::get())
    );
    assert_eq!(
      Governance::proposal_status(DOMAIN, ITEM),
      Some(pallet_governance::ProposalStatus::PendingEnactment {
        approval: pallet_governance::ProposalApproval {
          approved_epoch: epoch,
          winner_count: 256
        },
        enactment_epoch: epoch + ProposalEnactmentDelay::get(),
      })
    );
    let metadata = Governance::proposal_metadata(DOMAIN, ITEM).unwrap();
    assert_eq!(metadata.payload_kind, ProposalPayloadKind::Intent);
    assert!(
      Governance::finalized_proposal(DOMAIN, ITEM)
        .unwrap()
        .execution_detail
        .is_none()
    );
    assert!(
      pallet_governance::FinalizedProposalOutcomeExpiryBuckets::<Runtime>::iter()
        .next()
        .is_none()
    );
  });
}

#[cfg(not(feature = "runtime-benchmarks"))]
#[test]
fn production_funded_binary_history_success_and_last_winner_refusal() {
  use crate::configs::governance_config::{
    ProposalEnactmentDelay, ProposalLeadInPeriod, ProposalOpeningFee,
    RuntimeProposalVoteWeightProvider, governance_vote_power_custody_account,
  };
  use pallet_governance::{
    ProposalCadenceMode, ProposalEnactmentOutcome, ProposalPayloadKind, ProposalPrimaryTrackOption,
    ProposalVoteContext, ProposalVoteKind, ProposalVoteWeightProvider, U256,
  };
  use polkadot_sdk::{
    sp_core::{Blake2Hasher, H256, storage::StateVersion},
    sp_io::{TestExternalities, storage},
    sp_trie::{LayoutV1, Trie, TrieDBBuilder},
  };

  const DOMAIN: u32 = PROTOCOL_GOVERNANCE_DOMAIN;
  const TARGET: u32 = 12;
  const BLOCKER: u32 = 11;
  let advance = |through| {
    for block in System::block_number() + 1..=through {
      System::set_block_number(block);
      Governance::on_initialize(block);
    }
  };
  let resolve =
    |item| Governance::force_resolve_proposal_from_votes(RuntimeOrigin::root(), DOMAIN, item);
  let counts = |account| {
    let window = Governance::winning_vote_window(DOMAIN, account).unwrap();
    let mut counts = window
      .epochs
      .iter()
      .map(|slot| slot.item_ids.len())
      .collect::<Vec<_>>();
    counts.sort();
    (window.rolling_sum, counts)
  };
  let assert_approval = |item, epoch, winner_count| {
    assert!(!pallet_governance::ActiveProposals::<Runtime>::contains_key(DOMAIN, item));
    assert!(Governance::proposal_votes(DOMAIN, item).is_none());
    assert!(Governance::proposal_author(DOMAIN, item).is_none());
    assert!(!Governance::active_proposal_ids(DOMAIN).contains(&item));
    assert_eq!(
      Governance::proposal_winning_primary_option(DOMAIN, item),
      Some(ProposalPrimaryTrackOption::Aye)
    );
    assert_eq!(
      Governance::finalized_proposal_outcome(DOMAIN, item),
      Some(approved_outcome(
        epoch,
        winner_count,
        ProposalEnactmentOutcome::NotAttempted
      ))
    );
    assert_eq!(
      Governance::proposal_pending_enactment_at(DOMAIN, item),
      Some(epoch + ProposalEnactmentDelay::get())
    );
    assert_eq!(
      Governance::proposal_status(DOMAIN, item),
      Some(pallet_governance::ProposalStatus::PendingEnactment {
        approval: pallet_governance::ProposalApproval {
          approved_epoch: epoch,
          winner_count
        },
        enactment_epoch: epoch + ProposalEnactmentDelay::get(),
      })
    );
    assert!(
      Governance::finalized_proposal(DOMAIN, item)
        .unwrap()
        .execution_detail
        .is_none()
    );
    assert!(Governance::finalized_proposal_ids(DOMAIN).contains(&item));
    assert!(
      pallet_governance::PendingEnactments::<Runtime>::get()
        .iter()
        .any(|touch| touch.domain == DOMAIN && touch.item_id == item)
    );
    assert!(Governance::proposal_metadata(DOMAIN, item).is_some());
    assert!(Governance::proposal_urgent_authorized_at(DOMAIN, item).is_none());
    assert!(
      pallet_governance::FinalizedProposalOutcomeExpiryBuckets::<Runtime>::iter()
        .next()
        .is_none()
    );
  };

  // Resolution and reward eviction preserve ledger/provider/custody state.
  let economics = |receipt| {
    (
      Staking::pool(DOMAIN),
      [
        ALICE,
        BOB,
        governance_vote_power_custody_account(),
        Staking::pool_account_for(DOMAIN),
      ]
      .map(|account| {
        (
          System::account(&account),
          Assets::balance(DOMAIN, &account),
          Assets::balance(receipt, &account),
        )
      }),
      [ALICE, BOB].map(|account| {
        (
          Governance::vote_power_custody(&account, receipt),
          Governance::governance_lock(account),
        )
      }),
      Assets::total_issuance(DOMAIN),
      Assets::total_issuance(receipt),
      Balances::total_issuance(),
    )
      .encode()
  };

  for late_refusal in [false, true] {
    let mut source = new_test_ext();
    source.state_version = StateVersion::V1;
    let (epoch, receipt, original_economics, original_values, payload_hash) =
      source.execute_with(|| {
        assert_eq!(
          <Runtime as pallet_governance::Config>::WinningVoteLookbackEpochs::get(),
          3
        );
        assert_eq!(
          <Runtime as pallet_governance::Config>::MaxWinningVotesPerEpoch::get(),
          4
        );
        assert_eq!(
          <Runtime as pallet_governance::Config>::MaxWinningVoteItemsPerEpoch::get(),
          4
        );
        assert_eq!(
          <Runtime as pallet_governance::Config>::MaxWinningVoteResolutionItemsPerEpoch::get(),
          64
        );
        assert_eq!(
          <Runtime as pallet_governance::Config>::MaxWinningVoteAccountsPerCall::get(),
          256
        );
        assert_ok!(create_test_asset(DOMAIN, &ALICE));
        assert_ok!(Staking::register_staking_asset(
          RuntimeOrigin::root(),
          DOMAIN
        ));
        for account in [ALICE, BOB] {
          assert_ok!(mint_tokens(DOMAIN, &ALICE, &account, 1100));
          assert_ok!(Staking::stake(RuntimeOrigin::signed(account), DOMAIN, 1000));
        }
        let pool = Staking::pool(DOMAIN).unwrap();
        assert_eq!((pool.total_shares, pool.accounted_balance), (2000, 2000));
        let receipt = Staking::staked_asset_id(DOMAIN).unwrap();
        assert_eq!(
          Assets::balance(DOMAIN, &Staking::pool_account_for(DOMAIN)),
          2000
        );
        assert_eq!(Assets::total_issuance(DOMAIN), 2200);
        assert_eq!(Assets::total_issuance(receipt), 2000);
        for account in [ALICE, BOB] {
          assert_eq!(Assets::balance(DOMAIN, &account), 100);
          assert_eq!(Assets::balance(receipt, &account), 1000);
          assert!(System::account(account).providers > 0);
        }
        let free_before_preimage = Balances::free_balance(ALICE);
        let reserve_before_preimage = Balances::reserved_balance(ALICE);
        let hash = note_advisory_preimage(ALICE, b"funded binary account history");
        let preimage_reserve = Balances::reserved_balance(ALICE) - reserve_before_preimage;
        assert!(preimage_reserve > 0);
        assert_eq!(
          Balances::free_balance(ALICE),
          free_before_preimage - preimage_reserve
        );
        let native_before = Balances::free_balance(ALICE);
        let reserve_before = Balances::reserved_balance(ALICE);
        let sink_before = Balances::free_balance(actor_fee_sink_account());
        let fee = ProposalOpeningFee::get();
        let deposit = crate::configs::governance_config::PayloadAdmissionWitnessDeposit::get();
        assert!(native_before > 13 * fee + deposit + crate::EXISTENTIAL_DEPOSIT);
        // Four exact maturity slots per submission epoch; every witness is consumed/refunded.
        Governance::on_initialize(1);
        for item in 0..13 {
          let submitted = 1 + item / 4;
          advance(submitted);
          let free = Balances::free_balance(ALICE);
          prepare_payload_witness(ALICE, DOMAIN, ProposalPayloadKind::Intent, hash);
          assert_eq!(Balances::free_balance(ALICE), free - deposit);
          assert_eq!(Balances::reserved_balance(ALICE), reserve_before + deposit);
          assert_ok!(Governance::submit_signed_proposal(
            RuntimeOrigin::signed(ALICE),
            DOMAIN,
            item,
            ProposalCadenceMode::Ordinary,
            ProposalPayloadKind::Intent,
            hash,
          ));
          assert!(
            Governance::payload_admission_witness(hash, (DOMAIN, ProposalPayloadKind::Intent))
              .is_none()
          );
          assert_eq!(Balances::free_balance(ALICE), free - fee);
          assert_eq!(Balances::reserved_balance(ALICE), reserve_before);
          assert_eq!(Governance::proposal_author(DOMAIN, item), Some(ALICE));
          let timing = Governance::proposal_timing(DOMAIN, item).unwrap();
          assert_eq!(timing.submitted_epoch, submitted);
          assert!(
            Governance::proposal_maturity_bucket(timing.ordinary_primary_close_epoch).len() <= 4
          );
          assert_eq!(
            Governance::proposal_metadata(DOMAIN, item)
              .unwrap()
              .payload_hash,
            hash
          );
          assert!(System::events().iter().any(|record| record.event
            == RuntimeEvent::Governance(pallet_governance::Event::ProposalOpeningFeeCollected {
              domain: DOMAIN,
              item_id: item,
              proposer: ALICE,
              amount: fee,
            })));
        }
        assert_eq!(Balances::free_balance(ALICE), native_before - 13 * fee);
        assert_eq!(
          Balances::free_balance(actor_fee_sink_account()),
          sink_before + 13 * fee
        );
        assert_eq!(
          Governance::proposal_authorship_totals(DOMAIN, ALICE).authored_proposals,
          13
        );
        assert_eq!(Governance::active_proposal_ids(DOMAIN).len(), 13);
        let all_open = 4 + ProposalLeadInPeriod::get();
        advance(all_open);
        let mut vote_count = 0;
        for item in 0..13 {
          let voters = if item == BLOCKER {
            vec![BOB]
          } else {
            vec![ALICE, BOB]
          };
          for account in voters {
            advance(all_open + vote_count + 1);
            let now = System::block_number();
            let timing = Governance::proposal_timing(DOMAIN, item).unwrap();
            let context = ProposalVoteContext {
              item_id: item,
              current_epoch: now,
              submitted_epoch: timing.effective_primary_open_epoch,
              maturity_epoch: timing.effective_primary_close_epoch,
              vote_epoch: now,
            };
            let period = context.maturity_epoch - context.submitted_epoch;
            let elapsed = now - context.submitted_epoch;
            let expected = U256::from(1000u128) * U256::from(u64::from(period - elapsed) * 7)
              / U256::from(period);
            assert!(u64::from(elapsed) * 7 < u64::from(period) * 6);
            assert_eq!(
              RuntimeProposalVoteWeightProvider::vote_weight(DOMAIN, &context, &account),
              expected
            );
            assert_ok!(Governance::cast_vote(
              RuntimeOrigin::signed(account.clone()),
              DOMAIN,
              item,
              ProposalVoteKind::Aye
            ));
            let votes = Governance::proposal_votes(DOMAIN, item).unwrap();
            let ballot = votes
              .ayes
              .iter()
              .find(|ballot| ballot.account == account)
              .unwrap();
            assert_eq!(
              (ballot.vote_epoch, ballot.weight, ballot.raw_power),
              (now, expected, expected)
            );
            assert_eq!(Assets::balance(receipt, &account), 0);
            let position = Governance::vote_power_custody(account, receipt).unwrap();
            assert_eq!(position.amount, 1000);
            assert!(
              position.lock_until
                >= timing.effective_primary_close_epoch + ProposalEnactmentDelay::get()
            );
            vote_count += 1;
          }
          let votes = Governance::proposal_votes(DOMAIN, item).unwrap();
          let expected_order = if item == BLOCKER {
            vec![BOB]
          } else {
            vec![ALICE, BOB]
          };
          assert_eq!(
            votes
              .ayes
              .iter()
              .map(|ballot| ballot.account.clone())
              .collect::<Vec<_>>(),
            expected_order
          );
          assert!(
            votes.nays.is_empty()
              && votes.amplifies.is_empty()
              && votes.approves.is_empty()
              && votes.reduces.is_empty()
              && votes.vetoes.is_empty()
              && votes.passes.is_empty()
          );
          let tally = Governance::proposal_vote_tally(DOMAIN, item).unwrap();
          assert_eq!(
            tally.turnout_weight,
            votes
              .ayes
              .iter()
              .fold(U256::zero(), |sum, ballot| sum + ballot.weight)
          );
          assert!(tally.turnout_weight > U256::from(200));
        }
        assert_eq!(vote_count, 25);
        assert_eq!(
          Governance::participation_totals(DOMAIN, ALICE).total_participations,
          12
        );
        assert_eq!(
          Governance::participation_totals(DOMAIN, BOB).total_participations,
          13
        );
        assert_eq!(
          Assets::balance(receipt, &governance_vote_power_custody_account()),
          2000
        );
        let epoch = System::block_number() + 1;
        for item in 0..13 {
          assert!(
            epoch + 8
              < Governance::proposal_timing(DOMAIN, item)
                .unwrap()
                .effective_primary_close_epoch
          );
        }
        assert!(epoch + 8 < epoch + ProposalEnactmentDelay::get());
        for offset in 0..3 {
          advance(epoch + offset);
          let end = if offset == 2 { 11 } else { (offset + 1) * 4 };
          for item in offset * 4..end {
            assert_ok!(resolve(item));
            assert_approval(item, epoch + offset, 2);
          }
        }
        for account in [ALICE, BOB] {
          assert_eq!(counts(account.clone()), (11, vec![3, 4, 4]));
          assert_eq!(
            Governance::participation_totals(DOMAIN, account).winning_participations,
            11
          );
        }
        assert_eq!(
          pallet_governance::PendingEnactments::<Runtime>::get().len(),
          11
        );
        if late_refusal {
          assert_ok!(resolve(BLOCKER));
          assert_approval(BLOCKER, epoch + 2, 1);
          assert_eq!(counts(BOB), (12, vec![4, 4, 4]));
          assert_eq!(counts(ALICE), (11, vec![3, 4, 4]));
        }
        for due in epoch + 3..=epoch + 5 {
          let touches = Governance::expiry_bucket(due);
          assert_eq!(touches.len(), 2);
          assert!(touches.iter().all(|touch| touch.domain == DOMAIN));
          for account in [ALICE, BOB] {
            assert!(touches.iter().any(|touch| touch.account == account));
          }
        }
        let history = Governance::winning_vote_resolution_window(DOMAIN).unwrap();
        let mut lengths = history
          .epochs
          .iter()
          .map(|slot| slot.item_ids.len())
          .collect::<Vec<_>>();
        lengths.sort();
        assert_eq!(
          lengths,
          if late_refusal {
            vec![4, 4, 4]
          } else {
            vec![3, 4, 4]
          }
        );
        let keys = [
          pallet_governance::ProposalVotesByItem::<Runtime>::hashed_key_for(DOMAIN, TARGET),
          pallet_governance::WinningVoteResolutionWindows::<Runtime>::hashed_key_for(DOMAIN),
          pallet_governance::WinningVoteWindows::<Runtime>::hashed_key_for(DOMAIN, ALICE),
          pallet_governance::WinningVoteWindows::<Runtime>::hashed_key_for(DOMAIN, BOB),
        ];
        let originals = keys.map(|key| {
          let value = storage::get(&key).unwrap().to_vec();
          (key, value)
        });
        // Full ledger/provider/custody snapshot is unchanged by resolution and reward eviction.
        (epoch, receipt, economics(receipt), originals, hash)
      });
    source.commit_all().unwrap();
    let original_root = source.execute_with(|| storage::root(StateVersion::V1));
    let (parent, parent_root) = source.into_raw_snapshot();
    let mut plain =
      TestExternalities::from_raw_snapshot(parent.clone(), parent_root, StateVersion::V1);
    let plain_result = plain.execute_with(|| resolve(TARGET));
    let plain_root = plain.execute_with(|| storage::root(StateVersion::V1));
    let mut recorded =
      TestExternalities::from_raw_snapshot(parent.clone(), parent_root, StateVersion::V1);
    let ((result, root), proof) = recorded.execute_and_prove(|| {
      let result = resolve(TARGET);
      (result, storage::root(StateVersion::V1))
    });
    // Freeze the dispatch proof before any verification queries.
    assert_eq!(result, plain_result);
    assert_eq!(root, plain_root);
    if late_refusal {
      assert_eq!(
        result,
        Err(pallet_governance::Error::<Runtime>::EpochVoteCapReached.into())
      );
      assert_eq!(root, original_root); // Includes events and earlier global/ALICE writes.
    } else {
      assert_ok!(result);
      assert_ne!(root, original_root);
    }
    let compact = proof.to_compact_proof::<Blake2Hasher>(parent_root).unwrap();
    assert!(
      compact
        .to_storage_proof::<Blake2Hasher>(&H256::repeat_byte(0x91))
        .is_err()
    );
    let (decoded, decoded_root) = compact
      .to_storage_proof::<Blake2Hasher>(&parent_root)
      .unwrap();
    assert_eq!(decoded_root, parent_root);
    let database = decoded.to_memory_db::<Blake2Hasher>();
    let trie = TrieDBBuilder::<LayoutV1<Blake2Hasher>>::new(&database, &parent_root).build();
    for (key, value) in &original_values {
      assert_eq!(trie.get(key).unwrap().as_ref(), Some(value));
    }
    // Existing prefix/refcount-assisted value replay, NOT a standalone serialized-only consumer.
    let proof_parent = parent
      .into_iter()
      .filter_map(|(key, (value, refs))| {
        decoded
          .iter_nodes()
          .find(|node| *node == &value)
          .map(|node| (key, (node.clone(), refs)))
      })
      .collect();
    let mut replay =
      TestExternalities::from_raw_snapshot(proof_parent, decoded_root, StateVersion::V1);
    assert_eq!(replay.execute_with(|| resolve(TARGET)), result);
    assert_eq!(
      replay.execute_with(|| storage::root(StateVersion::V1)),
      root
    );
    replay.commit_all().unwrap();
    assert_eq!(
      replay.execute_with(|| storage::root(StateVersion::V1)),
      root
    );
    for ext in [&mut plain, &mut recorded] {
      ext.commit_all().unwrap();
      assert_eq!(ext.execute_with(|| storage::root(StateVersion::V1)), root);
    }
    recorded.execute_with(|| {
      let assert_economics = || {
        assert_eq!(economics(receipt), original_economics);
      };
      assert_economics();
      let unresolved = if late_refusal { TARGET } else { BLOCKER };
      assert_eq!(
        Governance::active_proposal_ids(DOMAIN).as_slice(),
        &[unresolved]
      );
      assert_eq!(Governance::proposal_author(DOMAIN, unresolved), Some(ALICE));
      assert!(Governance::proposal_votes(DOMAIN, unresolved).is_some());
      assert_eq!(Governance::finalized_proposal_ids(DOMAIN).len(), 12);
      assert_eq!(
        pallet_governance::PendingEnactments::<Runtime>::get().len(),
        12
      );
      if !late_refusal {
        assert_approval(TARGET, epoch + 2, 2);
      } else {
        for (key, value) in &original_values {
          assert_eq!(storage::get(key).unwrap().as_ref(), value.as_slice());
        }
      }
      assert_eq!(
        counts(ALICE),
        if late_refusal {
          (11, vec![3, 4, 4])
        } else {
          (12, vec![4, 4, 4])
        }
      );
      assert_eq!(counts(BOB), (12, vec![4, 4, 4]));
      let authorship = Governance::proposal_authorship_totals(DOMAIN, ALICE);
      assert_eq!(
        (
          authorship.authored_proposals,
          authorship.successful_authored_proposals
        ),
        (13, 12)
      );
      let pending = pallet_governance::PendingEnactments::<Runtime>::get();
      let discovery = Governance::finalized_proposal_ids(DOMAIN);
      let global = Governance::winning_vote_resolution_window(DOMAIN)
        .unwrap()
        .encode();
      assert!(
        Governance::winning_vote_resolution_window(DOMAIN)
          .unwrap()
          .epochs
          .iter()
          .all(|slot| slot.item_ids.len() == 4)
      );
      let totals = [ALICE, BOB].map(|account| Governance::participation_totals(DOMAIN, account));
      assert_eq!(
        (
          totals[0].total_participations,
          totals[1].total_participations
        ),
        (12, 13)
      );
      assert_eq!(
        (
          totals[0].winning_participations,
          totals[1].winning_participations
        ),
        (if late_refusal { 11 } else { 12 }, 12)
      );
      for block in epoch + 3..=epoch + 8 {
        advance(block);
        assert_eq!(Governance::last_processed_epoch(), block);
        if block <= epoch + 5 {
          assert!(Governance::expiry_bucket(block).is_empty());
        }
      }
      for account in [ALICE, BOB] {
        assert!(Governance::winning_vote_window(DOMAIN, &account).is_none());
        assert!(System::events().iter().any(|record| record.event
          == RuntimeEvent::Governance(pallet_governance::Event::WinningVoteWindowEvicted {
            domain: DOMAIN,
            account: account.clone(),
            epoch: epoch + 5,
          })));
      }
      assert_eq!(
        [ALICE, BOB].map(|account| Governance::participation_totals(DOMAIN, account)),
        totals
      );
      assert_eq!(
        Governance::proposal_authorship_totals(DOMAIN, ALICE),
        authorship
      );
      assert_eq!(
        pallet_governance::PendingEnactments::<Runtime>::get(),
        pending
      );
      assert_eq!(Governance::finalized_proposal_ids(DOMAIN), discovery);
      assert_eq!(
        Governance::winning_vote_resolution_window(DOMAIN)
          .unwrap()
          .encode(),
        global
      );
      assert_eq!(
        Governance::active_proposal_ids(DOMAIN).as_slice(),
        &[unresolved]
      );
      for touch in pending {
        let approved = if touch.item_id < 8 {
          epoch + touch.item_id / 4
        } else {
          epoch + 2
        };
        assert_approval(
          touch.item_id,
          approved,
          if touch.item_id == BLOCKER { 1 } else { 2 },
        );
        let metadata = Governance::proposal_metadata(DOMAIN, touch.item_id).unwrap();
        assert_eq!(
          (metadata.payload_kind, metadata.payload_hash),
          (ProposalPayloadKind::Intent, payload_hash)
        );
      }
      assert_economics();
    });
  }
}

#[cfg(not(feature = "runtime-benchmarks"))]
#[test]
fn production_primary_power_full_range_resolves_normal_urgent_and_invoice() {
  use pallet_governance::{ProposalVoteKind as Vote, U256};
  // Both witnesses have legal aggregate backing below MAX, but opening power exceeds MAX.
  for (invoice, urgent) in [(false, false), (false, true), (true, false)] {
    for amount in [u128::MAX / 7, u128::MAX / 7 + 1] {
      new_test_ext().execute_with(|| {
        let domain = if invoice {
          TACTICAL_GOVERNANCE_DOMAIN
        } else {
          0
        };
        if !<Assets as FungiblesInspect<_>>::asset_exists(domain) {
          assert_ok!(create_test_asset(domain, &ALICE));
        }
        for account in [&ALICE, &BOB] {
          assert_ok!(mint_tokens(domain, &ALICE, account, amount + 100));
        }
        assert_ok!(Staking::register_staking_asset(
          RuntimeOrigin::root(),
          domain
        ));
        for account in [ALICE, BOB] {
          assert_ok!(Staking::stake(
            RuntimeOrigin::signed(account),
            domain,
            amount
          ));
        }
        if invoice {
          let hash = note_treasury_preimage(ALICE);
          assert_ok!(Governance::submit_proposal(
            RuntimeOrigin::root(),
            domain,
            128,
            ALICE,
            pallet_governance::ProposalCadenceMode::Ordinary,
            pallet_governance::ProposalPayloadKind::L2TreasurySpend,
            hash
          ));
        } else {
          submit_root_action_proposal(128, crate::Hash::repeat_byte(28));
        }
        advance_to_primary_open();
        let vote = if invoice { Vote::Amplify } else { Vote::Aye };
        for account in [ALICE, BOB] {
          assert_ok!(Governance::cast_vote(
            RuntimeOrigin::signed(account),
            domain,
            128,
            vote
          ));
        }
        let expected = U256::from(amount) * 7;
        let tally = Governance::proposal_vote_tally(domain, 128).unwrap();
        assert_eq!(tally.turnout_weight, expected * 2);
        assert!(tally.turnout_weight > U256::from(u128::MAX));
        assert_eq!(
          if invoice {
            tally.amplify_weight
          } else {
            tally.aye_weight
          },
          expected * 2
        );
        assert!(Governance::proposal_primary_track_tally(domain, 128).is_some());
        let view = Governance::account_governance_power_view(domain, 128, ALICE).unwrap();
        assert_eq!(view.frozen_ordinary_ballot.unwrap().weight, expected);
        assert_eq!(view.current_ordinary_weight, expected);
        let receipt = Staking::staked_asset_id(domain).unwrap();
        assert_eq!(Assets::balance(receipt, &ALICE), 0);
        assert_eq!(
          Governance::vote_power_custody(ALICE, receipt)
            .unwrap()
            .amount,
          amount
        );
        // Urgent authorization can follow already frozen ordinary ballots.
        if urgent {
          pallet_governance::ProposalUrgentAuthorizedAt::<Runtime>::insert(
            domain,
            128,
            System::block_number(),
          );
          assert_eq!(
            Governance::account_governance_power_view(domain, 128, ALICE)
              .unwrap()
              .current_ordinary_weight,
            U256::from(amount)
          );
          assert_eq!(
            Governance::proposal_vote_tally(domain, 128)
              .unwrap()
              .turnout_weight,
            expected * 2
          );
        }
        assert_ok!(Governance::force_resolve_proposal_from_votes(
          RuntimeOrigin::root(),
          domain,
          128
        ));
        assert!(matches!(
          Governance::finalized_proposal_outcome(domain, 128),
          Some(pallet_governance::FinalizedProposalOutcome::Approved { .. })
        ));
        assert_eq!(
          Governance::vote_power_custody(ALICE, receipt)
            .unwrap()
            .amount,
          amount
        );
      });
    }
  }
}

#[test]
fn governance_wide_ballot_resource_domain_has_exact_codec_and_trie_coordinates() {
  use pallet_governance::{ProposalBallot, ProposalVotes, ProtectionBallot, U256};
  use polkadot_sdk::{
    frame_support::BoundedVec,
    sp_core::{Blake2Hasher, H256},
    sp_trie::{
      LayoutV1, MemoryDB, Recorder, StorageProof, Trie, TrieDBBuilder, TrieDBMutBuilder, TrieMut,
    },
  };
  type Ballot = ProposalBallot<crate::AccountId, u32>;
  type Protection = ProtectionBallot<crate::AccountId, u32>;
  type Votes = ProposalVotes<
    crate::AccountId,
    u32,
    <Runtime as pallet_governance::Config>::MaxWinningVoteAccountsPerCall,
  >;
  type Layout = LayoutV1<Blake2Hasher>;
  let limit = <Runtime as pallet_governance::Config>::MaxWinningVoteAccountsPerCall::get();
  assert_eq!(limit, 256);
  let weight = U256::from(u128::MAX) * U256::from(7);
  assert_eq!(weight.bits(), 131);
  let ballots = |direction: u32| {
    BoundedVec::try_from(
      (0..limit)
        .map(|index| {
          let mut account = [0u8; 32];
          account[..4].copy_from_slice(&direction.to_le_bytes());
          account[4..8].copy_from_slice(&index.to_le_bytes());
          Ballot {
            account: account.into(),
            vote_epoch: 1,
            weight,
            raw_power: weight,
          }
        })
        .collect::<Vec<_>>(),
    )
    .unwrap()
  };
  let protection_ballots = |direction: u32| {
    BoundedVec::try_from(
      (0..limit)
        .map(|index| {
          let mut account = [0u8; 32];
          account[..4].copy_from_slice(&direction.to_le_bytes());
          account[4..8].copy_from_slice(&index.to_le_bytes());
          Protection {
            account: account.into(),
            vote_epoch: 1,
            weight: 1,
            raw_power: 1,
            exact_backing: None,
          }
        })
        .collect::<Vec<_>>(),
    )
    .unwrap()
  };
  let typed = Votes {
    ayes: ballots(0),
    nays: ballots(1),
    amplifies: ballots(2),
    approves: ballots(3),
    reduces: ballots(4),
    vetoes: protection_ballots(5),
    passes: protection_ballots(6),
  };
  assert_eq!(Ballot::max_encoded_len(), 100);
  assert_eq!(typed.ayes[0].encoded_size(), Ballot::max_encoded_len());
  assert_eq!(codec::Compact(limit).encoded_size(), 2);
  assert_eq!(Protection::max_encoded_len(), 85);
  assert_eq!(typed.vetoes[0].encoded_size(), 53);
  assert_eq!(
    typed.encoded_size(),
    5 * (2 + 256 * 100) + 2 * (2 + 256 * 53)
  );
  assert_eq!(
    Votes::max_encoded_len(),
    5 * (2 + 256 * 100) + 2 * (2 + 256 * 85)
  );
  assert_eq!(typed.encoded_size(), 155_150);
  // Family-coherent vector geometry, not jointly funded public history. The reference
  // runtime uses normalized protection ballots without exact backing.
  let mut binary = Votes::decode(&mut &typed.encode()[..]).unwrap();
  binary.amplifies.clear();
  binary.approves.clear();
  binary.reduces.clear();
  let mut invoice = Votes::decode(&mut &typed.encode()[..]).unwrap();
  invoice.ayes.clear();
  assert_eq!(binary.encoded_size(), 78_347);
  assert_eq!(invoice.encoded_size(), 129_549);
  for (domain, votes, primary_directions, kind) in [
    (
      PROTOCOL_GOVERNANCE_DOMAIN,
      &binary,
      2,
      pallet_governance::ProposalPayloadKind::L1RootAction,
    ),
    (
      TACTICAL_GOVERNANCE_DOMAIN,
      &invoice,
      4,
      pallet_governance::ProposalPayloadKind::L2TreasurySpend,
    ),
  ] {
    new_test_ext().execute_with(|| {
      // Prepared snapshots isolate value-domain consumers, not public ballot ancestry.
      assert_ok!(Governance::submit_proposal(
        RuntimeOrigin::root(),
        domain,
        128,
        ALICE,
        pallet_governance::ProposalCadenceMode::Ordinary,
        kind,
        crate::Hash::default()
      ));
      pallet_governance::ProposalVotesByItem::<Runtime>::insert(domain, 128, votes);
      let tally = Governance::proposal_vote_tally(domain, 128).unwrap();
      assert_eq!(
        tally.turnout_weight,
        weight * U256::from(limit) * U256::from(primary_directions)
      );
      assert_eq!(tally.veto_turnout_weight, U256::from(2 * limit));
      assert_eq!(tally.encoded_size(), 316);
      let primary = Governance::proposal_primary_track_tally(domain, 128).unwrap();
      assert!(matches!(
        (kind, primary),
        (
          pallet_governance::ProposalPayloadKind::L1RootAction,
          pallet_governance::ProposalPrimaryTrackTally::Binary { .. }
        ) | (
          pallet_governance::ProposalPayloadKind::L2TreasurySpend,
          pallet_governance::ProposalPrimaryTrackTally::Invoice { .. }
        )
      ));
      assert_ok!(Governance::reject_proposal(
        RuntimeOrigin::root(),
        domain,
        128
      ));
      assert!(!pallet_governance::ProposalVotesByItem::<Runtime>::contains_key(domain, 128));
      assert!(Governance::proposal_vote_tally(domain, 128).is_none());
      assert!(Governance::finalized_proposal_outcome(domain, 128).is_some());
    });
  }
  assert_eq!(
    pallet_governance::ProposalVoteTally::max_encoded_len(),
    7 * 4 + 9 * 32
  );
  assert_eq!(
    pallet_governance::ProposalFrozenBallot::<u32>::max_encoded_len(),
    69
  );
  assert_eq!(
    pallet_governance::FinalizedProposalOutcome::<u32>::max_encoded_len(),
    37
  );
  type Record = pallet_governance::FinalizedProposalRecord<
    crate::AccountId,
    u32,
    crate::Hash,
    u32,
    pallet_governance::CidBytesOf<Runtime>,
  >;
  assert_eq!(Record::max_encoded_len(), 257);
  let storage_info =
    <Governance as polkadot_sdk::frame_support::traits::StorageInfoTrait>::storage_info();
  let max_size = |name: &[u8]| {
    storage_info
      .iter()
      .find(|info| info.storage_name == name)
      .unwrap()
      .max_size
      .unwrap()
  };
  assert_eq!(max_size(b"ProposalVotesByItem"), 171_574);
  assert_eq!(max_size(b"FinalizedProposals"), 297);
  let key = pallet_governance::ProposalVotesByItem::<Runtime>::hashed_key_for(0, 128);
  assert_eq!(key.len(), 72); // Pallet/item prefix32 plus two Blake2_128Concat(u32) keys20.
  let values = [binary.encode(), invoice.encode(), typed.encode()];
  for value in values {
    let mut db = MemoryDB::<Blake2Hasher>::default();
    let mut root = H256::default();
    TrieDBMutBuilder::<Layout>::new(&mut db, &mut root)
      .build()
      .insert(&key, &value)
      .unwrap();
    let mut recorder = Recorder::<Layout>::new();
    assert_eq!(
      TrieDBBuilder::<Layout>::new(&db, &root)
        .with_recorder(&mut recorder)
        .build()
        .get(&key)
        .unwrap(),
      Some(value.clone())
    );
    let proof = StorageProof::new(recorder.drain().into_iter().map(|node| node.data));
    assert_eq!(proof.iter_nodes().filter(|node| **node == value).count(), 1);
    let compact = proof.to_compact_proof::<Blake2Hasher>(root).unwrap();
    assert_eq!(
      compact
        .encoded_nodes
        .iter()
        .filter(|node| **node == value)
        .count(),
      1
    );
    let (replay, replay_root) = compact.to_memory_db::<Blake2Hasher>(&root).unwrap();
    assert_eq!(replay_root, root);
    let bytes = TrieDBBuilder::<Layout>::new(&replay, &replay_root)
      .build()
      .get(&key)
      .unwrap()
      .unwrap();
    assert_eq!(Votes::decode(&mut &bytes[..]).unwrap().encode(), value);
    let incomplete = StorageProof::new(proof.iter_nodes().filter(|node| **node != value).cloned())
      .into_memory_db::<Blake2Hasher>();
    assert!(
      TrieDBBuilder::<Layout>::new(&incomplete, &root)
        .build()
        .get(&key)
        .is_err()
    );
    println!(
      "GOVERNANCE_WIDE_BALLOT_RESOURCE_DOMAIN {}",
      serde_json::json!({
        "valueBytes": value.len(), "rawProofBytes": proof.encoded_size(),
        "compactProofBytes": compact.encoded_size(), "keyBytes": key.len(),
        "layout": "LayoutV1<Blake2Hasher>", "singleKeyReadOnlyNotCompleteProofOrRefTime": true
      })
    );
  }
}

#[cfg(not(feature = "runtime-benchmarks"))]
#[test]
fn governance_boundary_witness_production_backing_near_u128_max_has_131_bit_power() {
  use crate::configs::governance_config::RuntimeProposalVoteWeightProvider as Provider;
  use pallet_governance::{ProposalVoteContext, ProposalVoteWeightProvider, U256};
  new_test_ext().execute_with(|| {
    assert_ok!(create_test_asset(0, &ALICE));
    let backing = u128::MAX - 100;
    assert_ok!(mint_tokens(0, &ALICE, &ALICE, 200));
    assert_ok!(Staking::register_staking_asset(RuntimeOrigin::root(), 0));
    assert_ok!(Staking::stake(RuntimeOrigin::signed(ALICE), 0, 100));
    // One receipt holder owns the near-MAX backing after public donation and sync.
    assert_ok!(mint_tokens(0, &ALICE, &ALICE, u128::MAX - 200));
    assert_ok!(Assets::transfer(
      RuntimeOrigin::signed(ALICE),
      0,
      Staking::pool_account_for(0).into(),
      u128::MAX - 200,
    ));
    assert_ok!(Staking::sync_pool(RuntimeOrigin::signed(ALICE), 0));
    assert_eq!(Assets::balance(0, &ALICE), 100);
    assert_eq!(Staking::pool(0).unwrap().accounted_balance, backing);
    assert_eq!(
      <Assets as FungiblesInspect<_>>::total_issuance(0),
      u128::MAX
    );
    submit_root_action_proposal(128, crate::Hash::repeat_byte(28));
    let opening = advance_to_primary_open();
    let context = ProposalVoteContext {
      item_id: 128,
      current_epoch: opening,
      submitted_epoch: opening,
      maturity_epoch: opening + crate::configs::governance_config::ProposalVotingPeriod::get(),
      vote_epoch: opening,
    };
    let expected = U256::from(backing).checked_mul(U256::from(7)).unwrap();
    assert_eq!(expected.bits(), 131);
    assert_eq!(Provider::vote_weight(0, &context, &ALICE), expected);
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(ALICE),
      0,
      128,
      pallet_governance::ProposalVoteKind::Aye,
    ));
    let receipt = Staking::staked_asset_id(0).unwrap();
    assert_eq!(Assets::balance(receipt, &ALICE), 0);
    assert_eq!(
      Governance::vote_power_custody(ALICE, receipt)
        .unwrap()
        .amount,
      100
    );
    assert_eq!(Provider::vote_weight(0, &context, &ALICE), expected);
    assert_eq!(
      Governance::proposal_vote_tally(0, 128)
        .unwrap()
        .turnout_weight,
      expected
    );
    assert_eq!(
      Governance::account_governance_power_view(0, 128, ALICE)
        .unwrap()
        .frozen_ordinary_ballot
        .unwrap()
        .weight,
      expected,
    );
  });
}

#[cfg(not(feature = "runtime-benchmarks"))]
#[test]
fn governance_boundary_witness_nonunit_receipts_round_before_temporal_power_and_freeze() {
  use crate::configs::governance_config::RuntimeProposalVoteWeightProvider as Provider;
  use crate::tests::common::{CHARLIE, DAVE};
  use pallet_governance::{ProposalVoteContext, ProposalVoteWeightProvider, U256};
  new_test_ext().execute_with(|| {
    assert_ok!(create_test_asset(0, &ALICE));
    assert_ok!(Staking::register_staking_asset(RuntimeOrigin::root(), 0));
    for (account, shares) in [(ALICE, 3), (DAVE, 5), (BOB, 3), (CHARLIE, 5)] {
      assert_ok!(mint_tokens(0, &ALICE, &account, shares + 100));
      assert_ok!(Staking::stake(RuntimeOrigin::signed(account), 0, shares));
    }
    submit_root_action_proposal(128, crate::Hash::repeat_byte(28));
    advance_to_primary_open();
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(ALICE),
      0,
      128,
      pallet_governance::ProposalVoteKind::Aye,
    ));
    let receipt = Staking::staked_asset_id(0).unwrap();
    assert_ok!(<Assets as FungiblesMutate<_>>::transfer(
      receipt,
      &DAVE,
      &ALICE,
      5,
      Preservation::Expendable,
    ));
    assert_eq!(Assets::balance(receipt, &ALICE), 5);
    assert_eq!(
      Governance::vote_power_custody(ALICE, receipt)
        .unwrap()
        .amount,
      3
    );
    // Public donation and sync establish a reachable 24/16 = 3/2 receipt rate.
    let pool_account = Staking::pool_account_for(0);
    assert_ok!(<Assets as FungiblesMutate<_>>::transfer(
      0,
      &ALICE,
      &pool_account,
      8,
      Preservation::Protect,
    ));
    assert_ok!(Staking::sync_pool(RuntimeOrigin::signed(ALICE), 0));
    let pool = Staking::pool(0).unwrap();
    assert_eq!((pool.accounted_balance, pool.total_shares), (24, 16));
    let context = ProposalVoteContext {
      item_id: 128,
      current_epoch: 4,
      submitted_epoch: 0,
      maturity_epoch: 13,
      vote_epoch: 4,
    };
    let expected = |shares: u128| {
      let source_value = U256::from(shares) * U256::from(24) / U256::from(16);
      source_value * U256::from(63) / U256::from(13)
    };
    let combined = Provider::vote_weight(0, &context, &ALICE);
    assert_eq!(combined, expected(8));
    assert_eq!(combined, U256::from(58));
    // Valuing free and custodied shares separately would incorrectly use 7 + 4, not 12.
    assert_ne!(combined, (U256::from(7 + 4) * 63) / 13);
    // A single final floor would incorrectly preserve the fractional source valuation.
    assert_ne!(
      Provider::vote_weight(0, &context, &BOB),
      U256::from(3 * 24 * 63) / (16 * 13)
    );
    let split =
      Provider::vote_weight(0, &context, &BOB) + Provider::vote_weight(0, &context, &CHARLIE);
    assert_eq!(Provider::vote_weight(0, &context, &BOB), expected(3));
    assert_eq!(Provider::vote_weight(0, &context, &CHARLIE), expected(5));
    assert_eq!(split, U256::from(52));
    // Two floors: for n parts and multiplier m, loss <= ceil(m*(n-1)) + n-1.
    let split_bound = U256::from(63u128.div_ceil(13) + 1);
    assert!(combined >= split && combined - split <= split_bound);
    assert_eq!(combined - split, split_bound);

    submit_root_action_proposal(129, crate::Hash::repeat_byte(29));
    System::set_block_number(
      System::block_number() + crate::configs::governance_config::ProposalLeadInPeriod::get(),
    );
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(ALICE),
      0,
      129,
      pallet_governance::ProposalVoteKind::Aye,
    ));
    let frozen = Governance::account_governance_power_view(0, 129, ALICE)
      .unwrap()
      .frozen_ordinary_ballot
      .unwrap();
    assert_eq!(frozen.weight, U256::from(12 * 7));
    assert_eq!(Assets::balance(receipt, &ALICE), 0);
    assert_eq!(
      Governance::vote_power_custody(ALICE, receipt)
        .unwrap()
        .amount,
      8
    );
    assert_ok!(<Assets as FungiblesMutate<_>>::transfer(
      0,
      &ALICE,
      &pool_account,
      8,
      Preservation::Protect,
    ));
    assert_ok!(Staking::sync_pool(RuntimeOrigin::signed(ALICE), 0));
    assert_eq!(Staking::pool(0).unwrap().accounted_balance, 32);
    let changed = Governance::account_governance_power_view(0, 129, ALICE).unwrap();
    assert_eq!(changed.current_ordinary_weight, U256::from(16 * 7));
    assert_eq!(changed.frozen_ordinary_ballot, Some(frozen));
    assert_eq!(
      Governance::proposal_vote_tally(0, 129).unwrap().aye_weight,
      U256::from(84)
    );
  });
}

#[cfg(not(feature = "runtime-benchmarks"))]
#[test]
fn production_primary_power_fractional_split_and_decay_boundaries() {
  use crate::configs::governance_config::RuntimeProposalVoteWeightProvider as Provider;
  use pallet_governance::{ProposalVoteContext, ProposalVoteWeightProvider, U256};
  for period in [7, 13, u32::MAX] {
    new_test_ext().execute_with(|| {
      assert_ok!(create_test_asset(0, &ALICE));
      let parts = [1u128, 12_345, 999_999_999_999];
      let total: u128 = parts.iter().sum();
      let accounts = [
        crate::tests::common::CHARLIE,
        crate::tests::common::DAVE,
        BOB,
      ];
      assert_ok!(Staking::register_staking_asset(RuntimeOrigin::root(), 0));
      for (account, amount) in [(ALICE, total)]
        .into_iter()
        .chain(accounts.iter().cloned().zip(parts))
      {
        assert_ok!(mint_tokens(0, &ALICE, &account, amount + 100));
        assert_ok!(Staking::stake(RuntimeOrigin::signed(account), 0, amount));
      }
      let boundary = ((u64::from(period) * 6).div_ceil(7)) as u32;
      for elapsed in [0, period / 2, boundary - 1, boundary, period] {
        let context = ProposalVoteContext {
          item_id: 128,
          current_epoch: elapsed,
          submitted_epoch: 0,
          maturity_epoch: period,
          vote_epoch: elapsed,
        };
        let weight = |account: &crate::AccountId| Provider::vote_weight(0, &context, account);
        let combined = weight(&ALICE);
        let split = accounts.iter().map(weight).fold(U256::zero(), |a, b| a + b);
        let expected = |base| {
          if u64::from(elapsed) * 7 >= u64::from(period) * 6 {
            U256::from(base)
          } else {
            U256::from(base) * U256::from(u64::from(period - elapsed) * 7) / U256::from(period)
          }
        };
        assert_eq!(combined, expected(total));
        assert!(combined >= split && combined - split < U256::from(3));
        for (account, base) in accounts.iter().zip(parts) {
          assert_eq!(weight(account), expected(base));
          assert!(weight(account) >= U256::from(base));
        }
      }
    });
  }
}

#[test]
fn ordinary_custody_keeps_multiple_domain_lock_ids_independent() {
  new_test_ext().execute_with(|| {
    for domain in [PROTOCOL_GOVERNANCE_DOMAIN, TACTICAL_GOVERNANCE_DOMAIN] {
      if !<Assets as FungiblesInspect<_>>::asset_exists(domain) {
        assert_ok!(create_test_asset(domain, &ALICE));
      }
      assert_ok!(mint_tokens(domain, &ALICE, &ALICE, 100));
      assert_ok!(Staking::register_staking_asset(
        RuntimeOrigin::root(),
        domain
      ));
      assert_ok!(Staking::stake(RuntimeOrigin::signed(ALICE), domain, 60));
    }
    submit_root_action_proposal(128, crate::Hash::repeat_byte(28));
    let tactical_hash = note_treasury_preimage(ALICE);
    assert_ok!(Governance::submit_proposal(
      RuntimeOrigin::root(),
      TACTICAL_GOVERNANCE_DOMAIN,
      129,
      ALICE,
      pallet_governance::ProposalCadenceMode::Ordinary,
      pallet_governance::ProposalPayloadKind::L2TreasurySpend,
      tactical_hash,
    ));
    advance_to_primary_open();
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(ALICE),
      PROTOCOL_GOVERNANCE_DOMAIN,
      128,
      pallet_governance::ProposalVoteKind::Aye,
    ));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(ALICE),
      TACTICAL_GOVERNANCE_DOMAIN,
      129,
      pallet_governance::ProposalVoteKind::Approve,
    ));
    let protocol_receipt =
      Staking::staked_asset_id(PROTOCOL_GOVERNANCE_DOMAIN).expect("protocol receipt exists");
    let tactical_receipt =
      Staking::staked_asset_id(TACTICAL_GOVERNANCE_DOMAIN).expect("tactical receipt exists");
    assert_ne!(protocol_receipt, tactical_receipt);
    assert_eq!(
      Governance::vote_power_custody(ALICE, protocol_receipt)
        .expect("protocol position exists")
        .amount,
      60
    );
    assert_eq!(
      Governance::vote_power_custody(ALICE, tactical_receipt)
        .expect("tactical position exists")
        .amount,
      60
    );
    let custody = crate::configs::governance_config::governance_vote_power_custody_account();
    assert_eq!(Assets::balance(protocol_receipt, &custody), 60);
    assert_eq!(Assets::balance(tactical_receipt, &custody), 60);
  });
}

#[cfg(feature = "try-runtime")]
#[test]
fn governance_try_state_reconciles_live_ballot_horizons_and_host_custody() {
  new_test_ext().execute_with(|| {
    use polkadot_sdk::frame_support::traits::Hooks;

    let veto_asset = primitives::ecosystem::protocol_tokens::VETO_ASSET_ID;
    assert_ok!(<Assets as FungiblesMutate<_>>::mint_into(
      veto_asset, &ALICE, 40,
    ));
    assert_ok!(<Assets as FungiblesMutate<_>>::mint_into(
      veto_asset, &BOB, 60,
    ));
    submit_root_action_proposal(130, crate::Hash::repeat_byte(30));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(ALICE),
      PROTOCOL_GOVERNANCE_DOMAIN,
      130,
      pallet_governance::ProposalVoteKind::Veto,
    ));
    assert_ok!(<Governance as Hooks<crate::BlockNumber>>::try_state(1));
    let original_position =
      Governance::vote_power_custody(ALICE, veto_asset).expect("valid aggregate position exists");

    pallet_governance::VotePowerCustodyByAccount::<Runtime>::mutate(
      ALICE,
      veto_asset,
      |position| {
        position.as_mut().expect("position exists").lock_until = 0;
      },
    );
    assert!(<Governance as Hooks<crate::BlockNumber>>::try_state(1).is_err());

    pallet_governance::VotePowerCustodyByAccount::<Runtime>::remove(ALICE, veto_asset);
    assert!(<Governance as Hooks<crate::BlockNumber>>::try_state(1).is_err());

    pallet_governance::VotePowerCustodyByAccount::<Runtime>::insert(
      ALICE,
      veto_asset,
      pallet_governance::VotePowerCustodyPosition {
        amount: original_position.amount + 1,
        lock_until: original_position.lock_until,
      },
    );
    assert!(<Governance as Hooks<crate::BlockNumber>>::try_state(1).is_err());
  });
}

#[test]
fn transferable_staking_receipt_power_is_custodied_reused_and_increased() {
  new_test_ext().execute_with(|| {
    assert_ok!(create_test_asset(0, &ALICE));
    assert_ok!(mint_tokens(0, &ALICE, &ALICE, 100));
    assert_ok!(Staking::register_staking_asset(RuntimeOrigin::root(), 0));
    assert_ok!(Staking::stake(RuntimeOrigin::signed(ALICE), 0, 60));
    let receipt = Staking::staked_asset_id(0).expect("staking receipt is registered");
    submit_root_action_proposal(123, crate::Hash::repeat_byte(23));
    submit_root_action_proposal(124, crate::Hash::repeat_byte(24));
    advance_to_primary_open();

    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(ALICE),
      PROTOCOL_GOVERNANCE_DOMAIN,
      123,
      pallet_governance::ProposalVoteKind::Aye,
    ));
    let custody = crate::configs::governance_config::governance_vote_power_custody_account();
    assert_eq!(Assets::balance(receipt, &ALICE), 0);
    assert_eq!(Assets::balance(receipt, &custody), 60);
    assert!(
      <Assets as FungiblesMutate<_>>::transfer(receipt, &ALICE, &BOB, 1, Preservation::Expendable,)
        .is_err(),
      "a frozen receipt cannot move and vote again through another account"
    );

    assert_ok!(Staking::stake(RuntimeOrigin::signed(ALICE), 0, 20));
    assert_eq!(Assets::balance(receipt, &ALICE), 20);
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(ALICE),
      PROTOCOL_GOVERNANCE_DOMAIN,
      124,
      pallet_governance::ProposalVoteKind::Aye,
    ));
    let position = Governance::vote_power_custody(ALICE, receipt)
      .expect("receipt power remains in one aggregate source position");
    assert_eq!(position.amount, 80);
    assert_eq!(Assets::balance(receipt, &ALICE), 0);
    assert_eq!(Assets::balance(receipt, &custody), 80);
    assert_eq!(
      Governance::account_governance_power_view(PROTOCOL_GOVERNANCE_DOMAIN, 124, ALICE)
        .expect("second proposal remains active")
        .frozen_ordinary_ballot
        .expect("second primary ballot is frozen")
        .raw_power,
      if cfg!(feature = "runtime-benchmarks") {
        1
      } else {
        7 * 80
      }
      .into()
    );

    System::set_block_number(position.lock_until);
    assert_ok!(Governance::unlock_vote_power(
      RuntimeOrigin::signed(ALICE),
      receipt,
    ));
    assert_eq!(Assets::balance(receipt, &ALICE), 80);
    assert_eq!(Assets::balance(receipt, &custody), 0);
  });
}

#[test]
fn ordinary_track_profile_switches_to_flat_urgent_after_authorization() {
  new_test_ext().execute_with(|| {
    submit_root_action_proposal(109, crate::Hash::repeat_byte(11));
    assert_eq!(
      Governance::proposal_vote_power_profile(
        PROTOCOL_GOVERNANCE_DOMAIN,
        109,
        pallet_governance::ProposalVoteKind::Aye,
      ),
      Some(pallet_governance::ProposalVotePowerProfile::DecliningDirectStake)
    );
    pallet_governance::ProposalUrgentAuthorizedAt::<Runtime>::insert(
      PROTOCOL_GOVERNANCE_DOMAIN,
      109,
      1,
    );
    assert_eq!(
      Governance::proposal_vote_power_profile(
        PROTOCOL_GOVERNANCE_DOMAIN,
        109,
        pallet_governance::ProposalVoteKind::Aye,
      ),
      Some(pallet_governance::ProposalVotePowerProfile::FlatUrgentDirectStake)
    );
  });
}
