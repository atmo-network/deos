//! Pinned 2611 Rococo native funded-sender checks for Parent transfer and retry authority.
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

fn prepare_relay() {
  System::set_block_number(1);
  let mut cfg = configuration::ActiveConfig::<Runtime>::get();
  cfg.max_downward_message_size = 1 << 20;
  cfg.hrmp_max_parachain_inbound_channels = 4;
  cfg.hrmp_max_parachain_outbound_channels = 4;
  cfg.hrmp_channel_max_capacity = 8;
  cfg.hrmp_channel_max_message_size = 65536;
  cfg.hrmp_channel_max_total_size = 8192;
  configuration::ActiveConfig::<Runtime>::put(cfg);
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

fn synthetic_split() -> Xcm<()> {
  Xcm::<()>(vec![
    ReserveAssetDeposited(Assets::from((Location::parent(), FEE))),
    PayFees {
      asset: Asset::from((Location::parent(), FEE)),
    },
    ReserveAssetDeposited(Assets::from((Location::parent(), PRINCIPAL))),
    ClearOrigin,
    DepositAsset {
      assets: AllCounted(1).into(),
      beneficiary: Location::new(
        0,
        [AccountId32 {
          network: None,
          id: AccountId::from([9u8; 32]).into(),
        }],
      ),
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
  prepare_relay();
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

#[test]
fn funded_signed_extrinsic_admits_split_parent_transfer() {
  sp_io::TestExternalities::default().execute_with(|| {
    let (alice_pair, alice, sovereign) = funded_sender();
    let bob_pair = sr25519::Pair::from_string("//Bob", None).unwrap();
    let bob_public = MultiSigner::from(sr25519::Public::from(bob_pair.public()));
    let bob: AccountId = bob_public.into_account();
    let before_alice = Balances::free_balance(&alice);
    let before_sovereign = Balances::free_balance(&sovereign);
    let before_queue = snapshot();
    let execute = || {
      RuntimeCall::XcmPallet(pallet_xcm::Call::execute {
        message: Box::new(VersionedXcm::from(message())),
        max_weight: Weight::from_parts(1_000_000_000_000, 1_000_000),
      })
    };

    // An unfunded signed extrinsic is refused during transaction validation.
    let rejected =
      Executive::apply_extrinsic(signed_extrinsic(execute(), &bob_pair, bob.clone(), 0));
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

    // The privileged direct writer rejects a signed caller but can enqueue an unbacked payload.
    assert!(
      ParasSudoWrapper::sudo_queue_downward_xcm(
        RuntimeOrigin::signed(alice.clone()),
        DEST.into(),
        Box::new(VersionedXcm::from(synthetic_split())),
      )
      .is_err()
    );
    assert_eq!(snapshot(), before_queue);
    assert_ok!(ParasSudoWrapper::sudo_queue_downward_xcm(
      RuntimeOrigin::root(),
      DEST.into(),
      Box::new(VersionedXcm::from(synthetic_split())),
    ));
    let after_synthetic = snapshot();
    assert_eq!(after_synthetic.len(), before_queue.len() + 1);
    assert_eq!(Balances::free_balance(&alice), before_alice);
    assert_eq!(Balances::free_balance(&sovereign), before_sovereign);

    // A real funded signed extrinsic validates, pays its fee and backs the split transfer.
    let xt = signed_extrinsic(
      execute(),
      &alice_pair,
      alice.clone(),
      System::account_nonce(&alice),
    );
    let result = Executive::apply_extrinsic(xt);
    assert!(matches!(result, Ok(Ok(()))), "dispatch: {result:?}");
    let after_alice = Balances::free_balance(&alice);
    let after_sovereign = Balances::free_balance(&sovereign);
    assert_eq!(after_sovereign, before_sovereign + FEE + PRINCIPAL);
    assert!(after_alice < before_alice - FEE - PRINCIPAL);
    assert_eq!(System::account_nonce(&alice), 1);
    let queue = snapshot();
    assert_eq!(queue.len(), after_synthetic.len() + 1);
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
  });
}
