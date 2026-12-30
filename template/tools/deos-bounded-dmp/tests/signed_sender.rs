//! Rococo native integration tests for Parent transfer and retry authority.
use codec::{DecodeAll, Encode};
use frame_support::{assert_ok, traits::BuildGenesisConfig};
use polkadot_primitives::{AccountId, Id};
use polkadot_runtime_parachains::{configuration, dmp, paras};
use rococo_runtime::{
  Balances, Executive, ParasSudoWrapper, Runtime, RuntimeCall, RuntimeOrigin, System, XcmPallet,
};
use sp_core::{Pair, sr25519};
use sp_runtime::{
  MultiSigner,
  traits::{AccountIdConversion, IdentifyAccount},
  transaction_validity::{InvalidTransaction, TransactionValidityError},
};
use xcm::{VersionedXcm, latest::AssetTransferFilter, latest::prelude::*};

const DEST: u32 = 2000;
const FEE: u128 = 10_000_000_000;
const PRINCIPAL: u128 = 3_000_000_000_000;
const BUFFER: u128 = 1_000_000_000_000;
const FUND: u128 = 1_000_000_000_000_000;

// The offline profile stages the destination's pinned VersionedXcm bodies beside this test.
include!("relay_wire.rs");
include!("router_topic.rs");

fn register_destination() {
  paras::GenesisConfig::<Runtime> {
    paras: vec![(
      DEST.into(),
      paras::ParaGenesisArgs {
        genesis_head: polkadot_primitives::HeadData(vec![1]),
        validation_code: polkadot_primitives::ValidationCode(vec![1]),
        para_kind: paras::ParaKind::Parathread,
      },
    )],
    ..Default::default()
  }
  .build();
}

fn prepare_relay(install: impl FnOnce()) {
  System::set_block_number(1);
  let mut cfg = configuration::ActiveConfig::<Runtime>::get();
  cfg.max_downward_message_size = 1 << 20;
  cfg.hrmp_max_parachain_inbound_channels = 4;
  cfg.hrmp_max_parachain_outbound_channels = 4;
  cfg.hrmp_channel_max_capacity = 8;
  cfg.hrmp_channel_max_message_size = 65536;
  cfg.hrmp_channel_max_total_size = 8192;
  configuration::ActiveConfig::<Runtime>::put(cfg);
  install();
  assert_ok!(XcmPallet::force_xcm_version(
    RuntimeOrigin::root(),
    Box::new(Location::new(0, [Parachain(DEST)])),
    xcm::latest::VERSION
  ));
}

fn snapshot() -> Vec<(u32, Vec<u8>)> {
  dmp::Pallet::<Runtime>::dmq_contents_do_not_call_in_consensus(Id::from(DEST))
    .into_iter()
    .map(|m| (m.sent_at, m.msg))
    .collect()
}

fn message() -> Xcm<RuntimeCall> {
  let local = Location::here();
  let filter = |amount| {
    AssetTransferFilter::ReserveDeposit(Definite(Assets::from((Location::here(), amount))))
  };
  Xcm::<RuntimeCall>(vec![
    WithdrawAsset(Assets::from((local, FEE + PRINCIPAL + BUFFER))),
    InitiateTransfer {
      destination: Location::new(0, [Parachain(DEST)]),
      remote_fees: Some(filter(FEE)),
      preserve_origin: false,
      assets: vec![filter(PRINCIPAL)]
        .try_into()
        .expect("one transfer filter"),
      remote_xcm: Xcm::<()>(vec![DepositAsset {
        assets: AllCounted(1).into(),
        beneficiary: Location::new(
          0,
          [AccountId32 {
            network: None,
            id: AccountId::from([9u8; 32]).into(),
          }],
        ),
      }]),
    },
  ])
}

fn signed_extrinsic(
  call: RuntimeCall,
  pair: &sr25519::Pair,
  account: AccountId,
  nonce: u32,
) -> rococo_runtime::UncheckedExtrinsic {
  let current_block = u64::from(System::block_number().saturating_sub(1));
  let tx_ext: rococo_runtime::TxExtension = (
    frame_system::AuthorizeCall::<Runtime>::new(),
    frame_system::CheckNonZeroSender::<Runtime>::new(),
    frame_system::CheckSpecVersion::<Runtime>::new(),
    frame_system::CheckTxVersion::<Runtime>::new(),
    frame_system::CheckGenesis::<Runtime>::new(),
    frame_system::CheckMortality::<Runtime>::from(sp_runtime::generic::Era::mortal(
      256,
      current_block,
    )),
    frame_system::CheckNonce::<Runtime>::from(nonce),
    frame_system::CheckWeight::<Runtime>::new(),
    pallet_transaction_payment::ChargeTransactionPayment::<Runtime>::from(0),
    frame_metadata_hash_extension::CheckMetadataHash::<Runtime>::new(false),
    frame_system::WeightReclaim::<Runtime>::new(),
  );
  let raw_payload = sp_runtime::generic::SignedPayload::new(call, tx_ext).expect("signed payload");
  let signature = raw_payload.using_encoded(|payload| pair.sign(payload));
  let (call, tx_ext, _) = raw_payload.deconstruct();
  rococo_runtime::UncheckedExtrinsic::new_signed(
    call,
    sp_runtime::MultiAddress::Id(account),
    sp_runtime::MultiSignature::from(signature),
    tx_ext,
  )
}

fn funded_sender() -> (sr25519::Pair, AccountId, AccountId) {
  funded_sender_with(register_destination)
}

fn funded_sender_with(install: impl FnOnce()) -> (sr25519::Pair, AccountId, AccountId) {
  prepare_relay(install);
  System::initialize(
    &2,
    &polkadot_primitives::Hash::default(),
    &Default::default(),
  );
  let alice_pair = sr25519::Pair::from_string("//Alice", None).unwrap();
  let alice_public = MultiSigner::from(sr25519::Public::from(alice_pair.public()));
  let alice: AccountId = alice_public.into_account();
  assert_ok!(Balances::force_set_balance(
    RuntimeOrigin::root(),
    alice.clone().into(),
    FUND,
  ));
  let sovereign: AccountId = Id::from(DEST).into_account_truncating();
  (alice_pair, alice, sovereign)
}

// Sent records the submitted program. Use only its ID to reconstruct the expected router tail.
fn routed_retry(retry: &Xcm<()>, origin: Location) -> Vec<u8> {
  let mut ids = System::read_events_for_pallet::<pallet_xcm::Event<Runtime>>()
    .into_iter()
    .filter_map(|event| match event {
      pallet_xcm::Event::Sent {
        origin: from,
        destination,
        message,
        message_id,
      } if from == origin => {
        assert_eq!(destination, Location::new(0, [Parachain(DEST)]));
        assert_eq!(&message, retry);
        Some(message_id)
      }
      _ => None,
    });
  let id = ids.next().expect("one send from this origin");
  assert_eq!(ids.next(), None);
  let mut wire = retry.clone();
  if !origin.is_here() {
    wire.0.insert(0, DescendOrigin(origin.interior));
  }
  if let Some(SetTopic(topic)) = retry.last() {
    assert_eq!(id, *topic);
  } else {
    assert_ne!(id, [42; 32]);
    wire.0.push(SetTopic(id));
  }
  VersionedXcm::from(wire).encode()
}

fn check_retry_routes(tagged: bool) {
  sp_io::TestExternalities::default().execute_with(|| {
    let (pair, alice, sovereign) = funded_sender();
    assert_ok!(Balances::force_set_balance(
      RuntimeOrigin::root(),
      sovereign.clone().into(),
      FEE,
    ));
    // The beneficiary is a fixture, not evidence of entitlement.
    let mut retry = Xcm::<()>(vec![
      UnpaidExecution {
        weight_limit: Unlimited,
        check_origin: Some(Location::parent()),
      },
      ClaimAsset {
        assets: (Location::parent(), FEE).into(),
        ticket: Location::here(),
      },
      DepositAsset {
        assets: AllCounted(1).into(),
        beneficiary: Location::new(
          0,
          [AccountId32 {
            network: None,
            id: [9; 32],
          }],
        ),
      },
      SetTopic([42; 32]),
    ]);
    assert_eq!(
      VersionedXcm::from(retry.clone()).encode(),
      ROOT_FEE_RETRY_PAYLOAD
    );
    if !tagged {
      assert_eq!(retry.0.pop(), Some(SetTopic([42; 32])));
    }
    let body = || Box::new(VersionedXcm::from(retry.clone()));
    let dest = || Box::new(Location::new(0, [Parachain(DEST)]).into());
    let mut expected = snapshot();
    assert_eq!(
      ParasSudoWrapper::sudo_queue_downward_xcm(
        RuntimeOrigin::signed(alice.clone()),
        DEST.into(),
        body(),
      ),
      Err(sp_runtime::DispatchError::BadOrigin)
    );
    assert_eq!(snapshot(), expected);
    assert_eq!(Balances::free_balance(&alice), FUND);
    assert_eq!(Balances::free_balance(&sovereign), FEE);
    let send = RuntimeCall::XcmPallet(pallet_xcm::Call::send {
      dest: dest(),
      message: body(),
    });
    let result = Executive::apply_extrinsic(signed_extrinsic(send, &pair, alice.clone(), 0));
    assert!(matches!(result, Ok(Ok(()))), "dispatch: {result:?}");
    let paid = Balances::free_balance(&alice);
    assert!(paid < FUND);
    assert_eq!(System::account_nonce(&alice), 1);
    assert_eq!(Balances::free_balance(&sovereign), FEE);
    let signer = AccountId32 {
      network: Some(rococo_runtime::xcm_config::ThisNetwork::get()),
      id: alice.clone().into(),
    };
    let signed = routed_retry(&retry, signer.into());
    assert_eq!(signed.len(), 162);
    expected.push((2, signed));
    assert_eq!(snapshot(), expected);

    assert_ok!(ParasSudoWrapper::sudo_queue_downward_xcm(
      RuntimeOrigin::root(),
      DEST.into(),
      body(),
    ));
    let direct = body().encode();
    assert_eq!(direct.len(), if tagged { 93 } else { 60 });
    expected.push((2, direct));
    assert_eq!(snapshot(), expected);
    assert_eq!(Balances::free_balance(&sovereign), FEE);
    assert_eq!(Balances::free_balance(&alice), paid);

    assert_ok!(XcmPallet::send(RuntimeOrigin::root(), dest(), body()));
    let routed = routed_retry(&retry, Location::here());
    assert_eq!(routed.len(), 93);
    expected.push((2, routed));
    assert_eq!(snapshot(), expected);
    assert_eq!(Balances::free_balance(&sovereign), FEE);
    assert_eq!(Balances::free_balance(&alice), paid);
    assert_eq!(System::account_nonce(&alice), 1);
  });
}

#[test]
fn signed_retry_descends_but_root_dmp_preserves_parent() {
  check_retry_routes(true);
  check_retry_routes(false);
}

enum Refusal {
  Propagate,
  Clear,
  Return(Location),
}

const DEFAULT_LIMIT: u64 = 1_000_000_000_000;

fn split_call(refusal: Refusal, limit: u64) -> RuntimeCall {
  let mut program = message();
  if !matches!(refusal, Refusal::Propagate) {
    let mut handler = vec![ExpectError(Some((2, XcmError::ExceedsMaxMessageSize)))];
    if let Refusal::Return(beneficiary) = refusal {
      handler.push(DepositAsset {
        assets: AllCounted(1).into(),
        beneficiary,
      });
    }
    handler.push(ClearError);
    program.0.insert(1, SetErrorHandler(Xcm(handler)));
  }
  RuntimeCall::XcmPallet(pallet_xcm::Call::execute {
    message: Box::new(VersionedXcm::from(program)),
    max_weight: Weight::from_parts(limit, 1_000_000),
  })
}

fn head() -> polkadot_primitives::Hash {
  let key = polkadot_primitives::well_known_keys::dmq_mqc_head(DEST.into());
  let bytes = sp_io::storage::get(&key).expect("queued message has an MQC head");
  polkadot_primitives::Hash::decode_all(&mut &bytes[..]).unwrap()
}

fn transaction_fee(alice: &AccountId) -> u128 {
  let fees = System::read_events_for_pallet::<pallet_transaction_payment::Event<Runtime>>();
  let [
    pallet_transaction_payment::Event::TransactionFeePaid {
      who,
      actual_fee,
      tip: 0,
    },
  ] = fees.as_slice()
  else {
    panic!("unexpected transaction fees: {fees:?}")
  };
  assert_eq!(who, alice);
  assert!(*actual_fee > 0);
  *actual_fee
}

fn fill_queue(pending: u8) {
  let cfg = configuration::ActiveConfig::<Runtime>::get();
  for i in 0..pending {
    let body = VersionedXcm::from(Xcm::<()>(vec![SetTopic([i; 32])])).encode();
    assert_ok!(rococo_runtime::Dmp::queue_downward_message(
      &cfg,
      DEST.into(),
      body
    ));
  }
}

fn check_minimum_sender(return_now: bool, retained: u128, limit: u64) {
  sp_io::TestExternalities::default().execute_with(|| {
    let (pair, alice, sovereign) = funded_sender();
    fill_queue(33);
    let queue = snapshot();
    let mqc = head();
    let treasury = rococo_runtime::xcm_config::TreasuryAccount::get();
    let revenue = Balances::free_balance(&treasury);
    let backing = Balances::free_balance(&sovereign);
    let origin = Location::new(
      0,
      [AccountId32 {
        network: Some(rococo_runtime::xcm_config::ThisNetwork::get()),
        id: alice.clone().into(),
      }],
    );
    let refusal = if return_now {
      Refusal::Return(origin.clone())
    } else {
      Refusal::Clear
    };
    let tx = signed_extrinsic(split_call(refusal, limit), &pair, alice.clone(), 0);
    let upfront =
      rococo_runtime::TransactionPayment::query_info(tx.clone(), tx.encoded_size() as u32)
        .partial_fee;
    let withdrawal = FEE + PRINCIPAL + BUFFER;
    let initial = withdrawal + upfront + retained;
    assert_ok!(Balances::force_set_balance(
      RuntimeOrigin::root(),
      alice.clone().into(),
      initial
    ));
    System::reset_events();
    assert_ok!(Executive::apply_extrinsic(tx).unwrap());
    let nonce = u32::from(retained != 0);
    assert_eq!(System::account_nonce(&alice), nonce);
    let paid = transaction_fee(&alice);
    let available = Balances::free_balance(&alice);
    let events = System::read_events_for_pallet::<pallet_xcm::Event<Runtime>>();
    let assets = xcm::VersionedAssets::from(Assets::from((Location::here(), withdrawal)));
    if return_now {
      assert_eq!(available, initial - paid);
      assert!(System::account_exists(&alice));
      assert!(!events.iter().any(|e| matches!(
        e,
        pallet_xcm::Event::AssetsTrapped { .. } | pallet_xcm::Event::AssetsTrapFailed { .. }
      )));
    } else {
      assert!(events.iter().any(|e| matches!(
        e,
        pallet_xcm::Event::AssetsTrapped { origin: who, assets: held, .. }
          if who == &origin && held == &assets
      )));
      let claim = RuntimeCall::XcmPallet(pallet_xcm::Call::claim_assets {
        assets: Box::new(assets),
        beneficiary: Box::new(origin.into()),
      });
      let tx = signed_extrinsic(claim, &pair, alice.clone(), nonce);
      let fee =
        rococo_runtime::TransactionPayment::query_info(tx.clone(), tx.encoded_size() as u32)
          .partial_fee;
      assert_eq!(System::account_exists(&alice), retained != 0);
      if retained == 0 {
        assert_eq!(available, 0);
        assert!(paid < upfront);
      } else {
        assert_eq!(available, retained + upfront - paid);
      }
      System::reset_events();
      let result = Executive::apply_extrinsic(tx);
      if retained != 0 && limit == DEFAULT_LIMIT {
        assert!(available >= retained + fee);
        assert_ok!(result.unwrap());
        assert_eq!(System::account_nonce(&alice), nonce + 1);
        assert_eq!(
          Balances::free_balance(&alice),
          available + withdrawal - transaction_fee(&alice)
        );
      } else {
        assert!(
          available < retained + fee,
          "available={available} retained={retained} upfront={upfront} paid={paid} claim={fee}"
        );
        assert_eq!(
          result,
          Err(TransactionValidityError::Invalid(
            InvalidTransaction::Payment
          ))
        );
        assert_eq!(System::account_nonce(&alice), nonce);
        assert_eq!(Balances::free_balance(&alice), available);
        assert!(
          System::read_events_for_pallet::<pallet_transaction_payment::Event<Runtime>>().is_empty()
        );
      }
    }
    assert_eq!(snapshot(), queue);
    assert_eq!(head(), mqc);
    assert_eq!(Balances::free_balance(&sovereign), backing);
    assert_eq!(Balances::free_balance(&treasury), revenue);
  });
}

fn check_split_capacity(pending: u8, refusal: Refusal) {
  sp_io::TestExternalities::default().execute_with(|| {
    let (pair, alice, sovereign) = funded_sender();
    fill_queue(pending);
    let mut expected = snapshot();
    assert_eq!(expected.len(), usize::from(pending));
    let old_head = head();
    let propagate = matches!(refusal, Refusal::Propagate);
    let sender = Balances::free_balance(&alice);
    let backing = Balances::free_balance(&sovereign);
    let treasury = rococo_runtime::xcm_config::TreasuryAccount::get();
    let revenue = Balances::free_balance(&treasury);
    System::reset_events();
    let result = Executive::apply_extrinsic(signed_extrinsic(
      split_call(refusal, DEFAULT_LIMIT),
      &pair,
      alice.clone(),
      0,
    ))
    .expect("funded extrinsic must pass transaction validation");
    assert_eq!(System::account_nonce(&alice), 1);
    let actual_fee = transaction_fee(&alice);
    let debit = sender - Balances::free_balance(&alice) - actual_fee;
    let delivery = Balances::free_balance(&treasury) - revenue;
    let events = System::read_events_for_pallet::<pallet_xcm::Event<Runtime>>();
    if pending == 33 {
      assert_eq!(head(), old_head);
      assert_eq!(Balances::free_balance(&sovereign), backing);
      assert_eq!(delivery, 0);
      if propagate {
        // Queue depth and body size share this SDK error.
        assert_eq!(
          result,
          Err(
            pallet_xcm::Error::<Runtime>::LocalExecutionIncompleteWithError {
              index: 1,
              error: pallet_xcm::ExecutionError::ExceedsMaxMessageSize,
            }
            .into()
          )
        );
        assert_eq!(debit, 0);
        assert!(events.is_empty());
        assert_eq!(snapshot(), expected);
        return;
      }
    } else {
      expected.push((System::block_number(), RELAY_SPLIT_PAYLOAD.to_vec()));
      use sp_runtime::traits::{BlakeTwo256, Hash as _};
      assert_eq!(
        head(),
        BlakeTwo256::hash_of(&(
          old_head,
          System::block_number(),
          BlakeTwo256::hash_of(&RELAY_SPLIT_PAYLOAD),
        ))
      );
      assert_eq!(
        Balances::free_balance(&sovereign),
        backing + FEE + PRINCIPAL
      );
      assert!(delivery > 0 && delivery < BUFFER);
    }
    assert_ok!(result);
    assert_eq!(debit, FEE + PRINCIPAL + BUFFER);
    assert_eq!(snapshot(), expected);
    let traps = events
      .iter()
      .filter_map(|event| match event {
        pallet_xcm::Event::AssetsTrapped { origin, assets, .. } => Some((origin, assets)),
        _ => None,
      })
      .collect::<Vec<_>>();
    let origin = Location::new(
      0,
      [AccountId32 {
        network: Some(rococo_runtime::xcm_config::ThisNetwork::get()),
        id: alice.clone().into(),
      }],
    );

    let trapped = debit - delivery - (Balances::free_balance(&sovereign) - backing);
    let assets = xcm::VersionedAssets::from(Assets::from((Location::here(), trapped)));
    assert_eq!(traps, vec![(&origin, &assets)]);

    // A trap receipt is not a refund. Exercise the sender's own signed recovery.
    let claim = RuntimeCall::XcmPallet(pallet_xcm::Call::claim_assets {
      assets: Box::new(assets),
      beneficiary: Box::new(origin.into()),
    });
    let queued_head = head();
    let funded = Balances::free_balance(&sovereign);
    for nonce in [1, 2] {
      let pre_claim = Balances::free_balance(&alice);
      System::reset_events();
      let result =
        Executive::apply_extrinsic(signed_extrinsic(claim.clone(), &pair, alice.clone(), nonce))
          .expect("claim must pass transaction validation");
      let credit = if nonce == 1 {
        assert_ok!(result);
        trapped
      } else {
        assert_eq!(
          result,
          Err(
            pallet_xcm::Error::<Runtime>::LocalExecutionIncompleteWithError {
              index: 0,
              error: pallet_xcm::ExecutionError::UnknownClaim,
            }
            .into()
          )
        );
        0
      };
      assert_eq!(System::account_nonce(&alice), nonce + 1);
      assert_eq!(
        Balances::free_balance(&alice),
        pre_claim + credit - transaction_fee(&alice)
      );
      assert_eq!(Balances::free_balance(&sovereign), funded);
      assert_eq!(Balances::free_balance(&treasury), revenue + delivery);
      assert_eq!(head(), queued_head);
      assert_eq!(snapshot(), expected);
    }
  });
}

fn check_signed_sudo_order() {
  use rococo_runtime::{RuntimeEvent, SudoConfig};

  sp_io::TestExternalities::default().execute_with(|| {
    let (pair, alice, sovereign) = funded_sender();
    let bob_pair = sr25519::Pair::from_string("//Bob", None).unwrap();
    let bob: AccountId = MultiSigner::from(bob_pair.public()).into_account();
    SudoConfig {
      key: Some(bob.clone()),
    }
    .build();
    assert_ok!(Balances::force_set_balance(
      RuntimeOrigin::root(),
      bob.clone().into(),
      FUND,
    ));
    // Decode the pinned Rococo wire calls: Sudo::sudo(ParasSudoWrapper::sudo_queue_downward_xcm).
    let mut call = ([255u8, 0, 250, 4], Id::from(DEST)).encode();
    call.extend_from_slice(RELAY_SPLIT_PAYLOAD);
    let sudo = signed_extrinsic(
      RuntimeCall::decode_all(&mut &call[..]).unwrap(),
      &bob_pair,
      bob.clone(),
      0,
    );
    let split = signed_extrinsic(
      split_call(Refusal::Propagate, DEFAULT_LIMIT),
      &pair,
      alice.clone(),
      0,
    );
    System::reset_events();
    System::note_finished_initialize();
    let backing = Balances::free_balance(&sovereign);
    let before = sp_io::storage::root(sp_runtime::StateVersion::V1);
    let run = |sudo_first: bool| {
      let mut expected = snapshot();
      for is_sudo in [sudo_first, !sudo_first] {
        let tx = if is_sudo { &sudo } else { &split };
        let balance = Balances::free_balance(&sovereign);
        assert_ok!(Executive::apply_extrinsic(tx.clone()).unwrap());
        expected.push((System::block_number(), RELAY_SPLIT_PAYLOAD.to_vec()));
        assert_eq!(snapshot(), expected);
        assert_eq!(
          Balances::free_balance(&sovereign) - balance,
          if is_sudo { 0 } else { FEE + PRINCIPAL }
        );
      }
      assert_eq!(
        Balances::free_balance(&sovereign),
        backing + FEE + PRINCIPAL
      );
      assert_eq!(System::account_nonce(&alice), 1);
      assert_eq!(System::account_nonce(&bob), 1);
      let phases = System::events()
        .into_iter()
        .filter_map(|record| match record.event {
          RuntimeEvent::Sudo(_) => Some((true, record.phase)),
          RuntimeEvent::XcmPallet(pallet_xcm::Event::Sent { .. }) => Some((false, record.phase)),
          _ => None,
        })
        .collect::<Vec<_>>();
      assert_eq!(
        phases,
        [
          (sudo_first, frame_system::Phase::ApplyExtrinsic(0)),
          (!sudo_first, frame_system::Phase::ApplyExtrinsic(1))
        ]
      );
      (expected, head(), System::account(&sovereign))
    };
    let sudo_first = frame_support::storage::with_transaction(|| {
      let result = run(true);
      frame_support::storage::TransactionOutcome::Rollback(Ok::<_, sp_runtime::DispatchError>(
        result,
      ))
    })
    .unwrap();
    assert_eq!(sp_io::storage::root(sp_runtime::StateVersion::V1), before);
    assert_eq!(run(false), sudo_first);
  });
}

#[test]
fn funded_signed_extrinsic_admits_split_parent_transfer() {
  check_signed_sudo_order();
  check_split_capacity(32, Refusal::Propagate);
  check_split_capacity(33, Refusal::Propagate);
  check_split_capacity(33, Refusal::Clear);
  let ed = rococo_runtime::ExistentialDeposit::get();
  for (retained, limit) in [(0, DEFAULT_LIMIT), (ed, DEFAULT_LIMIT), (ed, 3_000_000_000)] {
    check_minimum_sender(true, retained, limit);
    check_minimum_sender(false, retained, limit);
  }
  sp_io::TestExternalities::default().execute_with(|| {
    let (alice_pair, alice, sovereign) = funded_sender();
    let bob_pair = sr25519::Pair::from_string("//Bob", None).unwrap();
    let bob_public = MultiSigner::from(sr25519::Public::from(bob_pair.public()));
    let bob: AccountId = bob_public.into_account();
    let before_alice = Balances::free_balance(&alice);
    let before_sovereign = Balances::free_balance(&sovereign);
    let before_queue = snapshot();
    // An unfunded signed extrinsic is refused during transaction validation.
    let rejected = Executive::apply_extrinsic(signed_extrinsic(
      split_call(Refusal::Propagate, DEFAULT_LIMIT),
      &bob_pair,
      bob.clone(),
      0,
    ));
    assert!(matches!(
      rejected,
      Err(TransactionValidityError::Invalid(
        InvalidTransaction::Payment
      ))
    ));
    assert_eq!(snapshot(), before_queue);
    assert_eq!(Balances::free_balance(&alice), before_alice);
    assert_eq!(Balances::free_balance(&bob), 0);
    assert_eq!(Balances::free_balance(&sovereign), before_sovereign);

    // Compare the same queue position and topic, not merely the same instruction prefix.
    let direct = |origin| {
      ParasSudoWrapper::sudo_queue_downward_xcm(
        origin,
        DEST.into(),
        Box::new(VersionedXcm::decode_all(&mut &RELAY_SPLIT_PAYLOAD[..]).unwrap()),
      )
    };
    assert!(direct(RuntimeOrigin::signed(alice.clone())).is_err());
    assert_eq!(snapshot(), before_queue);
    let before = sp_io::storage::root(sp_runtime::StateVersion::V1);
    let (direct_queue, direct_head, topped_up) = frame_support::storage::with_transaction(|| {
      assert_ok!(direct(RuntimeOrigin::root()));
      assert_eq!(Balances::free_balance(&alice), before_alice);
      assert_eq!(Balances::free_balance(&sovereign), before_sovereign);
      let appended = snapshot();
      let mqc = head();
      // An unrelated transfer after append can match even the full sovereign account leaf.
      assert_ok!(Balances::transfer_keep_alive(
        RuntimeOrigin::signed(alice.clone()),
        sovereign.clone().into(),
        FEE + PRINCIPAL,
      ));
      assert_eq!(
        Balances::free_balance(&alice),
        before_alice - FEE - PRINCIPAL
      );
      assert_eq!(
        Balances::free_balance(&sovereign),
        before_sovereign + FEE + PRINCIPAL
      );
      assert_eq!(snapshot(), appended);
      assert_eq!(head(), mqc);
      frame_support::storage::TransactionOutcome::Rollback(Ok::<_, sp_runtime::DispatchError>((
        appended,
        mqc,
        System::account(&sovereign),
      )))
    })
    .unwrap();
    assert_eq!(sp_io::storage::root(sp_runtime::StateVersion::V1), before);

    // Root preserves the untagged program. The router normalizes it from the same relay state.
    let wire = VersionedXcm::<()>::decode_all(&mut &RELAY_SPLIT_PAYLOAD[..]).unwrap();
    let tagged = Xcm::<()>::try_from(wire).unwrap();
    let mut bare = tagged.clone();
    let Some(SetTopic(topic)) = bare.0.pop() else {
      panic!("expected relay topic")
    };
    frame_support::storage::with_transaction(|| {
      let untagged = VersionedXcm::from(bare.clone());
      let mut expected = before_queue.clone();
      expected.push((System::block_number(), untagged.encode()));
      assert_ok!(ParasSudoWrapper::sudo_queue_downward_xcm(
        RuntimeOrigin::root(),
        DEST.into(),
        Box::new(untagged),
      ));
      assert_eq!(snapshot(), expected);
      assert_ne!(head(), direct_head);
      assert_eq!(Balances::free_balance(&sovereign), before_sovereign);
      frame_support::storage::TransactionOutcome::Rollback(Ok::<_, sp_runtime::DispatchError>(()))
    })
    .unwrap();
    assert_eq!(sp_io::storage::root(sp_runtime::StateVersion::V1), before);

    // A raw router ticket authenticates neither the executor path nor the reserve deposits.
    assert_ne!(topic, ROUTER_SPLIT_TOPIC);
    for (program, id) in [(tagged, topic), (bare.clone(), ROUTER_SPLIT_TOPIC)] {
      frame_support::storage::with_transaction(|| {
        use rococo_runtime::xcm_config::XcmRouter;
        use sp_runtime::traits::{BlakeTwo256, Hash as _};
        let mut dest = Some(Location::new(0, [Parachain(DEST)]));
        let (ticket, price) = XcmRouter::validate(&mut dest, &mut Some(program)).unwrap();
        assert!(!price.inner().is_empty());
        assert_eq!(snapshot(), before_queue);
        let key = polkadot_primitives::well_known_keys::dmq_mqc_head(DEST.into());
        assert!(!sp_io::storage::exists(&key));
        let old_head = polkadot_primitives::Hash::default();
        assert_eq!(XcmRouter::deliver(ticket).unwrap(), id);
        let mut normalized = bare.clone();
        normalized.0.push(SetTopic(id));
        let bytes = VersionedXcm::from(normalized).encode();
        let mut expected = before_queue.clone();
        expected.push((System::block_number(), bytes.clone()));
        assert_eq!(snapshot(), expected);
        assert_eq!(
          head(),
          BlakeTwo256::hash_of(&(
            old_head,
            System::block_number(),
            BlakeTwo256::hash_of(&bytes)
          ))
        );
        assert_eq!(head() == direct_head, id == topic);
        assert_eq!(Balances::free_balance(&alice), before_alice);
        assert_eq!(Balances::free_balance(&sovereign), before_sovereign);
        frame_support::storage::TransactionOutcome::Rollback(Ok::<_, sp_runtime::DispatchError>(()))
      })
      .unwrap();
      assert_eq!(sp_io::storage::root(sp_runtime::StateVersion::V1), before);
    }

    // A real funded signed extrinsic validates, pays its fee and backs the split transfer.
    let xt = signed_extrinsic(
      split_call(Refusal::Propagate, DEFAULT_LIMIT),
      &alice_pair,
      alice.clone(),
      System::account_nonce(&alice),
    );
    // Reuse the exact signed bytes. Direct Root is a call, not a second extrinsic.
    let root_first = frame_support::storage::with_transaction(|| {
      let events = System::events();
      assert_ok!(direct(RuntimeOrigin::root()));
      assert_eq!(System::events(), events);
      assert_eq!(snapshot(), direct_queue);
      assert_eq!(Balances::free_balance(&sovereign), before_sovereign);
      assert_ok!(Executive::apply_extrinsic(xt.clone()).unwrap());
      assert_eq!(System::account(&sovereign), topped_up);
      frame_support::storage::TransactionOutcome::Rollback(Ok::<_, sp_runtime::DispatchError>((
        snapshot(),
        head(),
        System::events(),
      )))
    })
    .unwrap();
    assert_eq!(sp_io::storage::root(sp_runtime::StateVersion::V1), before);
    let result = Executive::apply_extrinsic(xt);
    assert!(matches!(result, Ok(Ok(()))), "dispatch: {result:?}");
    let after_alice = Balances::free_balance(&alice);
    let after_sovereign = Balances::free_balance(&sovereign);
    assert_eq!(after_sovereign, before_sovereign + FEE + PRINCIPAL);
    assert!(after_alice < before_alice - FEE - PRINCIPAL);
    assert_eq!(System::account_nonce(&alice), 1);
    let queue = snapshot();
    assert_eq!(queue.len(), before_queue.len() + 1);
    assert_eq!(queue, direct_queue);
    assert_eq!(head(), direct_head);
    assert_eq!(System::account(&sovereign), topped_up);
    assert_eq!(queue.last().unwrap().1.as_slice(), RELAY_SPLIT_PAYLOAD);
    let wire = VersionedXcm::<()>::decode_all(&mut &queue.last().unwrap().1[..]).unwrap();
    let delivered = Xcm::<()>::try_from(wire).unwrap();
    match delivered.0.as_slice() {
      [
        ReserveAssetDeposited(fee_assets),
        PayFees { asset: fee_asset },
        ReserveAssetDeposited(principal_assets),
        ClearOrigin,
        DepositAsset { beneficiary, .. },
        ..,
      ] => {
        assert_eq!(*fee_assets, Assets::from((Location::parent(), FEE)));
        assert_eq!(*fee_asset, Asset::from((Location::parent(), FEE)));
        assert_eq!(
          *principal_assets,
          Assets::from((Location::parent(), PRINCIPAL))
        );
        assert_eq!(
          *beneficiary,
          Location::new(
            0,
            [AccountId32 {
              network: None,
              id: AccountId::from([9u8; 32]).into()
            }],
          )
        );
      }
      other => panic!("unexpected split message: {other:?}"),
    }

    let events = System::events();
    let sent = System::read_events_for_pallet::<pallet_xcm::Event<Runtime>>()
      .into_iter()
      .filter(|e| matches!(e, pallet_xcm::Event::Sent { .. }))
      .count();
    assert_eq!(sent, 1);
    assert_ok!(direct(RuntimeOrigin::root()));
    assert_eq!(System::events(), events);
    assert_eq!(System::account(&sovereign), topped_up);
    let mut twice = queue;
    twice.push(twice.last().unwrap().clone());
    assert_eq!(snapshot(), twice);
    assert_eq!(root_first, (twice, head(), events));
  });
}
