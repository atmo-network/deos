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

pub(super) fn check(
  state: &mut TestExternalities,
  depth: u32,
  parent_hash: Hash,
  call: impl Fn(&mut TestExternalities, &str, &[u8]) -> Vec<u8>,
) {
  let queue = |s: &mut TestExternalities, id: u32| {
    let reply = call(s, "ParachainHost_dmq_contents", &id.encode());
    let pages = Vec::<InboundDownwardMessage>::decode_all(&mut &reply[..]).unwrap();
    let mut head = Hash::default();
    for p in &pages {
      head = BlakeTwo256::hash_of(&(head, p.sent_at, BlakeTwo256::hash_of(&p.msg)));
    }
    let key = well_known_keys::dmq_mqc_head(id.into());
    s.execute_with(|| assert_eq!(&sp_io::storage::get(&key).unwrap()[..], head.as_bytes()));
    pages
  };
  let demand = |s: &mut TestExternalities| {
    let bytes = xcm_value(s, b"VersionDiscoveryQueue", &[]).unwrap();
    Vec::<(VersionedLocation, u32)>::decode_all(&mut &bytes[..]).unwrap()
  };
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
