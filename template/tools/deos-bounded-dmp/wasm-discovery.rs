//! One Executive initialization per independent genesis. Read, but never seed, XCM bookkeeping.
use codec::{DecodeAll, Encode};
use polkadot_primitives::{well_known_keys, Hash, Header, InboundDownwardMessage};
use sp_io::{
  hashing::{blake2_128, twox_128, twox_64},
  TestExternalities,
};
use sp_runtime::{
  traits::{BlakeTwo256, Hash as _},
  ExtrinsicInclusionMode,
};
use xcm::{latest::prelude::*, VersionedLocation, VersionedXcm};

fn dest(id: u32) -> VersionedLocation {
  Location::new(0, [Parachain(id)]).into()
}

fn xcm_value(state: &mut TestExternalities, field: &[u8], suffix: &[u8]) -> Option<Vec<u8>> {
  let key = [&twox_128(b"XcmPallet")[..], &twox_128(field), suffix].concat();
  state.execute_with(|| sp_io::storage::get(&key).map(|v| v.to_vec()))
}

fn check_registration(state: &mut TestExternalities, id: u32, query: Option<u64>) {
  let version = xcm::latest::VERSION.encode();
  let loc = dest(id).encode();
  let suffix = [&twox_64(&version)[..], &version, &blake2_128(&loc), &loc].concat();
  assert_eq!(
    xcm_value(state, b"VersionNotifiers", &suffix),
    query.map(|q| q.encode())
  );
}

fn check_query(state: &mut TestExternalities, q: u64, id: Option<u32>) {
  let suffix = [&blake2_128(&q.encode())[..], &q.encode()].concat();
  // QueryStatus::VersionNotifier { origin, is_active: false } after sending, not receiving.
  assert_eq!(
    xcm_value(state, b"Queries", &suffix),
    id.map(|id| (1u8, dest(id), false).encode())
  );
}

fn queue(
  s: &mut TestExternalities,
  id: u32,
  call: impl FnOnce(&mut TestExternalities, &str, &[u8]) -> Vec<u8>,
) -> Vec<InboundDownwardMessage> {
  let reply = call(s, "ParachainHost_dmq_contents", &id.encode());
  let pages = Vec::<InboundDownwardMessage>::decode_all(&mut &reply[..]).unwrap();
  let mut head = Hash::default();
  for p in &pages {
    head = BlakeTwo256::hash_of(&(head, p.sent_at, BlakeTwo256::hash_of(&p.msg)));
  }
  let key = well_known_keys::dmq_mqc_head(id.into());
  s.execute_with(|| assert_eq!(&sp_io::storage::get(&key).unwrap()[..], head.as_bytes()));
  pages
}
pub(super) fn demand(s: &mut TestExternalities) -> Vec<(VersionedLocation, u32)> {
  let bytes = xcm_value(s, b"VersionDiscoveryQueue", &[]).unwrap();
  Vec::<(VersionedLocation, u32)>::decode_all(&mut &bytes[..]).unwrap()
}

pub(super) fn quiet(
  s: &mut TestExternalities,
  height: u32,
  previous: &[(VersionedLocation, u32)],
  call: impl FnOnce(&mut TestExternalities, &str, &[u8]) -> Vec<u8>,
) {
  let current = demand(s);
  check_registration(s, 2000, None);
  check_query(s, 0, None); // first initialization consumed this ID without sending
  let counter = u64::from(height.min(34)) + 1;
  assert_eq!(xcm_value(s, b"QueryCounter", &[]), Some(counter.encode()));
  check_query(s, counter, None);
  if height == 6 {
    // At inclusion the higher-ranked three receivers and two of the remaining peers
    // have already been served. All surviving destinations had one open from 2000.
    assert_eq!(current.len(), 28);
    let mut ids = std::collections::BTreeSet::new();
    for (loc, count) in &current {
      assert_eq!(*count, 1);
      assert!(ids.insert(
        (1003..1033)
          .find(|id| dest(*id) == *loc)
          .expect("receiver demand")
      ));
    }
  } else if let Some(((loc, count), rest)) = previous.split_last() {
    assert_eq!(current, rest);
    assert_eq!(*count, 1);
    let id = (1003..1033).find(|id| dest(*id) == *loc).unwrap();
    let q = counter - 1;
    check_registration(s, id, Some(q));
    check_query(s, q, Some(id));
    // Check that this ID actually reached the intended peer, rather than only
    // increasing the global counter while another destination was refused.
    let pages = queue(s, id, call);
    assert_eq!(pages.len(), 2);
    assert_eq!(
      (pages[0].sent_at, &pages[0].msg),
      (
        0,
        &VersionedXcm::from(Xcm::<()>(vec![HrmpNewChannelOpenRequest {
          sender: 2000,
          max_capacity: 8,
          max_message_size: 65536
        }]))
        .encode()
      )
    );
    let wire = VersionedXcm::<()>::decode_all(&mut &pages[1].msg[..]).unwrap();
    assert_eq!(pages[1].sent_at, height);
    assert!(
      matches!(wire,VersionedXcm::V5(Xcm(ref inst)) if matches!(inst.as_slice(),[SubscribeVersion{query_id,max_response_weight},SetTopic(_)] if *query_id==q && *max_response_weight==Weight::zero()))
    );
  } else {
    assert!(height > 34 && current.is_empty());
  }
}
pub(super) fn traffic(
  genesis: Hash,
  parent: &Header,
  version: &[u8],
) -> sp_runtime::OpaqueExtrinsic {
  use sp_core::{sr25519, Pair};
  assert_eq!(parent.number, 36);
  let bob = sr25519::Pair::from_string("//Bob", None).unwrap();
  let msg = VersionedXcm::from(Xcm::<()>(vec![SetTopic([37; 32])]));
  super::scheduling::signed_fixture(
    genesis,
    parent,
    version,
    &bob,
    0,
    ([99u8, 0], dest(2000), msg),
  )
}

pub(super) fn retry_state(s: &mut TestExternalities, waiting: bool, sent: bool, q: u64) {
  let expected = if waiting {
    vec![(dest(2000), 1)]
  } else {
    vec![]
  };
  assert_eq!(demand(s), expected);
  check_registration(s, 2000, sent.then_some(q));
  check_query(s, q, sent.then_some(2000));
  check_query(s, 0, None);
  check_query(s, q + 1, None);
  assert_eq!(
    xcm_value(s, b"QueryCounter", &[]),
    Some((q + u64::from(sent)).encode())
  );
}
// Preopening HRMP channels registers demand before genesis installs the known-version
// entries. A refusal must preserve the competing queue, not merely omit para 2000.
pub(super) fn direct_state(s: &mut TestExternalities, height: u32) {
  // At height 1, ID 0 fails for full 2000, and ID 1 succeeds for next-ranked 2001.
  let mut remaining: Vec<_> = (1003..1033)
    .map(|id| (id, 1u32))
    .chain((1000..1003).map(|id| (id, 2)))
    .collect();
  check_query(s, 0, None);
  check_query(s, 1, Some(2001));
  for n in 2..=height {
    let (served, _) = remaining.pop().unwrap();
    check_query(s, u64::from(n), Some(served));
    check_registration(s, served, Some(u64::from(n)));
    if n == 7 {
      remaining.push((2000, 1));
    }
  }
  assert_eq!(
    demand(s),
    remaining
      .into_iter()
      .map(|(id, count)| (dest(id), count))
      .collect::<Vec<_>>()
  );
  check_registration(s, 2000, (height >= 8).then_some(8));
  let next = u64::from(height) + 1;
  check_query(s, next, None);
  assert_eq!(xcm_value(s, b"QueryCounter", &[]), Some(next.encode()));
}
pub(super) fn subscription(page: &InboundDownwardMessage, height: u32, q: u64) {
  assert_eq!(page.sent_at, height);
  let wire = VersionedXcm::<()>::decode_all(&mut &page.msg[..]).unwrap();
  assert!(
    matches!(wire,VersionedXcm::V5(Xcm(ref inst)) if matches!(inst.as_slice(),[SubscribeVersion{query_id,max_response_weight},SetTopic(_)] if *query_id==q && *max_response_weight==Weight::zero()))
  );
}
pub(super) fn fresh(
  s: &mut TestExternalities,
  height: u32,
  tail: &[InboundDownwardMessage],
  previous_mqc: &[u8],
  actual_mqc: &[u8],
) {
  use sp_core::{sr25519, Pair};
  assert!((37..=39).contains(&height));
  let sent = height >= 38;
  let q = 35u64;
  assert_eq!(tail.len(), 1 + usize::from(sent));
  assert_eq!(tail[0].sent_at, 37);
  let bob = sr25519::Pair::from_string("//Bob", None).unwrap().public();
  let origin = Junction::AccountId32 {
    network: Some(NetworkId::ByGenesis(xcm::latest::ROCOCO_GENESIS_HASH)),
    id: bob.0,
  };
  assert_eq!(
    tail[0].msg,
    VersionedXcm::from(Xcm::<()>(vec![
      DescendOrigin(origin.into()),
      SetTopic([37; 32])
    ]))
    .encode()
  );
  retry_state(s, !sent, sent, q);
  if sent {
    subscription(&tail[1], 38, q);
  }
  let mut head = Hash::from_slice(previous_mqc);
  for page in tail {
    head = BlakeTwo256::hash_of(&(head, page.sent_at, BlakeTwo256::hash_of(&page.msg)));
  }
  assert_eq!(head.as_bytes(), actual_mqc);
  println!(
    "fresh discovery: block={height} new pages={} subscription={sent} query counter={}",
    tail.len(),
    q + u64::from(sent)
  );
}

pub(super) fn check(
  state: &mut TestExternalities,
  depth: u32,
  parent_hash: Hash,
  call: impl Fn(&mut TestExternalities, &str, &[u8]) -> Vec<u8>,
) {
  let queue = |s: &mut TestExternalities, id: u32| queue(s, id, &call);
  // Each receiver gets one open request per sender, and each sender gets one acceptance
  // per channel. Three acceptances keep the ready sender above every receiver (at most two).
  let mut expected: Vec<_> = (0..depth)
    .map(|i| (dest(1000 + i), if i < 3 { 2u32 } else { 1u32 }))
    .collect();
  expected.extend([(dest(2000), depth), (dest(2001), 3)]);
  let sorted = |mut rows: Vec<(VersionedLocation, u32)>| {
    rows.sort_by_key(|(location, _)| location.encode());
    rows
  };
  assert_eq!(sorted(demand(state)), sorted(expected.clone()));
  for id in [2000, 2001] {
    check_registration(state, id, None);
  }
  for q in [0, 1] {
    check_query(state, q, None);
  }
  assert!(xcm_value(state, b"QueryCounter", &[]).is_none());
  let snapshots = [2000, 2001].map(|id| {
    let pages = queue(state, id);
    let count = if id == 2000 { depth } else { 3 };
    assert_eq!(pages.len(), count as usize);
    for (p, recipient) in pages.iter().zip(1000u32..) {
      let notice = VersionedXcm::from(Xcm::<()>(vec![HrmpChannelAccepted { recipient }]));
      assert_eq!((p.sent_at, &p.msg), (0, &notice.encode()));
    }
    pages
  });

  // Unsealed first header for the diagnostic raw genesis; this call runs initialization only.
  let header = Header {
    number: 1,
    parent_hash,
    state_root: Hash::default(),
    extrinsics_root: Hash::default(),
    digest: Default::default(),
  };
  let mode = call(state, "Core_initialize_block", &header.encode());
  assert_eq!(
    ExtrinsicInclusionMode::decode_all(&mut &mode[..]).unwrap(),
    ExtrinsicInclusionMode::AllExtrinsics
  );
  let (chosen, q) = if depth == 32 {
    (2000, 0u64)
  } else {
    (2001, 1u64)
  };
  for (id, previous) in [2000, 2001].into_iter().zip(snapshots) {
    let pages = queue(state, id);
    check_registration(state, id, (id == chosen).then_some(q));
    if id != chosen {
      assert_eq!(pages, previous);
      continue;
    }
    assert_eq!(pages.len(), previous.len() + 1);
    assert_eq!(pages[..previous.len()], previous[..]);
    let new = pages.last().unwrap();
    assert_eq!(new.sent_at, 1);
    let message = VersionedXcm::<()>::decode_all(&mut &new.msg[..]).unwrap();
    let VersionedXcm::V5(Xcm(instructions)) = message else {
      panic!("expected V5")
    };
    assert!(
      matches!(instructions.as_slice(), [SubscribeVersion { query_id, max_response_weight },SetTopic(_)]
      if *query_id == q && *max_response_weight == Weight::zero())
    );
  }
  for n in [0, 1] {
    check_query(state, n, (n == q).then_some(chosen));
  }
  assert_eq!(
    xcm_value(state, b"QueryCounter", &[]),
    Some((q + 1).encode())
  );
  expected
    .retain(|(location, _)| *location != dest(2000) && (depth == 32 || *location != dest(2001)));
  assert_eq!(sorted(demand(state)), sorted(expected));
  println!("initialize: controlled depth={depth}; subscription to para {chosen}, query {q}");
}
