// Synthetic registration inputs, not executable DEOS code or a real genesis header.
const HEAD: &[u8] = b"fixture-head";
const CODE: &[u8] = b"fixture-code";

fn fixture_args(head: &[u8], code: &[u8]) -> paras::ParaGenesisArgs {
  paras::ParaGenesisArgs {
    genesis_head: polkadot_primitives::HeadData(head.to_vec()),
    validation_code: polkadot_primitives::ValidationCode(code.to_vec()),
    para_kind: paras::ParaKind::Parathread,
  }
}

fn install_fixture(head: &[u8], code: &[u8]) {
  paras::GenesisConfig::<Runtime> {
    paras: vec![(DEST.into(), fixture_args(head, code))],
    ..Default::default()
  }
  .build();
}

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
    OtherSigner,
  }
  for case in [
    Case::Exact,
    Case::Surplus,
    Case::Short,
    Case::Cap,
    Case::OtherSigner,
  ] {
    sp_io::TestExternalities::default().execute_with(|| {
      let (pair, alice, sovereign) = funded_sender_with(|| install_fixture(HEAD, CODE));
      let (pair, payer) = if case == Case::OtherSigner {
        let bob = sr25519::Pair::from_string("//Bob", None).unwrap();
        let account = MultiSigner::from(bob.public()).into_account();
        (bob, account)
      } else {
        (pair, alice)
      };
      let queue = snapshot();
      let key = polkadot_primitives::well_known_keys::dmq_mqc_head(DEST.into());
      let old_head = sp_io::storage::get(&key);
      assert!(old_head.is_none());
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
        Case::OtherSigner => assert_eq!(result, Err(DispatchError::BadOrigin)),
        Case::Short => assert_eq!(
          result,
          Err(DispatchError::Token(sp_runtime::TokenError::NotExpendable))
        ),
      }
      if !matches!(case, Case::Exact | Case::Surplus) {
        assert_eq!(Dmp::split_use(), None);
        assert!(rococo_runtime::Paras::split_available());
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
      assert_eq!(Dmp::split_use(), Some(Some(head())));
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

#[test]
fn signed_split_distinguishes_routability_from_installation() {
  use polkadot_primitives::{HeadData, ValidationCode};
  use rococo_runtime::{Dmp, Paras};
  use sp_runtime::{
    DispatchError,
    traits::{BlakeTwo256, Hash as _},
  };

  #[derive(Clone, Copy, PartialEq)]
  enum Setup {
    Absent,
    RootHead,
    Placeholder,
    WrongHead,
    WrongCode,
    Rebuilt,
    ForceSet,
    ForceNote,
    Registrar,
    RolledBack,
    Genesis,
  }
  let para = Id::from(DEST);
  for setup in [
    Setup::Genesis,
    Setup::Absent,
    Setup::RootHead,
    Setup::Placeholder,
    Setup::WrongHead,
    Setup::WrongCode,
    Setup::Rebuilt,
    Setup::ForceSet,
    Setup::ForceNote,
    Setup::Registrar,
    Setup::RolledBack,
  ] {
    sp_io::TestExternalities::default().execute_with(|| {
      let expected_head = HeadData(if matches!(setup, Setup::Placeholder | Setup::WrongHead) {
        vec![1]
      } else {
        HEAD.to_vec()
      });
      let expected_code =
        ValidationCode(if matches!(setup, Setup::Placeholder | Setup::WrongCode) {
          vec![1]
        } else {
          CODE.to_vec()
        });
      let (pair, payer, sovereign) = funded_sender_with(|| match setup {
        Setup::Absent => (),
        Setup::RootHead => {
          assert_ok!(Paras::force_set_current_head(
            RuntimeOrigin::root(),
            para,
            expected_head.clone()
          ));
        }
        Setup::Placeholder => register_destination(),
        Setup::Rebuilt => {
          // Direct fixture reconstruction only, not a session offboard/re-onboard.
          register_destination();
          assert!(!Paras::split_available());
          install_fixture(HEAD, CODE);
        }
        Setup::RolledBack => {
          use frame_support::storage::{TransactionOutcome, with_transaction};
          let before = sp_io::storage::root(sp_runtime::StateVersion::V1);
          with_transaction(|| {
            install_fixture(HEAD, CODE);
            assert!(Paras::split_available());
            TransactionOutcome::Rollback(Ok::<_, DispatchError>(()))
          })
          .unwrap();
          assert_eq!(sp_io::storage::root(sp_runtime::StateVersion::V1), before);
        }
        _ => install_fixture(&expected_head.0, &expected_code.0),
      });
      // The isolated host defaults to zero head bytes. A rejected update must
      // not consume eligibility; then admit the same header size as formation.
      if setup == Setup::Registrar {
        assert_eq!(
          configuration::ActiveConfig::<Runtime>::get().max_head_data_size,
          0
        );
        assert!(
          rococo_runtime::Registrar::set_current_head(
            RuntimeOrigin::root(),
            para,
            HeadData(vec![9, 8, 7])
          )
          .is_err()
        );
        assert_eq!(
          paras::Heads::<Runtime>::get(para),
          Some(expected_head.clone())
        );
        assert!(Paras::split_available());
      }
      configuration::ActiveConfig::<Runtime>::mutate(|cfg| cfg.max_head_data_size = 32 * 1024);
      if matches!(setup, Setup::ForceSet | Setup::ForceNote | Setup::Registrar) {
        assert!(Paras::split_available());
        // Same successor bytes as the availability-backed formation control.
        let next = HeadData(vec![9, 8, 7]);
        let replace = |head| match setup {
          Setup::ForceSet => Paras::force_set_current_head(RuntimeOrigin::root(), para, head),
          Setup::ForceNote => Paras::force_note_new_head(RuntimeOrigin::root(), para, head),
          Setup::Registrar => {
            rococo_runtime::Registrar::set_current_head(RuntimeOrigin::root(), para, head)
          }
          _ => unreachable!(),
        };
        use frame_support::storage::{TransactionOutcome, with_transaction};
        let before = sp_io::storage::root(sp_runtime::StateVersion::V1);
        with_transaction(|| {
          assert_ok!(replace(next.clone()));
          assert!(!Paras::split_available());
          TransactionOutcome::Rollback(Ok::<_, DispatchError>(()))
        })
        .unwrap();
        assert_eq!(sp_io::storage::root(sp_runtime::StateVersion::V1), before);
        assert!(Paras::split_available());
        assert_ok!(replace(next.clone()));
        assert_eq!(paras::Heads::<Runtime>::get(para), Some(next));
        assert!(!Paras::split_available());
        // Restoring the original bytes cannot undo the intervening replacement.
        assert_ok!(replace(expected_head.clone()));
      }
      let routable = !matches!(setup, Setup::Absent | Setup::RolledBack);
      let installed = routable && setup != Setup::RootHead;
      assert_eq!(Paras::split_available(), setup == Setup::Genesis);
      assert_eq!(Paras::is_valid_para(para), installed);
      assert_eq!(Paras::can_schedule_para_initialize(&para), !installed);
      assert_eq!(
        paras::Heads::<Runtime>::get(para),
        routable.then_some(expected_head)
      );
      assert_eq!(
        paras::CurrentCodeHash::<Runtime>::get(para),
        installed.then(|| expected_code.hash())
      );
      let cfg = configuration::ActiveConfig::<Runtime>::get();
      let probe = VersionedXcm::from(Xcm::<()>(vec![SetTopic([0; 32])]));
      let preflight = Dmp::can_queue_downward_message(&cfg, &para, &probe.encode());
      if routable {
        assert_ok!(preflight);
      } else {
        assert!(matches!(
          preflight,
          Err(dmp::QueueDownwardMessageError::Unroutable)
        ));
      }
      if !installed {
        // An unrelated message avoids the protected-family denial.
        assert!(
          ParasSudoWrapper::sudo_queue_downward_xcm(RuntimeOrigin::root(), para, Box::new(probe))
            .is_err()
        );
      }
      let key = polkadot_primitives::well_known_keys::dmq_mqc_head(para);
      assert!(snapshot().is_empty() && sp_io::storage::get(&key).is_none());
      assert_eq!(Dmp::split_use(), None);
      let treasury = rococo_runtime::xcm_config::TreasuryAccount::get();
      let revenue = Balances::free_balance(&treasury);
      let backing = Balances::free_balance(&sovereign);
      let issuance = Balances::total_issuance();
      let call = RuntimeCall::Dmp(dmp::Call::fixed_split {
        max_delivery: BUFFER,
      });
      System::reset_events();
      let result = Executive::apply_extrinsic(signed_extrinsic(call, &pair, payer.clone(), 0))
        .expect("signed validation");
      let paid = transaction_fee(&payer);
      assert_eq!(System::account_nonce(&payer), 1);
      assert_eq!(Balances::total_issuance(), issuance - paid);
      let delivery = Balances::free_balance(&treasury) - revenue;
      let reserve = Balances::free_balance(&sovereign) - backing;
      assert_eq!(
        Balances::free_balance(&payer),
        FUND - paid - reserve - delivery
      );
      assert!(!Paras::split_available());
      if setup != Setup::Genesis {
        assert_eq!(result, Err(DispatchError::Other("split inactive")));
        assert_eq!((delivery, reserve), (0, 0));
        assert_eq!(Dmp::split_use(), None);
        assert!(snapshot().is_empty() && sp_io::storage::get(&key).is_none());
        return;
      }
      assert_eq!(result, Ok(()));
      assert!(delivery > 0 && delivery <= BUFFER);
      assert_eq!(reserve, FEE + PRINCIPAL);
      let queue = snapshot();
      let [(at, body)] = queue.as_slice() else {
        panic!("one append")
      };
      assert_eq!(*at, 2);
      let link = BlakeTwo256::hash_of(&(
        polkadot_primitives::Hash::default(),
        *at,
        BlakeTwo256::hash_of(body),
      ));
      assert_eq!(head(), link);
      assert_eq!(Dmp::split_use(), Some(Some(link)));
      assert!(Paras::is_valid_para(para));
      for replace in [
        Paras::force_set_current_head,
        Paras::force_note_new_head,
        rococo_runtime::Registrar::set_current_head,
      ] {
        assert_ok!(replace(
          RuntimeOrigin::root(),
          para,
          HeadData(vec![9, 8, 7])
        ));
        assert!(!Paras::split_available());
        assert_eq!(Dmp::split_use(), Some(Some(link)));
        assert_eq!(snapshot(), queue);
        assert_eq!(head(), link);
      }
    });
  }
}

fn send_fixed(pair: &sr25519::Pair, payer: &AccountId, nonce: u32) -> sp_runtime::DispatchResult {
  let call = RuntimeCall::Dmp(dmp::Call::fixed_split {
    max_delivery: BUFFER,
  });
  System::reset_events();
  Executive::apply_extrinsic(signed_extrinsic(call, pair, payer.clone(), nonce))
    .expect("signed validation")
}

#[test]
fn outstanding_split_blocks_cleanup_even_after_transport_pruning() {
  use frame_support::storage::{TransactionOutcome, with_transaction};
  use polkadot_runtime_parachains::schedule_para_cleanup;
  use rococo_runtime::{Dmp, Paras, ParasShared, Registrar};
  use sp_runtime::{DispatchError, StateVersion};

  let para = Id::from(DEST);
  let peer = Id::from(DEST + 1);
  sp_io::TestExternalities::default().execute_with(|| {
    let (pair, payer, sovereign) = funded_sender_with(|| {
      install_fixture(HEAD, CODE);
      paras::GenesisConfig::<Runtime> {
        paras: vec![(peer, fixture_args(&[1], &[1]))],
        ..Default::default()
      }
      .build();
    });
    let target = ParasShared::scheduled_session();
    let refuse = || {
      let root = || sp_io::storage::root(StateVersion::V1);
      let before = root();
      // No outer storage layer to hide partial writes in the shared scheduler.
      assert_eq!(schedule_para_cleanup::<Runtime>(para), Err(()));
      assert_eq!(root(), before);
      assert!(ParasSudoWrapper::sudo_schedule_para_cleanup(RuntimeOrigin::root(), para).is_err());
      assert_eq!(root(), before);
      assert!(Registrar::deregister(RuntimeOrigin::root(), para).is_err());
      assert_eq!(root(), before);
      assert!(Paras::is_valid_para(para));
      assert!(!paras::ActionsQueue::<Runtime>::get(target).contains(&para));
    };
    // Inject the exact transient state, not a second API or a reachable callback.
    let before = sp_io::storage::root(StateVersion::V1);
    with_transaction(|| {
      sp_io::storage::set(
        &frame_support::storage::storage_prefix(b"Paras", b"SplitAvailable"),
        &false.encode(),
      );
      sp_io::storage::set(
        &frame_support::storage::storage_prefix(b"Dmp", b"SplitUse"),
        &None::<polkadot_primitives::Hash>.encode(),
      );
      assert!(!Paras::split_available());
      assert_eq!(Dmp::split_use(), Some(None));
      refuse();
      TransactionOutcome::Rollback(Ok::<_, DispatchError>(()))
    })
    .unwrap();
    assert_eq!(sp_io::storage::root(StateVersion::V1), before);
    assert!(Paras::split_available());
    assert_eq!(Dmp::split_use(), None);
    assert_eq!(send_fixed(&pair, &payer, 0), Ok(()));
    let link = head();
    assert_eq!(snapshot().len(), 1);
    assert_eq!(Dmp::split_use(), Some(Some(link)));
    refuse();
    assert_ok!(ParasSudoWrapper::sudo_schedule_para_cleanup(
      RuntimeOrigin::root(),
      peer
    ));
    assert!(Paras::is_offboarding(peer));
    assert_eq!(paras::ActionsQueue::<Runtime>::get(target), vec![peer]);
    // Use the SDK queue primitive directly; this is not candidate inclusion or a delivery receipt.
    dmp::inbound_downward_queue::InboundDownwardQueue::<Runtime>::drop_front_n(para, 1).unwrap();
    assert!(snapshot().is_empty());
    assert_eq!(head(), link);
    refuse();
    fill_queue(1);
    assert_ne!(head(), link);
    refuse();
    assert_eq!(Dmp::split_use(), Some(Some(link)));
    assert_eq!(Balances::free_balance(&sovereign), FEE + PRINCIPAL);
  });
}

#[test]
fn offboarding_closes_before_dmp_cleanup() {
  use frame_support::{
    storage::{TransactionOutcome, with_transaction},
    traits::{Hooks, OneSessionHandler},
  };
  use polkadot_runtime_parachains::shared;
  use rococo_runtime::{Dmp, Initializer, Paras, ParasShared, Session};
  use sp_runtime::{DispatchError, StateVersion};

  let para = Id::from(DEST);
  sp_io::TestExternalities::default().execute_with(|| {
    let (pair, payer, sovereign) = funded_sender_with(|| install_fixture(HEAD, CODE));
    assert!(Paras::split_available());
    fill_queue(1);
    let queue = snapshot();
    assert_eq!(queue.len(), 1);
    let link = head();
    let target = ParasShared::scheduled_session();
    let schedule = || {
      assert_ok!(ParasSudoWrapper::sudo_schedule_para_cleanup(
        RuntimeOrigin::root(),
        para
      ));
      assert!(Paras::is_offboarding(para));
      assert!(!Paras::is_valid_para(para));
      assert_eq!(paras::ActionsQueue::<Runtime>::get(target), vec![para]);
      assert!(!Paras::split_available());
      assert_eq!(Dmp::split_use(), None);
      assert_eq!(snapshot(), queue);
      assert_eq!(head(), link);
      assert_ok!(Dmp::can_queue_downward_message(
        &configuration::ActiveConfig::<Runtime>::get(),
        &para,
        &queue[0].1
      ));
    };
    let before = sp_io::storage::root(StateVersion::V1);
    with_transaction(|| {
      schedule();
      TransactionOutcome::Rollback(Ok::<_, DispatchError>(()))
    })
    .unwrap();
    assert_eq!(sp_io::storage::root(StateVersion::V1), before);
    assert!(Paras::split_available());
    assert!(Paras::is_valid_para(para));
    schedule();
    let denied = |nonce| {
      let balance = Balances::free_balance(&payer);
      let reason = "split inactive";
      assert_eq!(
        send_fixed(&pair, &payer, nonce),
        Err(DispatchError::Other(reason))
      );
      assert_eq!(
        Balances::free_balance(&payer),
        balance - transaction_fee(&payer)
      );
      assert_eq!(System::account_nonce(&payer), nonce + 1);
      assert_eq!(Balances::free_balance(&sovereign), 0);
      assert_eq!(Dmp::split_use(), None);
    };
    denied(0);
    // Supply the session index directly, then run the ordinary buffered
    // Initializer session handler and finalization, not a full relay block.
    let advance = |session: u32| {
      let at = 2 + session;
      System::set_block_number(at);
      Initializer::on_initialize(at);
      sp_io::storage::set(
        &frame_support::storage::storage_prefix(b"Session", b"CurrentIndex"),
        &session.encode(),
      );
      assert_eq!(Session::current_index(), session);
      <Initializer as OneSessionHandler<AccountId>>::on_new_session(
        true,
        std::iter::empty(),
        std::iter::empty(),
      );
      assert_eq!(shared::CurrentSessionIndex::<Runtime>::get(), session - 1);

      if session <= target {
        assert!(Paras::is_offboarding(para));
        assert_eq!(snapshot(), queue);
        assert_eq!(head(), link);
      } else {
        assert_eq!(
          Paras::lifecycle(para),
          Some(paras::ParaLifecycle::Onboarding)
        );
        assert!(!paras::Heads::<Runtime>::contains_key(para));
      }
      Initializer::on_finalize(at);
      assert_eq!(shared::CurrentSessionIndex::<Runtime>::get(), session);
      assert!(!Paras::split_available());
      assert_eq!(Dmp::split_use(), None);
      assert_eq!(Balances::free_balance(&sovereign), 0);
    };
    assert_eq!(target, 2);
    for session in 1..=target {
      advance(session);
    }
    assert_eq!(Paras::lifecycle(para), None);
    assert!(Paras::can_schedule_para_initialize(&para));
    assert!(!paras::Heads::<Runtime>::contains_key(para));
    assert!(!paras::CurrentCodeHash::<Runtime>::contains_key(para));
    assert!(snapshot().is_empty());
    assert!(!dmp::DownwardMessageQueueMeta::<Runtime>::contains_key(
      para
    ));
    let key = polkadot_primitives::well_known_keys::dmq_mqc_head(para);
    assert!(sp_io::storage::get(&key).is_none());

    // Re-enter through scheduled onboarding, never by rebuilding genesis.
    let args = fixture_args(HEAD, CODE);
    let code_hash = args.validation_code.hash();
    assert_eq!(
      paras::CodeByHash::<Runtime>::get(code_hash),
      Some(args.validation_code.clone())
    );
    let ready = ParasShared::scheduled_session();
    assert_eq!(ready, 4);
    assert_ok!(ParasSudoWrapper::sudo_schedule_para_initialize(
      RuntimeOrigin::root(),
      para,
      args.clone()
    ));
    assert_eq!(paras::ActionsQueue::<Runtime>::get(ready), vec![para]);
    assert_eq!(
      paras::CurrentCodeHash::<Runtime>::get(para),
      Some(code_hash)
    );
    let preflight = || {
      Dmp::can_queue_downward_message(
        &configuration::ActiveConfig::<Runtime>::get(),
        &para,
        &queue[0].1,
      )
    };
    for session in target + 1..=ready {
      assert!(!Paras::is_valid_para(para));
      assert!(matches!(
        preflight(),
        Err(dmp::QueueDownwardMessageError::Unroutable)
      ));
      advance(session);
    }
    assert!(Paras::is_valid_para(para));
    assert_eq!(paras::Heads::<Runtime>::get(para), Some(args.genesis_head));
    assert_eq!(
      paras::CurrentCodeHash::<Runtime>::get(para),
      Some(code_hash)
    );
    assert_eq!(
      paras::CodeByHash::<Runtime>::get(code_hash),
      Some(args.validation_code)
    );
    assert_ok!(preflight());
    System::initialize(
      &7,
      &polkadot_primitives::Hash::from_low_u64_be(6),
      &Default::default(),
    );
    denied(1);
    assert!(snapshot().is_empty() && sp_io::storage::get(&key).is_none());
    let notice = VersionedXcm::from(Xcm::<()>(vec![SetTopic([7; 32])]));
    assert_ok!(ParasSudoWrapper::sudo_queue_downward_xcm(
      RuntimeOrigin::root(),
      para,
      Box::new(notice.clone())
    ));
    assert_eq!(snapshot(), vec![(7, notice.encode())]);
    use sp_runtime::traits::{BlakeTwo256, Hash as _};
    assert_eq!(
      head(),
      BlakeTwo256::hash_of(&(
        polkadot_primitives::Hash::default(),
        7u32,
        BlakeTwo256::hash_of(&notice.encode())
      ))
    );
    assert_ne!(head(), link);
    assert!(!Paras::split_available());
    assert_eq!(Dmp::split_use(), None);
    assert_eq!(Balances::free_balance(&sovereign), 0);
  });
}

#[test]
fn validation_code_change_closes_only_unused_permission() {
  use frame_support::{
    storage::{TransactionOutcome, with_transaction},
    traits::Hooks,
  };
  use polkadot_primitives::ValidationCode;
  use rococo_runtime::{Dmp, Initializer, Paras};
  use sp_runtime::{DispatchError, StateVersion};

  #[derive(Clone, Copy)]
  enum Change {
    Immediate,
    Authorized,
    Scheduled,
  }
  let para = Id::from(DEST);
  let old = ValidationCode(CODE.to_vec());
  let new = ValidationCode(b"replacement-code".to_vec());
  for change in [Change::Immediate, Change::Authorized, Change::Scheduled] {
    for spent in [false, true] {
      sp_io::TestExternalities::default().execute_with(|| {
        let (pair, payer, sovereign) = funded_sender_with(|| install_fixture(HEAD, CODE));
        let current = || paras::CurrentCodeHash::<Runtime>::get(para).unwrap();
        let future = || paras::FutureCodeHash::<Runtime>::get(para);
        let send = |nonce| send_fixed(&pair, &payer, nonce);
        // Direct origins and isolated hooks, not full relay blocks or PVF approval.
        // Record a synthetic parent hash for the ordinary mortal signed payload.
        let start = |at: u32| {
          System::initialize(
            &at,
            &polkadot_primitives::Hash::from_low_u64_be(u64::from(at - 1)),
            &Default::default(),
          );
        };
        match change {
          Change::Immediate => {
            assert_ok!(Paras::force_set_current_code(
              RuntimeOrigin::root(),
              para,
              old.clone()
            ));
            start(3);
          }
          Change::Authorized => {
            assert_ok!(Paras::authorize_force_set_current_code_hash(
              RuntimeOrigin::root(),
              para,
              new.hash(),
              10
            ));
            assert!(
              Paras::apply_authorized_force_set_current_code(
                RuntimeOrigin::none(),
                para,
                old.clone()
              )
              .is_err()
            );
          }
          Change::Scheduled => {
            configuration::ActiveConfig::<Runtime>::mutate(|cfg| {
              cfg.max_code_size = 1024;
              cfg.validation_upgrade_delay = 2;
              cfg.minimum_validation_upgrade_delay = 1;
            });
            assert_ok!(Paras::add_trusted_validation_code(
              RuntimeOrigin::root(),
              new.clone()
            ));
            assert_ok!(Paras::force_schedule_code_upgrade(
              RuntimeOrigin::root(),
              para,
              new.clone(),
              2
            ));
            assert_eq!(future(), Some(new.hash()));
            start(3);
            Initializer::on_initialize(3);
            assert_eq!(future(), Some(new.hash()));
          }
        }
        assert_eq!(current(), old.hash());
        assert!(Paras::split_available());
        if spent {
          assert_eq!(send(0), Ok(()));
          assert_eq!(Balances::free_balance(&sovereign), FEE + PRINCIPAL);
        }
        let key = polkadot_primitives::well_known_keys::dmq_mqc_head(para);
        let mqc = sp_io::storage::get(&key);
        assert_eq!(mqc.is_some(), spent);
        let evidence = spent.then(|| Some(head()));
        assert_eq!(Dmp::split_use(), evidence);
        let queue = snapshot();
        let replace = || {
          match change {
            Change::Immediate => {
              assert_ok!(Paras::force_set_current_code(
                RuntimeOrigin::root(),
                para,
                new.clone()
              ));
            }
            Change::Authorized => {
              assert_ok!(Paras::apply_authorized_force_set_current_code(
                RuntimeOrigin::none(),
                para,
                new.clone()
              ));
            }
            Change::Scheduled => {
              Initializer::on_finalize(3);
              start(4);
              Initializer::on_initialize(4);
            }
          }
          assert_eq!(current(), new.hash());
          assert_eq!(future(), None);
          assert!(!Paras::split_available());
          assert_eq!(Dmp::split_use(), evidence);
        };
        let before = sp_io::storage::root(StateVersion::V1);
        with_transaction(|| {
          replace();
          TransactionOutcome::Rollback(Ok::<_, DispatchError>(()))
        })
        .unwrap();
        assert_eq!(sp_io::storage::root(StateVersion::V1), before);
        assert_eq!(current(), old.hash());
        assert_eq!(Paras::split_available(), !spent);
        replace();
        let balance = Balances::free_balance(&payer);
        let reason = if spent {
          "split spent"
        } else {
          "split inactive"
        };
        assert_eq!(send(u32::from(spent)), Err(DispatchError::Other(reason)));
        assert_eq!(
          Balances::free_balance(&payer),
          balance - transaction_fee(&payer)
        );
        assert_eq!(System::account_nonce(&payer), u32::from(spent) + 1);
        System::set_block_number(System::block_number() + 1);
        assert_ok!(Paras::force_set_current_code(
          RuntimeOrigin::root(),
          para,
          old.clone()
        ));
        assert_eq!(current(), old.hash());
        assert!(!Paras::split_available());
        assert_eq!(snapshot(), queue);
        assert_eq!(sp_io::storage::get(&key), mqc);
        assert_eq!(Dmp::split_use(), evidence);
        assert_eq!(
          Balances::free_balance(&sovereign),
          if spent { FEE + PRINCIPAL } else { 0 }
        );
      });
    }
  }
}

#[test]
fn one_grant_at_two_free_slots() {
  use frame_support::storage::{TransactionOutcome, with_transaction};
  use polkadot_runtime_parachains::FeeTracker;
  use rococo_runtime::Dmp;
  use sp_runtime::{
    DispatchError,
    traits::{BlakeTwo256, Hash as _},
  };

  sp_io::TestExternalities::default().execute_with(|| {
    let (pair, alice, sovereign) = funded_sender_with(|| install_fixture(HEAD, CODE));
    let para = Id::from(DEST);
    let treasury = rococo_runtime::xcm_config::TreasuryAccount::get();
    fill_queue(31);
    let prefix = snapshot();
    assert_eq!(prefix.len(), 31);
    let previous = head();
    let factor = Dmp::get_fee_factor(para);
    let backing = Balances::free_balance(&sovereign);
    let revenue = Balances::free_balance(&treasury);
    let tx = |nonce| {
      signed_extrinsic(
        RuntimeCall::Dmp(dmp::Call::fixed_split {
          max_delivery: BUFFER,
        }),
        &pair,
        alice.clone(),
        nonce,
      )
    };
    let apply = |xt, nonce, expected| {
      let sender = Balances::free_balance(&alice);
      let issuance = Balances::total_issuance();
      System::reset_events();
      assert_eq!(
        Executive::apply_extrinsic(xt).expect("valid signed payment"),
        expected
      );
      let paid = transaction_fee(&alice);
      assert_eq!(System::account_nonce(&alice), nonce);
      assert_eq!(Balances::total_issuance(), issuance - paid);
      assert!(System::read_events_for_pallet::<pallet_xcm::Event<Runtime>>().is_empty());
      sender - Balances::free_balance(&alice) - paid
    };

    // Synthetic physical fault: keep all 31 messages and the MQC, but exhaust
    // the SDK page index. Only push_back_inbound_v1 checks first_free + 1.
    let relocate = |start: u64| {
      let mut meta = dmp::DownwardMessageQueueMeta::<Runtime>::get(para).unwrap();
      assert_eq!(meta.first_free - meta.first_full, 31);
      for i in 0..31 {
        let page =
          dmp::DownwardMessageQueuePages::<Runtime>::take(para, meta.first_full + i).unwrap();
        dmp::DownwardMessageQueuePages::<Runtime>::insert(para, start + i, page);
      }
      meta.first_full = start;
      meta.first_free = start + 31;
      dmp::DownwardMessageQueueMeta::<Runtime>::insert(para, meta);
      assert_eq!(snapshot(), prefix);
      assert_eq!(head(), previous);
    };
    relocate(u64::MAX - 31);
    assert_eq!(
      apply(tx(0), 1, Err(DispatchError::Other("split append"))),
      0
    );
    assert_eq!(Dmp::split_use(), None);
    assert!(rococo_runtime::Paras::split_available());
    assert_eq!(snapshot(), prefix);
    assert_eq!(head(), previous);
    assert_eq!(Dmp::get_fee_factor(para), factor);
    assert_eq!(Balances::free_balance(&sovereign), backing);
    assert_eq!(Balances::free_balance(&treasury), revenue);
    relocate(0);

    // Learn the exact signed bytes, then compare Root at the very same position.
    let retry = tx(1);
    let root = sp_io::storage::root(sp_runtime::StateVersion::V1);
    let body = with_transaction(|| {
      assert!(apply(retry.clone(), 2, Ok(())) > FEE + PRINCIPAL);
      assert_eq!(Dmp::split_use(), Some(Some(head())));
      TransactionOutcome::Rollback(Ok::<_, DispatchError>(snapshot().pop().unwrap().1))
    })
    .unwrap();
    assert_eq!(sp_io::storage::root(sp_runtime::StateVersion::V1), root);
    assert_eq!(System::block_number(), 2);
    let mut expected_body = RELAY_SPLIT_PAYLOAD.to_vec();
    let topic_start = expected_body.len() - 32;
    expected_body[topic_start..].copy_from_slice(&ROUTER_SPLIT_TOPIC);
    assert_eq!(body, expected_body);
    let wire = VersionedXcm::<()>::decode_all(&mut &body[..]).unwrap();
    assert!(
      ParasSudoWrapper::sudo_queue_downward_xcm(RuntimeOrigin::root(), para, Box::new(wire))
        .is_err()
    );
    assert_eq!(sp_io::storage::root(sp_runtime::StateVersion::V1), root);
    assert_eq!(Dmp::split_use(), None);

    let debit = apply(retry, 2, Ok(()));
    let delivery = Balances::free_balance(&treasury) - revenue;
    assert!(delivery > 0 && delivery <= BUFFER);
    assert_eq!(debit, FEE + PRINCIPAL + delivery);
    let link = BlakeTwo256::hash_of(&(
      previous,
      System::block_number(),
      BlakeTwo256::hash_of(&body),
    ));
    let mut expected = prefix;
    expected.push((System::block_number(), body.clone()));
    assert_eq!(snapshot(), expected);
    assert_eq!(head(), link);
    assert_eq!(Dmp::split_use(), Some(Some(link)));
    let key = frame_support::storage::storage_prefix(b"Dmp", b"SplitUse");
    assert_eq!(
      sp_io::storage::get(&key).unwrap().as_ref(),
      Some(link).encode().as_slice()
    );
    let funded_factor = Dmp::get_fee_factor(para);
    // Capacity and payment still suffice; only the grant is exhausted.
    assert_ok!(Dmp::can_queue_downward_message(
      &configuration::ActiveConfig::<Runtime>::get(),
      &para,
      &body
    ));
    let competitor = tx(2);
    let upfront = rococo_runtime::TransactionPayment::query_info(
      competitor.clone(),
      competitor.encoded_size() as u32,
    )
    .partial_fee;
    assert!(
      Balances::free_balance(&alice)
        >= upfront + FEE + PRINCIPAL + BUFFER + rococo_runtime::ExistentialDeposit::get()
    );
    assert_eq!(
      apply(competitor, 3, Err(DispatchError::Other("split spent"))),
      0
    );
    assert_eq!(snapshot(), expected);
    assert_eq!(head(), link);
    assert_eq!(Dmp::get_fee_factor(para), funded_factor);
    assert_eq!(
      Balances::free_balance(&sovereign),
      backing + FEE + PRINCIPAL
    );
    assert_eq!(Balances::free_balance(&treasury), revenue + delivery);
    fill_queue(1);
    let suffix = VersionedXcm::from(Xcm::<()>(vec![SetTopic([0; 32])])).encode();
    expected.push((System::block_number(), suffix.clone()));
    assert_eq!(snapshot(), expected);
    assert_eq!(
      head(),
      BlakeTwo256::hash_of(&(link, System::block_number(), BlakeTwo256::hash_of(&suffix)))
    );
    assert_eq!(Dmp::split_use(), Some(Some(link)));
  });
}
