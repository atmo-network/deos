// Only the funded overlay defines this dispatchable. Setup is not signed reachability.
#[test]
fn signed_fixed_split() {
  use polkadot_runtime_parachains::FeeTracker;
  use rococo_runtime::{Dmp, ExistentialDeposit, TransactionPayment, xcm_config::XcmRouter};
  use sp_runtime::{
    DispatchError,
    traits::{BlakeTwo256, Hash as _},
  };

  #[derive(Clone, Copy, PartialEq, Debug)]
  enum Case {
    Exact,
    Surplus,
    Short,
    Cap,
    Late,
    OtherSigner,
  }
  for case in [
    Case::Exact,
    Case::Surplus,
    Case::Short,
    Case::Cap,
    Case::Late,
    Case::OtherSigner,
  ] {
    sp_io::TestExternalities::default().execute_with(|| {
      let (pair, alice, sovereign) = funded_sender();
      let (pair, payer) = if case == Case::OtherSigner {
        let bob = sr25519::Pair::from_string("//Bob", None).unwrap();
        let account = MultiSigner::from(bob.public()).into_account();
        (bob, account)
      } else {
        (pair, alice)
      };
      if case == Case::Late {
        fill_queue(1);
      }
      let queue = snapshot();
      let key = polkadot_primitives::well_known_keys::dmq_mqc_head(DEST.into());
      let old_head = sp_io::storage::get(&key);
      assert_eq!(old_head.is_some(), case == Case::Late);
      let factor = Dmp::get_fee_factor(DEST.into());
      let treasury = rococo_runtime::xcm_config::TreasuryAccount::get();
      let revenue = Balances::free_balance(&treasury);
      let backing = Balances::free_balance(&sovereign);
      let wire = VersionedXcm::<()>::decode_all(&mut &RELAY_SPLIT_PAYLOAD[..]).unwrap();
      let mut program = Xcm::<()>::try_from(wire).unwrap();
      let dest = Location::new(0, [Parachain(DEST)]);
      let (ticket, price) =
        XcmRouter::validate(&mut Some(dest), &mut Some(program.clone())).unwrap();
      assert!(matches!(
        XcmRouter::deliver(ticket),
        Err(SendError::Transport(_))
      ));
      assert!(
        ParasSudoWrapper::sudo_queue_downward_xcm(
          RuntimeOrigin::root(),
          DEST.into(),
          Box::new(VersionedXcm::from(program.clone()))
        )
        .is_err()
      );
      assert_eq!(snapshot(), queue);
      assert_eq!(sp_io::storage::get(&key), old_head);
      let [
        Asset {
          id,
          fun: Fungible(delivery),
        },
      ] = price.inner().as_slice()
      else {
        panic!("one delivery charge")
      };
      assert_eq!(id.0, Location::here());
      assert!(*delivery > 0 && *delivery < BUFFER);
      let max_delivery = match case {
        Case::Surplus => BUFFER,
        Case::Cap => *delivery - 1,
        _ => *delivery,
      };
      let call = RuntimeCall::Dmp(dmp::Call::fixed_split { max_delivery });
      let tx = signed_extrinsic(call, &pair, payer.clone(), 0);
      let upfront =
        TransactionPayment::query_info(tx.clone(), tx.encoded_size() as u32).partial_fee;
      let reserve = FEE + PRINCIPAL;
      let retained = ExistentialDeposit::get() + max_delivery.saturating_sub(*delivery);
      let initial = upfront + reserve + delivery + retained - u128::from(case == Case::Short);
      assert_ok!(Balances::force_set_balance(
        RuntimeOrigin::root(),
        payer.clone().into(),
        initial
      ));
      let issuance = Balances::total_issuance();
      System::reset_events();
      let result = Executive::apply_extrinsic(tx).expect("signed validation");
      let paid = transaction_fee(&payer);
      assert!(System::account_exists(&payer));
      assert_eq!(System::account_nonce(&payer), 1);
      // No author in this fixture: the transaction charge alone leaves issuance.
      assert_eq!(Balances::total_issuance(), issuance - paid);
      assert_eq!(Dmp::get_fee_factor(DEST.into()), factor);
      assert!(System::read_events_for_pallet::<pallet_xcm::Event<Runtime>>().is_empty());
      match case {
        Case::Exact | Case::Surplus => assert_eq!(result, Ok(())),
        Case::Cap => assert_eq!(result, Err(DispatchError::Other("split cap"))),
        Case::Late => assert_eq!(result, Err(DispatchError::Other("split position"))),
        Case::OtherSigner => assert_eq!(result, Err(DispatchError::BadOrigin)),
        Case::Short => assert_eq!(
          result,
          Err(DispatchError::Token(sp_runtime::TokenError::NotExpendable))
        ),
      }
      if !matches!(case, Case::Exact | Case::Surplus) {
        assert_eq!(Balances::free_balance(&payer), initial - paid);
        assert_eq!(Balances::free_balance(&sovereign), backing);
        assert_eq!(Balances::free_balance(&treasury), revenue);
        assert_eq!(snapshot(), queue);
        assert_eq!(sp_io::storage::get(&key), old_head);
        return;
      }
      assert_eq!(Balances::free_balance(&payer), retained + upfront - paid);
      assert_eq!(Balances::free_balance(&sovereign), backing + reserve);
      assert_eq!(Balances::free_balance(&treasury), revenue + delivery);
      let appended = snapshot();
      let [(height, bytes)] = appended.as_slice() else {
        panic!("one split")
      };
      assert_eq!(*height, System::block_number());
      let wire = VersionedXcm::<()>::decode_all(&mut &bytes[..]).unwrap();
      // Reusing the actual funded topic through either ordinary path grants no authority.
      let mut actual = Xcm::<()>::try_from(wire.clone()).unwrap();
      let dest = Location::new(0, [Parachain(DEST)]);
      let (ticket, _) = XcmRouter::validate(&mut Some(dest), &mut Some(actual.clone())).unwrap();
      assert!(matches!(
        XcmRouter::deliver(ticket),
        Err(SendError::Transport(_))
      ));
      assert!(
        ParasSudoWrapper::sudo_queue_downward_xcm(
          RuntimeOrigin::root(),
          DEST.into(),
          Box::new(wire)
        )
        .is_err()
      );
      assert_eq!(snapshot(), appended);
      assert_eq!(Balances::free_balance(&sovereign), backing + reserve);
      assert!(matches!(actual.0.pop(), Some(SetTopic(_))));
      assert!(matches!(program.0.pop(), Some(SetTopic(_))));
      assert_eq!(actual, program);
      assert_eq!(
        head(),
        BlakeTwo256::hash_of(&(
          polkadot_primitives::Hash::default(),
          *height,
          BlakeTwo256::hash_of(bytes)
        ))
      );
    });
  }
}
