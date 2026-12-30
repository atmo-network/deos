//! Native entry-path checks for the patched relay Runtime, not a mock DMP receiver.
use codec::{DecodeAll, Encode};
use frame_support::{assert_ok, traits::BuildGenesisConfig};
use polkadot_primitives::{well_known_keys, Hash, HeadData, HrmpChannelId, Id, ValidationCode};
use polkadot_runtime_parachains::{configuration, dmp, origin, paras};
use rococo_runtime::{
  xcm_config::XcmRouter, Dmp, Hrmp, ParasSudoWrapper, Runtime, RuntimeOrigin, System, XcmPallet,
};
use sp_runtime::{
  traits::{BlakeTwo256, Hash as _},
  StateVersion,
};
use xcm::{latest::prelude::*, VersionedXcm};

const DEST: u32 = 2000;
const PEER: u32 = 1000;
const MAX: usize = 105_467;
const DEPTH: usize = 33;
type Queue = dmp::inbound_downward_queue::InboundDownwardQueue<Runtime>;

fn run(test: impl FnOnce()) {
  run_with_known_versions(&[DEST, PEER], test);
}

fn run_with_known_versions(known: &[u32], test: impl FnOnce()) {
  sp_io::TestExternalities::default().execute_with(|| {
    prepare_relay(&[DEST, PEER], known);
    test();
  });
}

fn prepare_relay(ids: &[u32], known: &[u32]) {
  System::set_block_number(1);
  let mut cfg = configuration::ActiveConfig::<Runtime>::get();
  // Looser host cap: the positive and negative endpoints must use the profile check.
  cfg.max_downward_message_size = 1 << 20;
  cfg.hrmp_max_parachain_inbound_channels = 4;
  cfg.hrmp_max_parachain_outbound_channels = 4;
  cfg.hrmp_channel_max_capacity = 8;
  cfg.hrmp_channel_max_message_size = 65536;
  cfg.hrmp_channel_max_total_size = 8192;
  configuration::ActiveConfig::<Runtime>::put(cfg);
  paras::GenesisConfig::<Runtime> {
    paras: ids
      .iter()
      .copied()
      .map(|n| {
        (
          n.into(),
          paras::ParaGenesisArgs {
            genesis_head: HeadData(vec![1]),
            validation_code: ValidationCode(vec![1]),
            para_kind: paras::ParaKind::Parathread,
          },
        )
      })
      .collect(),
    ..Default::default()
  }
  .build();
  for &n in known {
    assert_ok!(XcmPallet::force_xcm_version(
      RuntimeOrigin::root(),
      Box::new(Location::new(0, [Parachain(n)])),
      xcm::latest::VERSION
    ));
  }
  assert_eq!(snapshot(), (vec![], Hash::default()));
}

type QueueSnapshot = (Vec<(u32, Vec<u8>)>, Hash);

fn snapshot() -> QueueSnapshot {
  destination_snapshot(DEST)
}
fn destination_snapshot(id: u32) -> QueueSnapshot {
  let dest = Id::from(id);
  let msgs: Vec<_> = Dmp::dmq_contents_do_not_call_in_consensus(dest)
    .into_iter()
    .map(|m| (m.sent_at, m.msg))
    .collect();
  assert_eq!(Queue::len(dest).unwrap_or_default(), msgs.len() as u64);
  let head = sp_io::storage::get(&well_known_keys::dmq_mqc_head(dest))
    .map(|v| Hash::decode_all(&mut &v[..]).unwrap())
    .unwrap_or_default();
  (msgs, head)
}
fn raw(body: Vec<u8>) -> bool {
  Dmp::queue_downward_message(
    &configuration::ActiveConfig::<Runtime>::get(),
    DEST.into(),
    body,
  )
  .is_ok()
}
fn exact_body(size: usize) -> Xcm<()> {
  let make = |n| {
    Xcm(vec![
      ExpectPallet {
        index: 0,
        name: vec![b'x'; n],
        module_name: vec![],
        crate_major: 0,
        min_crate_minor: 0,
      },
      SetTopic([42; 32]),
    ])
  };
  let n = size - 128;
  let overhead = VersionedXcm::from(make(n)).encoded_size() - n;
  let body = make(size - overhead);
  let encoded = VersionedXcm::from(body.clone());
  assert_eq!(encoded.encoded_size(), size);
  assert!(encoded.check_is_decodable().is_ok());
  body
}
fn assert_append(expected: &[u8], send: impl FnOnce() -> bool) {
  let (mut contents, head) = snapshot();
  assert!(send());
  let updated = BlakeTwo256::hash_of(&(
    head,
    System::block_number(),
    BlakeTwo256::hash_of(&expected),
  ));
  contents.push((System::block_number(), expected.to_vec()));
  assert_eq!(snapshot(), (contents, updated));
}
fn assert_refusal(send: impl FnOnce() -> bool) {
  let before = snapshot();
  let root = sp_io::storage::root(StateVersion::V1);
  assert!(!send());
  assert_eq!(snapshot(), before);
  assert_eq!(sp_io::storage::root(StateVersion::V1), root);
}
fn fill_to(n: usize) {
  for i in snapshot().0.len()..n {
    let body = VersionedXcm::from(Xcm::<()>(vec![SetTopic([i as u8; 32])])).encode();
    assert_append(&body, || raw(body.clone()));
  }
}
fn free_one() {
  let (mut before, head) = snapshot();
  before.remove(0);
  Queue::drop_front_n(DEST.into(), 1).expect("ordinary paged queue");
  assert_eq!(snapshot(), (before, head));
  System::set_block_number(System::block_number() + 1);
}
#[derive(Clone, Copy)]
enum Path {
  Direct,
  Sudo,
  Router,
}
impl Path {
  fn send(self, body: Xcm<()>) -> bool {
    match self {
      Self::Direct => raw(VersionedXcm::from(body).encode()),
      Self::Sudo => ParasSudoWrapper::sudo_queue_downward_xcm(
        RuntimeOrigin::root(),
        DEST.into(),
        Box::new(VersionedXcm::from(body)),
      )
      .is_ok(),
      Self::Router => XcmRouter::validate(
        &mut Some(Location::new(0, [Parachain(DEST)])),
        &mut Some(body),
      )
      .and_then(|(ticket, _)| XcmRouter::deliver(ticket))
      .is_ok(),
    }
  }
}
#[test]
fn full_width_and_last_slot_are_inclusive_on_each_payload_path() {
  for path in [Path::Direct, Path::Sudo, Path::Router] {
    run(|| {
      let too_large = exact_body(MAX + 1);
      for _ in 0..2 {
        assert_refusal(|| path.send(too_large.clone()));
      }
      let exact = exact_body(MAX);
      let bytes = VersionedXcm::from(exact.clone()).encode();
      assert_append(&bytes, || path.send(exact.clone()));
      fill_to(DEPTH - 1);
      // Both caps bind on the same invocation, and the 34th equal body stays unacknowledged.
      assert_append(&bytes, || path.send(exact.clone()));
      assert_refusal(|| path.send(exact.clone()));
      free_one();
      assert_append(&bytes, || path.send(exact));
    });
  }
}
// This runtime API checks commitments at the current relay parent; it does not enact them.
#[test]
fn candidate_processed_count_tracks_the_destination_without_pruning() {
  run(|| {
    for pending in [0, 1, DEPTH - 1, DEPTH] {
      fill_to(pending);
      let before = snapshot();
      let root = sp_io::storage::root(StateVersion::V1);
      let check = |para: u32, count: u32, expected: bool| {
        let outputs = polkadot_primitives::CandidateCommitments {
          processed_downward_messages: count,
          hrmp_watermark: System::block_number(),
          ..Default::default()
        };
        let reply = rococo_runtime::api::dispatch(
          "ParachainHost_check_validation_outputs",
          &(Id::from(para), outputs).encode(),
        )
        .expect("pinned Rococo ParachainHost API");
        assert_eq!(
          bool::decode_all(&mut &reply[..]).unwrap(),
          expected,
          "para={para}, controlled depth={pending}, processed={count}"
        );
        assert_eq!(sp_io::storage::root(StateVersion::V1), root);
      };
      // All of this fixture's queued messages are at or before the relay parent.
      for count in 0..=DEPTH as u32 + 1 {
        let eligible = if pending == 0 {
          count == 0
        } else {
          (1..=pending as u32).contains(&count)
        };
        check(DEST, count, eligible);
      }
      check(DEST, u32::MAX, false);
      check(PEER, 0, true);
      check(PEER, 1, false);
      assert_eq!(snapshot(), before);
    }
  });
}

// Use the same relay inherent for backing and availability; never install a pending row.
#[test]
fn availability_inherent_prunes_only_the_included_prefix() {
  use frame_support::traits::Hooks;
  use polkadot_primitives::{
    AvailabilityBitfield, BackedCandidate, CandidateCommitments, CandidateDescriptorV2,
    CommittedCandidateReceiptV2, CompactStatement, CoreIndex, InherentData, OccupiedCoreAssumption,
    PersistedValidationData, SigningContext, UncheckedSignedAvailabilityBitfield, ValidatorIndex,
    ValidatorPair, ValidityAttestation,
  };
  use polkadot_runtime_parachains::{
    hrmp::{HrmpChannelDigests, HrmpWatermarks},
    inclusion,
    paras::AssignCoretime,
    scheduler, shared,
  };
  use rococo_runtime::{Header, ParaInherent};
  use sp_runtime::{app_crypto::Pair, traits::Header as _};

  run(|| {
    let para = Id::from(DEST);
    // Match Rococo's preset window rather than timing out the backed candidate in one block.
    configuration::ActiveConfig::<Runtime>::mutate(|cfg| {
      cfg.max_head_data_size = 32 * 1024;
      cfg.scheduler_params.group_rotation_frequency = 20;
      cfg.scheduler_params.paras_availability_period = 4;
    });
    let validators = [1u8, 2, 3, 4].map(|s| ValidatorPair::from_seed(&[s; 32]));
    shared::ActiveValidatorKeys::<Runtime>::put(validators.each_ref().map(|k| k.public()).to_vec());
    scheduler::ValidatorGroups::<Runtime>::put(vec![
      vec![ValidatorIndex(0), ValidatorIndex(1)],
      vec![ValidatorIndex(2), ValidatorIndex(3)],
    ]);
    assert_ok!(rococo_runtime::ParaScheduler::assign_coretime(para));
    fill_to(DEPTH - 1);
    let new_head = HeadData(vec![9, 8, 7]);
    // The historical 2609/2611 profiles retain their original positive control.
    let check_hrmp = rococo_runtime::VERSION.spec_version == 1_027_001;
    let check_outputs = |hrmp_watermark, accepted: bool| {
      let outputs = CandidateCommitments {
        processed_downward_messages: 2,
        hrmp_watermark,
        head_data: new_head.clone(),
        ..Default::default()
      };
      let root = sp_io::storage::root(StateVersion::V1);
      let reply = rococo_runtime::api::dispatch(
        "ParachainHost_check_validation_outputs",
        &(para, &outputs).encode(),
      )
      .unwrap(); // deos-bypass: panic-owner: relay fixture requires the validation API
      assert_eq!(
        bool::decode_all(&mut &reply[..]).unwrap(), // deos-bypass: panic-owner: exact API reply
        accepted,
        "relay parent {}, HRMP watermark {hrmp_watermark}",
        System::block_number()
      );
      assert_eq!(sp_io::storage::root(StateVersion::V1), root);
      outputs
    };
    if check_hrmp {
      assert_eq!(System::block_number(), 1);
      assert_eq!(HrmpWatermarks::<Runtime>::get(para), None);
      assert!(HrmpChannelDigests::<Runtime>::get(para).is_empty());
      check_outputs(0, false);
    }
    let outputs = check_outputs(1, true);
    let data = rococo_runtime::api::dispatch(
      "ParachainHost_persisted_validation_data",
      &(para, OccupiedCoreAssumption::Free).encode(),
    )
    .unwrap();
    let pvd = Option::<PersistedValidationData<Hash, u32>>::decode_all(&mut &data[..])
      .unwrap()
      .expect("registered para on a free core");
    let parent = Header::new(
      pvd.relay_parent_number,
      Default::default(),
      pvd.relay_parent_storage_root,
      System::parent_hash(),
      Default::default(),
    );
    let context = SigningContext {
      parent_hash: parent.hash(),
      session_index: 0,
    };
    let receipt = CommittedCandidateReceiptV2 {
      descriptor: CandidateDescriptorV2::new(
        para,
        parent.hash(),
        CoreIndex(0),
        0,
        pvd.hash(),
        Hash::default(),
        Hash::default(),
        new_head.hash(),
        paras::CurrentCodeHash::<Runtime>::get(para).unwrap(),
      ),
      commitments: outputs,
    };
    let pending = || {
      let bytes = rococo_runtime::api::dispatch(
        "ParachainHost_candidates_pending_availability",
        &para.encode(),
      )
      .unwrap();
      Vec::<CommittedCandidateReceiptV2<Hash>>::decode_all(&mut &bytes[..]).unwrap()
    };
    let submission = |second_key: &ValidatorPair| {
      let hash = receipt.hash();
      let votes = vec![
        ValidityAttestation::Implicit(
          validators[0].sign(&CompactStatement::Seconded(hash).signing_payload(&context)),
        ),
        ValidityAttestation::Explicit(
          second_key.sign(&CompactStatement::Valid(hash).signing_payload(&context)),
        ),
      ];
      InherentData {
        parent_header: parent.clone(),
        bitfields: vec![],
        disputes: vec![],
        backed_candidates: vec![BackedCandidate::new(
          receipt.clone(),
          votes,
          [true, true].into_iter().collect(),
          CoreIndex(0),
        )],
      }
    };
    System::initialize(&2, &parent.hash(), &Default::default());
    let before_backing = snapshot();
    assert!(pending().is_empty());
    // Correct payload and group-local indices, but the second signature belongs to another group.
    frame_support::assert_noop!(
      ParaInherent::enter(RuntimeOrigin::none(), submission(&validators[2])),
      inclusion::Error::<Runtime>::InvalidBacking
    );
    assert!(pending().is_empty());
    assert_ok!(ParaInherent::enter(
      RuntimeOrigin::none(),
      submission(&validators[1])
    ));
    ParaInherent::on_finalize(2);
    assert_eq!(pending(), vec![receipt.clone()]);
    assert_eq!(
      snapshot(),
      before_backing,
      "backing must not acknowledge DMP"
    );
    fill_to(DEPTH); // The new arrival is not part of the accepted prefix.
    let (bodies, mqc) = snapshot();
    let enter = |voters: &[u32]| {
      let at = System::block_number();
      let parent = Header::new(
        at,
        Default::default(),
        Default::default(),
        System::parent_hash(),
        Default::default(),
      );
      let context = SigningContext {
        parent_hash: parent.hash(),
        session_index: 0,
      };
      System::initialize(&(at + 1), &context.parent_hash, &Default::default());
      let bitfields = voters
        .iter()
        .map(|&i| {
          let field = AvailabilityBitfield([true, false].into_iter().collect());
          let sig = validators[i as usize].sign(&(&field, &context).encode());
          UncheckedSignedAvailabilityBitfield::new(field, ValidatorIndex(i), sig)
        })
        .collect();
      assert_ok!(ParaInherent::enter(
        RuntimeOrigin::none(),
        InherentData {
          bitfields,
          backed_candidates: vec![],
          disputes: vec![],
          parent_header: parent,
        }
      ));
      ParaInherent::on_finalize(at + 1);
    };
    enter(&[0, 1]); // Two of four does not reach the supermajority.
    assert_eq!(snapshot(), (bodies.clone(), mqc));
    assert_eq!(pending(), vec![receipt]);
    assert_eq!(paras::Heads::<Runtime>::get(para), Some(HeadData(vec![1])));
    if check_hrmp {
      // The pending receipt proposes 1 but has not established it yet.
      assert_eq!(System::block_number(), 3);
      assert_eq!(HrmpWatermarks::<Runtime>::get(para), None);
      assert!(HrmpChannelDigests::<Runtime>::get(para).is_empty());
      check_outputs(1, false);
      check_outputs(3, true);
    }

    enter(&[2]); // Third distinct vote: ordinary inclusion enacts exactly this receipt.
    assert!(pending().is_empty());
    assert_eq!(paras::Heads::<Runtime>::get(para), Some(new_head.clone()));
    if check_hrmp {
      assert_eq!(HrmpWatermarks::<Runtime>::get(para), Some(1));
    }
    let expected = (bodies[2..].to_vec(), mqc);
    assert_eq!(snapshot(), expected);
    enter(&[]);
    if check_hrmp {
      // Only the included watermark can be retained below the current parent
      // with no HRMP digest. Both DMP messages fit the remaining queue.
      assert_eq!(System::block_number(), 5);
      assert_eq!(HrmpWatermarks::<Runtime>::get(para), Some(1));
      assert!(HrmpChannelDigests::<Runtime>::get(para).is_empty());
      check_outputs(1, true);
      check_outputs(0, false);
      check_outputs(2, false);
      check_outputs(5, true);
    }
    assert_eq!(
      snapshot(),
      expected,
      "no second prune without another inclusion"
    );
    fill_to(DEPTH);
    assert_refusal(|| raw(vec![1]));
  });
}

#[test]
fn router_ticket_rechecks_depth_at_delivery() {
  run(|| {
    fill_to(DEPTH - 1);
    let msg = Xcm(vec![SetTopic([93; 32])]);
    let bytes = VersionedXcm::from(msg.clone()).encode();
    let (ticket, _) = XcmRouter::validate(
      &mut Some(Location::new(0, [Parachain(DEST)])),
      &mut Some(msg.clone()),
    )
    .unwrap();
    fill_to(DEPTH);
    assert_refusal(|| XcmRouter::deliver(ticket).is_ok());
    free_one();
    assert_append(&bytes, || Path::Router.send(msg));
  });
}

#[derive(Clone, Copy)]
enum Notification {
  Open,
  Accept,
  Close,
}
impl Notification {
  fn prepare(self) {
    if !matches!(self, Self::Open) {
      assert_ok!(Hrmp::init_open_channel(DEST.into(), PEER.into(), 8, 65536));
    }
    if matches!(self, Self::Close) {
      assert_ok!(Hrmp::accept_open_channel(PEER.into(), DEST.into()));
      assert_ok!(Hrmp::force_process_hrmp_open(RuntimeOrigin::root(), 1));
    }
  }
  fn send(self) -> bool {
    let peer = RuntimeOrigin::from(origin::Origin::Parachain(PEER.into()));
    match self {
      Self::Open => Hrmp::hrmp_init_open_channel(peer, DEST.into(), 8, 65536),
      Self::Accept => Hrmp::hrmp_accept_open_channel(peer, DEST.into()),
      Self::Close => Hrmp::hrmp_close_channel(
        peer,
        HrmpChannelId {
          sender: DEST.into(),
          recipient: PEER.into(),
        },
      ),
    }
    .is_ok()
  }
  fn body(self) -> Vec<u8> {
    let instruction = match self {
      Self::Open => HrmpNewChannelOpenRequest {
        sender: PEER,
        max_capacity: 8,
        max_message_size: 65536,
      },
      Self::Accept => HrmpChannelAccepted { recipient: PEER },
      Self::Close => HrmpChannelClosing {
        initiator: PEER,
        sender: DEST,
        recipient: PEER,
      },
    };
    VersionedXcm::from(Xcm::<()>(vec![instruction])).encode()
  }
}
// This checks local subscription registration, not a version response from either child.
#[test]
fn version_discovery_hook_does_not_register_an_undelivered_subscription() {
  use frame_support::{traits::Hooks, Blake2_128Concat, Twox64Concat};
  use xcm::VersionedLocation;

  #[frame_support::storage_alias(verbatim)]
  type VersionNotifiers =
    StorageDoubleMap<XcmPallet, Twox64Concat, u32, Blake2_128Concat, VersionedLocation, u64>;
  #[frame_support::storage_alias(verbatim)]
  type QueryCounter = StorageValue<XcmPallet, u64, frame_support::pallet_prelude::ValueQuery>;

  run_with_known_versions(&[], || {
    let location = |id| Location::new(0, [Parachain(id)]);
    let notifier =
      |id| VersionNotifiers::get(xcm::latest::VERSION, VersionedLocation::from(location(id)));
    let discovery = || {
      let key = frame_support::storage::storage_prefix(b"XcmPallet", b"VersionDiscoveryQueue");
      sp_io::storage::get(&key)
        .map(|v| Vec::<(VersionedLocation, u32)>::decode_all(&mut &v[..]).unwrap())
        .unwrap_or_default()
    };
    let traffic = |id, tag| {
      let msg = Xcm(vec![SetTopic([tag; 32])]);
      send_xcm::<XcmRouter>(location(id), msg).unwrap();
    };
    let hook = || {
      XcmPallet::on_initialize(System::block_number());
    };
    let check_sent = |id, q, (mut old, head): QueueSnapshot| {
      let (queue, mqc) = destination_snapshot(id);
      let (at, bytes) = queue.last().unwrap();
      assert_eq!(*at, System::block_number());
      let wire = VersionedXcm::<()>::decode_all(&mut &bytes[..]).unwrap();
      let msg = Xcm::<()>::try_from(wire).unwrap();
      assert!(
        matches!(msg.0.as_slice(), [SubscribeVersion { query_id, max_response_weight }, SetTopic(_)]
        if *query_id == q && *max_response_weight == Weight::zero())
      );
      assert_eq!(
        mqc,
        BlakeTwo256::hash_of(&(head, at, BlakeTwo256::hash_of(bytes)))
      );
      old.push((*at, bytes.clone()));
      assert_eq!(queue, old);
      assert_eq!(notifier(id), Some(q));
      assert!(XcmPallet::query(&q).is_some());
    };
    assert_ok!(XcmPallet::force_default_xcm_version(
      RuntimeOrigin::root(),
      Some(xcm::latest::VERSION)
    ));
    fill_to(DEPTH - 2);
    traffic(DEST, 81);
    traffic(PEER, 82);
    traffic(DEST, 83);
    assert_eq!(
      discovery(),
      vec![(location(DEST).into(), 2), (location(PEER).into(), 1)]
    );
    assert_eq!(QueryCounter::get(), 0);

    // Highest-demand DEST is full. The same hook may still subscribe to the lower-ranked peer.
    let full = snapshot();
    let peer = destination_snapshot(PEER);
    System::set_block_number(2);
    hook();
    assert_eq!(snapshot(), full);
    assert_eq!(QueryCounter::get(), 2);
    assert!(XcmPallet::query(&0).is_none());
    assert_eq!(notifier(DEST), None);
    check_sent(PEER, 1, peer);
    assert!(discovery().is_empty());

    free_one();
    let room = snapshot();
    hook();
    assert_eq!(
      snapshot(),
      room,
      "slot release did not recreate discovery demand"
    );
    assert_eq!(QueryCounter::get(), 2);
    assert_eq!(notifier(DEST), None);

    traffic(DEST, 84);
    assert_eq!(discovery(), vec![(location(DEST).into(), 1)]);
    free_one();
    let room = snapshot();
    hook();
    check_sent(DEST, 2, room);
    assert_eq!(QueryCounter::get(), 3);
    assert!(discovery().is_empty());
  });
}

#[test]
fn request_processing_keeps_unconfirmed_requests_from_other_senders() {
  use frame_support::assert_noop;
  use polkadot_runtime_parachains::hrmp::{
    Error, HrmpChannels, HrmpOpenChannelRequestCount, HrmpOpenChannelRequests,
    HrmpOpenChannelRequestsList,
  };

  const OTHER: u32 = 2001;
  let ids = [DEST, PEER, OTHER];
  sp_io::TestExternalities::default().execute_with(|| {
    prepare_relay(&ids, &ids);
    configuration::ActiveConfig::<Runtime>::mutate(|cfg| {
      cfg.hrmp_max_parachain_inbound_channels = 1;
      cfg.hrmp_max_parachain_outbound_channels = 1;
    });
    let requests = [PEER, OTHER].map(|id| HrmpChannelId {
      sender: id.into(),
      recipient: DEST.into(),
    });
    for channel in &requests {
      assert_ok!(Hrmp::init_open_channel(
        channel.sender,
        channel.recipient,
        8,
        1024
      ));
      assert_eq!(
        HrmpOpenChannelRequestCount::<Runtime>::get(channel.sender),
        1
      );
    }
    assert_eq!(HrmpOpenChannelRequestsList::<Runtime>::get(), requests);
    assert_ok!(Hrmp::accept_open_channel(DEST.into(), PEER.into()));
    let pending = HrmpOpenChannelRequests::<Runtime>::get(&requests[1]).unwrap();
    assert!(!pending.confirmed);

    let histories = ids.map(destination_snapshot);
    assert_noop!(
      Hrmp::force_process_hrmp_open(RuntimeOrigin::root(), 1),
      Error::<Runtime>::WrongWitness
    );
    assert_ok!(Hrmp::force_process_hrmp_open(RuntimeOrigin::root(), 2));
    assert!(HrmpChannels::<Runtime>::contains_key(&requests[0]));
    assert!(!HrmpOpenChannelRequests::<Runtime>::contains_key(
      &requests[0]
    ));
    assert_eq!(
      HrmpOpenChannelRequestCount::<Runtime>::get(requests[0].sender),
      0
    );

    // Reuse the handler called by session rotation at the manager entrypoint,
    // where the count is checked explicitly. A scan is not an expiry policy.
    assert_ok!(Hrmp::force_process_hrmp_open(RuntimeOrigin::root(), 1));
    assert_eq!(
      HrmpOpenChannelRequestsList::<Runtime>::get(),
      vec![requests[1].clone()]
    );
    assert_eq!(
      HrmpOpenChannelRequests::<Runtime>::get(&requests[1])
        .unwrap()
        .encode(),
      pending.encode()
    );
    assert_eq!(
      HrmpOpenChannelRequestCount::<Runtime>::get(requests[1].sender),
      1
    );
    assert_noop!(
      Hrmp::hrmp_cancel_open_request(
        RuntimeOrigin::from(origin::Origin::Parachain(DEST.into())),
        requests[1].clone(),
        0,
      ),
      Error::<Runtime>::WrongWitness
    );
    assert_ok!(Hrmp::hrmp_cancel_open_request(
      RuntimeOrigin::from(origin::Origin::Parachain(DEST.into())),
      requests[1].clone(),
      1,
    ));
    assert!(HrmpOpenChannelRequestsList::<Runtime>::get().is_empty());
    assert_eq!(
      HrmpOpenChannelRequestCount::<Runtime>::get(requests[1].sender),
      0
    );
    assert_eq!(ids.map(destination_snapshot), histories);
  });
}

#[test]
fn original_request_list_is_recorded_on_open_even_when_not_queued() {
  use polkadot_primitives::AccountId;
  use polkadot_runtime_parachains::hrmp::{
    Error, HrmpOpenChannelRequests, HrmpOpenChannelRequestsList,
  };
  use rococo_runtime::Balances;
  use sp_runtime::traits::AccountIdConversion;

  const NON_SYSTEM_PEER: u32 = 2002;
  const BACKGROUND: usize = 63;
  const DEPOSIT: u128 = 700_000_000_000;
  let account = |id: Id| -> AccountId { id.into_account_truncating() };
  let key = HrmpOpenChannelRequestsList::<Runtime>::hashed_key();
  let aux: Vec<_> = (3_000..3_000 + BACKGROUND as u32 + 1).collect();
  let ids: Vec<_> = [DEST, NON_SYSTEM_PEER]
    .into_iter()
    .chain(aux.iter().copied())
    .collect();

  for accept in [false, true] {
    for full in [false, true] {
      let mut state =
        sp_io::TestExternalities::new_with_state_version(Default::default(), StateVersion::V1);
      let (prior, channel) = state.execute_with(|| {
        prepare_relay(&ids, &ids);
        configuration::ActiveConfig::<Runtime>::mutate(|cfg| {
          cfg.hrmp_sender_deposit = DEPOSIT;
          cfg.hrmp_recipient_deposit = DEPOSIT;
        });
        for &id in &ids {
          assert_ok!(Balances::force_set_balance(
            RuntimeOrigin::root(),
            account(id.into()).into(),
            10_000_000_000_000
          ));
        }
        let background = BACKGROUND - usize::from(accept);
        let mut prior = Vec::new();
        for pair in aux.windows(2).take(background) {
          let pair = HrmpChannelId {
            sender: pair[0].into(),
            recipient: pair[1].into(),
          };
          assert_ok!(Hrmp::init_open_channel(
            pair.sender,
            pair.recipient,
            8,
            1024
          ));
          prior.push(pair);
        }
        let mut channel = HrmpChannelId {
          sender: NON_SYSTEM_PEER.into(),
          recipient: DEST.into(),
        };
        if accept {
          std::mem::swap(&mut channel.sender, &mut channel.recipient);
          assert_ok!(Hrmp::init_open_channel(
            channel.sender,
            channel.recipient,
            8,
            1024
          ));
          prior.push(channel.clone());
        }
        assert_eq!(prior.len(), BACKGROUND);
        let encoded = prior.encode();
        assert_eq!(encoded.len(), 505);
        assert_eq!(&sp_io::storage::get(&key).unwrap()[..], encoded);
        fill_to(DEPTH - usize::from(!full));
        (prior, channel)
      });
      state.commit_all().unwrap();

      let encoded = prior.encode();
      let actor = account(NON_SYSTEM_PEER.into());
      let (root, reserved) = state.execute_with(|| {
        (
          sp_io::storage::root(StateVersion::V1),
          Balances::reserved_balance(&actor),
        )
      });
      // Nothing in the measured span explicitly reads the list or computes the new root.
      // A fresh raw proof over committed V1 state retains the original external value.
      let (result, proof) = state.execute_and_prove(|| {
        if accept {
          Hrmp::accept_open_channel(channel.recipient, channel.sender)
        } else {
          Hrmp::init_open_channel(channel.sender, channel.recipient, 8, 1024)
        }
      });
      assert_eq!(
        proof
          .iter_nodes()
          .filter(|node| node.as_slice() == encoded)
          .count(),
        usize::from(!accept),
        "original request-list value: accept={accept}, full={full}"
      );

      state.execute_with(|| {
        let mut expected = prior;
        if full {
          assert_eq!(result, Err(Error::<Runtime>::NotificationNotQueued.into()));
          assert_eq!(sp_io::storage::root(StateVersion::V1), root);
          assert_eq!(Balances::reserved_balance(&actor), reserved);
        } else {
          assert_ok!(result);
          if !accept {
            expected.push(channel.clone());
            assert_eq!(expected.encoded_size(), 514);
          }
          assert_eq!(Balances::reserved_balance(&actor), reserved + DEPOSIT);
        }
        assert_eq!(&sp_io::storage::get(&key).unwrap()[..], expected.encode());
        let request = HrmpOpenChannelRequests::<Runtime>::get(&channel);
        assert_eq!(request.is_some(), accept || !full);
        if let Some(request) = request {
          assert_eq!(request.confirmed, accept && !full);
        }
      });
    }
  }
}

// Unlike a dispatched call, these cross-pallet entrypoints have no outer dispatch rollback.
// With the destination version unknown, wrapping itself writes to XCM version discovery.
#[test]
fn direct_hrmp_helpers_rollback_unknown_version_discovery_and_retry() {
  use polkadot_runtime_parachains::hrmp::Error as HrmpError;
  use xcm::VersionedLocation;

  for op in [Notification::Open, Notification::Accept] {
    run_with_known_versions(&[PEER], || {
      op.prepare();
      let send = || match op {
        Notification::Open => Hrmp::init_open_channel(PEER.into(), DEST.into(), 8, 65536),
        Notification::Accept => Hrmp::accept_open_channel(PEER.into(), DEST.into()),
        Notification::Close => unreachable!(),
      };
      let discovery =
        frame_support::storage::storage_prefix(b"XcmPallet", b"VersionDiscoveryQueue");
      assert!(sp_io::storage::get(&discovery).is_none());
      fill_to(DEPTH);
      assert_refusal(|| {
        let result = send();
        assert_eq!(
          result,
          Err(HrmpError::<Runtime>::NotificationNotQueued.into())
        );
        result.is_ok()
      });
      assert!(sp_io::storage::get(&discovery).is_none());
      free_one();
      assert_append(&op.body(), || send().is_ok());
      let bytes = sp_io::storage::get(&discovery).expect("successful unknown-version wrap");
      assert_eq!(
        Vec::<(VersionedLocation, u32)>::decode_all(&mut &bytes[..]).unwrap(),
        vec![(Location::new(0, [Parachain(DEST)]).into(), 1)]
      );
      assert_refusal(|| send().is_ok());
    });
  }
}

// Compare each destination's complete queue and hash chain against the messages it should receive.
fn assert_notices(id: u32, (mut queue, mut head): QueueSnapshot, notes: &[Instruction<()>]) {
  for instruction in notes {
    let bytes = VersionedXcm::from(Xcm(vec![instruction.clone()])).encode();
    let at = System::block_number();
    head = BlakeTwo256::hash_of(&(head, at, BlakeTwo256::hash_of(&bytes)));
    queue.push((at, bytes));
  }
  assert_eq!(destination_snapshot(id), (queue, head));
}

// First notification goes to the peer; refusal of the second must roll back BOTH destinations.
#[test]
fn compound_notification_refusal_keeps_both_histories_retryable() {
  run(|| {
    let send = || {
      ParasSudoWrapper::sudo_establish_hrmp_channel(
        RuntimeOrigin::root(),
        DEST.into(),
        PEER.into(),
        8,
        65536,
      )
      .is_ok()
    };
    fill_to(DEPTH);
    let peer = destination_snapshot(PEER);
    assert_refusal(send);
    assert_eq!(destination_snapshot(PEER), peer);
    free_one();
    assert_append(&Notification::Accept.body(), send);
    assert_notices(
      PEER,
      peer,
      &[HrmpNewChannelOpenRequest {
        sender: DEST,
        max_capacity: 8,
        max_message_size: 65536,
      }],
    );
  });
}

#[test]
fn bidirectional_system_open_needs_two_slots_at_the_controlled_para() {
  use frame_support::{assert_noop, traits::Get};
  use polkadot_runtime_parachains::hrmp::{Config, Error, HrmpChannels};
  use xcm::VersionedLocation;

  run_with_known_versions(&[], || {
    let establish = || {
      Hrmp::establish_channel_with_system(
        RuntimeOrigin::from(origin::Origin::Parachain(DEST.into())),
        PEER.into(),
      )
    };
    let (max_message_size, max_capacity) =
      <Runtime as Config>::DefaultChannelSizeAndCapacityWithSystem::get();
    let discovery = frame_support::storage::storage_prefix(b"XcmPallet", b"VersionDiscoveryQueue");
    assert!(sp_io::storage::get(&discovery).is_none());
    fill_to(DEPTH - 1);
    let controlled = snapshot();
    let peer = destination_snapshot(PEER);
    // Open to PEER and accept to DEST fit; reverse open to DEST would be message 34.
    assert_noop!(establish(), Error::<Runtime>::NotificationNotQueued);
    assert_eq!(snapshot(), controlled);
    assert_eq!(destination_snapshot(PEER), peer);
    assert!(sp_io::storage::get(&discovery).is_none());

    free_one();
    let controlled = snapshot();
    assert_ok!(establish());
    assert_notices(
      DEST,
      controlled,
      &[
        HrmpChannelAccepted { recipient: PEER },
        HrmpNewChannelOpenRequest {
          sender: PEER,
          max_capacity,
          max_message_size,
        },
      ],
    );
    assert_notices(
      PEER,
      peer,
      &[
        HrmpNewChannelOpenRequest {
          sender: DEST,
          max_capacity,
          max_message_size,
        },
        HrmpChannelAccepted { recipient: DEST },
      ],
    );
    let bytes = sp_io::storage::get(&discovery).expect("committed version discovery");
    assert_eq!(
      Vec::<(VersionedLocation, u32)>::decode_all(&mut &bytes[..]).unwrap(),
      [PEER, DEST].map(|p| (Location::new(0, [Parachain(p)]).into(), 2))
    );
    assert_noop!(
      establish(),
      Error::<Runtime>::OpenHrmpChannelAlreadyRequested
    );
    assert_ok!(Hrmp::force_process_hrmp_open(RuntimeOrigin::root(), 2));
    for (from, to) in [(DEST, PEER), (PEER, DEST)] {
      let channel = HrmpChannels::<Runtime>::get(HrmpChannelId {
        sender: from.into(),
        recipient: to.into(),
      })
      .unwrap();
      assert_eq!(
        (channel.max_message_size, channel.max_capacity),
        (max_message_size, max_capacity)
      );
    }
  });
}

#[test]
fn forced_replacement_restores_the_original_request_on_notification_refusal() {
  use frame_support::assert_noop;
  use polkadot_primitives::AccountId;
  use polkadot_runtime_parachains::hrmp::{Error, HrmpChannels, HrmpOpenChannelRequests};
  use rococo_runtime::Balances;
  use sp_runtime::traits::AccountIdConversion;

  const SENDER_DEPOSIT: u128 = 700_000_000_000;
  const RECIPIENT_DEPOSIT: u128 = 900_000_000_000;
  let account = |id| -> AccountId { Id::from(id).into_account_truncating() };
  for (recipient, paid) in [(PEER, false), (2002u32, true)] {
    sp_io::TestExternalities::default().execute_with(|| {
      let ids = [DEST, recipient];
      prepare_relay(&ids, &ids);
      if paid {
        configuration::ActiveConfig::<Runtime>::mutate(|cfg| {
          cfg.hrmp_sender_deposit = SENDER_DEPOSIT;
          cfg.hrmp_recipient_deposit = RECIPIENT_DEPOSIT;
        });
        for id in ids {
          assert_ok!(Balances::force_set_balance(
            RuntimeOrigin::root(),
            account(id).into(),
            10_000_000_000_000,
          ));
        }
      }
      let id = HrmpChannelId {
        sender: DEST.into(),
        recipient: recipient.into(),
      };
      let reserves = || ids.map(|id| Balances::reserved_balance(account(id)));
      assert_ok!(Hrmp::init_open_channel(id.sender, id.recipient, 2, 64));
      let request = HrmpOpenChannelRequests::<Runtime>::get(&id)
        .unwrap()
        .encode();
      let before_reserves = if paid { [SENDER_DEPOSIT, 0] } else { [0, 0] };
      assert_eq!(reserves(), before_reserves);
      let force =
        || Hrmp::force_open_hrmp_channel(RuntimeOrigin::root(), id.sender, id.recipient, 8, 1024);

      fill_to(DEPTH);
      let controlled = snapshot();
      let peer = destination_snapshot(recipient);
      // The cancellation and new open notice precede the late refusal at DEST.
      assert_noop!(force(), Error::<Runtime>::NotificationNotQueued);
      assert_eq!(
        HrmpOpenChannelRequests::<Runtime>::get(&id)
          .unwrap()
          .encode(),
        request
      );
      assert_eq!(reserves(), before_reserves);
      assert_eq!(snapshot(), controlled);
      assert_eq!(destination_snapshot(recipient), peer);

      free_one();
      let controlled = snapshot();
      assert_ok!(force());
      assert_notices(DEST, controlled, &[HrmpChannelAccepted { recipient }]);
      assert_notices(
        recipient,
        peer,
        &[HrmpNewChannelOpenRequest {
          sender: DEST,
          max_capacity: 8,
          max_message_size: 1024,
        }],
      );
      let after_reserves = if paid {
        [SENDER_DEPOSIT, RECIPIENT_DEPOSIT]
      } else {
        [0, 0]
      };
      assert_eq!(reserves(), after_reserves);
      assert_ok!(Hrmp::force_process_hrmp_open(RuntimeOrigin::root(), 1));
      let channel = HrmpChannels::<Runtime>::get(&id).unwrap();
      assert_eq!((channel.max_message_size, channel.max_capacity), (1024, 8));
      assert_eq!(
        [channel.sender_deposit, channel.recipient_deposit],
        after_reserves
      );
      assert_eq!(reserves(), after_reserves);
      assert_noop!(force(), Error::<Runtime>::OpenHrmpChannelAlreadyExists);
    });
  }
}

#[test]
fn system_notifications_roll_back_then_append_once_in_last_slot() {
  for op in [
    Notification::Open,
    Notification::Accept,
    Notification::Close,
  ] {
    run(|| {
      op.prepare();
      fill_to(DEPTH);
      assert_refusal(|| op.send());
      free_one();
      assert_append(&op.body(), || op.send());
      // Retrying the committed lifecycle transition must not duplicate its notification.
      assert_refusal(|| op.send());
    });
  }
}
