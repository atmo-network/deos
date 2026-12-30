// Included only in the isolated native append-refusal profile.
#[test]
fn split_refusal_at_final_append() {
  use rococo_runtime::xcm_config::XcmRouter;

  sp_io::TestExternalities::default().execute_with(|| {
    let (pair, alice, sovereign) = funded_sender();
    fill_queue(1);
    let queued = snapshot();
    let mqc = head();
    let backing = Balances::free_balance(&sovereign);
    let sender = Balances::free_balance(&alice);
    let treasury = rococo_runtime::xcm_config::TreasuryAccount::get();
    let revenue = Balances::free_balance(&treasury);

    let wire = VersionedXcm::<()>::decode_all(&mut &RELAY_SPLIT_PAYLOAD[..]).unwrap();
    let tagged = Xcm::<()>::try_from(wire).unwrap();
    let mut bare = tagged.clone();
    assert!(matches!(bare.0.pop(), Some(SetTopic(_))));
    let mut changed = bare.clone();
    changed.0[2] = ReserveAssetDeposited(Assets::from((Location::parent(), PRINCIPAL + 1)));
    for program in [tagged, bare, changed] {
      let wire = VersionedXcm::from(program.clone());
      let config = configuration::ActiveConfig::<Runtime>::get();
      assert_ok!(rococo_runtime::Dmp::can_queue_downward_message(
        &config,
        &DEST.into(),
        &wire.encode()
      ));
      assert!(matches!(
        rococo_runtime::Dmp::queue_downward_message(&config, DEST.into(), wire.encode()),
        Err(dmp::QueueDownwardMessageError::Unroutable)
      ));
      assert!(
        ParasSudoWrapper::sudo_queue_downward_xcm(
          RuntimeOrigin::root(),
          DEST.into(),
          Box::new(wire),
        )
        .is_err()
      );
      let mut dest = Some(Location::new(0, [Parachain(DEST)]));
      let (ticket, _) = XcmRouter::validate(&mut dest, &mut Some(program)).unwrap();
      assert!(matches!(
        XcmRouter::deliver(ticket),
        Err(SendError::Transport(_))
      ));
      assert_eq!(snapshot(), queued);
      assert_eq!(head(), mqc);
    }

    System::reset_events();
    let tx = signed_extrinsic(
      split_call(Refusal::Propagate, DEFAULT_LIMIT),
      &pair,
      alice.clone(),
      0,
    );
    assert_eq!(
      Executive::apply_extrinsic(tx).unwrap(),
      Err(
        pallet_xcm::Error::<Runtime>::LocalExecutionIncompleteWithError {
          index: 1,
          error: pallet_xcm::ExecutionError::Transport,
        }
        .into()
      )
    );
    assert_eq!(System::account_nonce(&alice), 1);
    assert_eq!(
      sender - Balances::free_balance(&alice),
      transaction_fee(&alice)
    );
    assert_eq!(Balances::free_balance(&sovereign), backing);
    assert_eq!(Balances::free_balance(&treasury), revenue);
    assert!(System::read_events_for_pallet::<pallet_xcm::Event<Runtime>>().is_empty());
    assert_eq!(snapshot(), queued);
    assert_eq!(head(), mqc);

    // An unrelated Parent retry still traverses the same Root writer.
    assert_ok!(ParasSudoWrapper::sudo_queue_downward_xcm(
      RuntimeOrigin::root(),
      DEST.into(),
      Box::new(VersionedXcm::decode_all(&mut &ROOT_FEE_RETRY_PAYLOAD[..]).unwrap()),
    ));
    let mut expected = queued;
    expected.push((System::block_number(), ROOT_FEE_RETRY_PAYLOAD.to_vec()));
    assert_eq!(snapshot(), expected);
    assert_ne!(head(), mqc);
  });
}
