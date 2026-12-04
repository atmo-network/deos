//! Fixed offline HRMP manager cases against an unoccupied channel on the scheduled fixture.
use codec::{DecodeAll, Encode};
use polkadot_primitives::{
  well_known_keys, Hash, Header, HrmpChannelId, Id, InboundDownwardMessage,
};
use sp_core::{sr25519, Pair};
use sp_io::{
  hashing::{twox_128, twox_64},
  TestExternalities,
};
use sp_runtime::{
  traits::{BlakeTwo256, Hash as _},
  DispatchError, ModuleError, OpaqueExtrinsic,
};
use xcm::{latest::prelude::*, VersionedXcm};

const SENDER: u32 = 2000;
const PEER: u32 = 1033;

pub(super) fn has_call(height: u32) -> bool {
  matches!(height, 4 | 5 | 7..=9)
}

pub(super) fn transaction(
  genesis: Hash,
  parent: &Header,
  version: &[u8],
) -> Option<OpaqueExtrinsic> {
  // Use only the synthetic preset manager. Setup dispatches the same bounded para-origin
  // request as the empty-state control. The retry changes the outer nonce/era, not the call.
  let height = parent.number + 1;
  if !has_call(height) {
    return None;
  }
  let alice = sr25519::Pair::from_string("//Alice", None).unwrap();
  let sudo = [255u8, 0];
  use super::super::scheduling::signed_fixture;
  Some(match height {
    4 => signed_fixture(
      genesis,
      parent,
      version,
      &alice,
      0,
      (sudo, [24u8, 7, 50, 0], SENDER, [60u8, 0], PEER, 2u32, 64u32),
    ),
    8 => signed_fixture(genesis, parent, version, &alice, 3, (sudo, [60u8, 4], 1u32)),
    5 | 7 | 9 => signed_fixture(
      genesis,
      parent,
      version,
      &alice,
      match height {
        5 => 1,
        7 => 2,
        _ => 4,
      },
      (sudo, [60u8, 7], SENDER, PEER, 8u32, 1024u32),
    ),
    _ => unreachable!(),
  })
}

pub(super) fn check_manager_result(height: u32, execute: impl FnOnce() -> Header) -> Header {
  let key = [twox_128(b"System"), twox_128(b"Events")].concat();
  let (header, events) = super::super::storage_trace::appends(&key, execute);
  // Each host Append is a single framed EventRecord, not a byte search through its payload.
  // ApplyExtrinsic(2) follows the timestamp and para inherents. Check author and replay.
  let prefix = (0u8, 2u32, [255u8, 0]).encode();
  let expected = match height {
    5 => Some(20),
    9 => Some(6),
    _ => None,
  }
  .map_or(Ok(()), |code| {
    Err(DispatchError::Module(ModuleError {
      index: 60,
      error: [code, 0, 0, 0],
      message: None,
    }))
  });
  let results = events
    .iter()
    .filter_map(|e| e.strip_prefix(prefix.as_slice()))
    .map(|data| <(Result<(), DispatchError>, Vec<Hash>)>::decode_all(&mut &data[..]).unwrap())
    .collect::<Vec<_>>();
  assert_eq!(results, [(expected, vec![]), (expected, vec![])]);
  header
}

fn link(head: Hash, at: u32, body: &[u8]) -> Hash {
  BlakeTwo256::hash_of(&(head, at, BlakeTwo256::hash_of(&body)))
}

pub(super) fn check(
  state: &mut TestExternalities,
  height: u32,
  tail: &[InboundDownwardMessage],
  base: &[u8],
  mqc: &[u8],
  call: impl Fn(&mut TestExternalities, &str, &[u8]) -> Vec<u8>,
) {
  let channel = HrmpChannelId {
    sender: Id::from(SENDER),
    recipient: Id::from(PEER),
  };
  let encoded = channel.encode();
  let key = [
    &twox_128(b"Hrmp")[..],
    &twox_128(b"HrmpOpenChannelRequests"),
    &twox_64(&encoded),
    &encoded,
  ]
  .concat();
  let row = state.execute_with(|| sp_io::storage::get(&key).map(|v| v.to_vec()));
  let request = match height {
    4..=6 => Some((false, 0u32, 0u128, 64u32, 2u32, 8192u32).encode()),
    7 => Some((true, 0u32, 0u128, 1024u32, 8u32, 8192u32).encode()),
    _ => None,
  };
  assert_eq!(row, request, "request after block {height}");
  let installed = state.execute_with(|| {
    sp_io::storage::get(&well_known_keys::hrmp_channels(channel)).map(|v| v.to_vec())
  });
  assert_eq!(
    installed,
    (height >= 8).then(|| (
      8u32,
      8192u32,
      1024u32,
      0u32,
      0u32,
      None::<Hash>,
      0u128,
      0u128
    )
      .encode())
  );
  let mut controlled = Hash::from_slice(base);
  assert_eq!(tail.len(), usize::from(height >= 7));
  if height >= 7 {
    let notice =
      VersionedXcm::from(Xcm::<()>(vec![HrmpChannelAccepted { recipient: PEER }])).encode();
    assert_eq!((tail[0].sent_at, &tail[0].msg), (7, &notice));
    controlled = link(controlled, 7, &notice);
  }
  assert_eq!(controlled.as_bytes(), mqc);
  let bytes = call(state, "ParachainHost_dmq_contents", &PEER.encode());
  let peer = Vec::<InboundDownwardMessage>::decode_all(&mut &bytes[..]).unwrap();
  let mut expected = vec![];
  let mut head = Hash::default();
  for (at, capacity, size) in [(4, 2, 64), (7, 8, 1024)] {
    if height >= at {
      let body = VersionedXcm::from(Xcm::<()>(vec![HrmpNewChannelOpenRequest {
        sender: SENDER,
        max_capacity: capacity,
        max_message_size: size,
      }]))
      .encode();
      head = link(head, at, &body);
      expected.push(InboundDownwardMessage {
        sent_at: at,
        msg: body,
      });
    }
  }
  assert_eq!(peer, expected);
  let stored = state
    .execute_with(|| {
      sp_io::storage::get(&well_known_keys::dmq_mqc_head(PEER.into())).map(|v| Hash::from_slice(&v))
    })
    .unwrap_or_default();
  assert_eq!(stored, head);
  if height >= 4 {
    println!(
      "replacement: block={height} peer notices={} acceptances={} channel installed={}",
      peer.len(),
      tail.len(),
      installed.is_some()
    );
  }
}
