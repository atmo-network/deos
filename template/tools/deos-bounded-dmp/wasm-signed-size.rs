//! Measure the actual signed-origin wire body, not the call, signature payload or extrinsic length.
use codec::{DecodeAll, Encode};
use polkadot_primitives::{well_known_keys, Hash, Header, Id, InboundDownwardMessage};
use sp_core::{sr25519, Pair};
use sp_io::TestExternalities;
use sp_runtime::{
  traits::{BlakeTwo256, Hash as _},
  DispatchError, DispatchOutcome, ModuleError, OpaqueExtrinsic,
};
use xcm::{latest::prelude::*, VersionedLocation, VersionedXcm};

const MAX: usize = 105_467;
const DEST: u32 = 2000;
const PEER: u32 = 1033;

struct Body {
  input: VersionedXcm<()>,
  wire: Vec<u8>,
}
pub(super) struct Fixture {
  bob: sr25519::Pair,
  limit: Body,
  oversized: Body,
}

impl Fixture {
  pub(super) fn new() -> Self {
    let bob = sr25519::Pair::from_string("//Bob", None).unwrap();
    let origin = Junction::AccountId32 {
      network: Some(NetworkId::ByGenesis(xcm::latest::ROCOCO_GENESIS_HASH)),
      id: bob.public().0,
    };
    let prefix = DescendOrigin::<()>(origin.into());
    let make = |size| {
      // Moving from two to three instructions retains the same compact count width.
      let input = super::super::body(size - prefix.encoded_size());
      let mut routed = Xcm::<()>::try_from(input.clone()).unwrap();
      routed.0.insert(0, prefix.clone());
      let wire = VersionedXcm::from(routed).encode();
      assert_eq!(wire.len(), size);
      assert!(input.encoded_size() < MAX);
      Body { input, wire }
    };
    Self {
      bob,
      limit: make(MAX),
      oversized: make(MAX + 1),
    }
  }
  pub(super) fn transaction(
    &self,
    genesis: Hash,
    parent: &Header,
    version: &[u8],
  ) -> Option<(OpaqueExtrinsic, DispatchOutcome)> {
    let height = parent.number + 1;
    let (to, body, ok) = match height {
      7 | 9 => (DEST, &self.oversized, false),
      8 | 11 => (DEST, &self.limit, true),
      12 => (DEST, &self.limit, false),
      10 => (PEER, &self.oversized, true),
      _ => return None,
    };
    let dest = VersionedLocation::from(Location::new(0, [Parachain(to)]));
    let xt = super::super::scheduling::signed_fixture(
      genesis,
      parent,
      version,
      &self.bob,
      height - 7,
      ([99u8, 0], dest, &body.input),
    );
    let dispatch = if ok {
      Ok(())
    } else {
      Err(DispatchError::Module(ModuleError {
        index: 99,
        error: [1, 0, 0, 0],
        message: None,
      }))
    };
    println!("signed send: block={height} para={to} authored={} routed={} extrinsic={} expected={dispatch:?}",body.input.encoded_size(),body.wire.len(),xt.encoded_size());
    Some((xt, dispatch))
  }
  // Select a single storage key inside one guest call. The SDK trace encodes the
  // optional raw value, not a length-prefixed Vec. Neither quotes nor diagnostics write it.
  fn bounds_key() -> Vec<u8> {
    use sp_io::hashing::{twox_128, twox_64};
    [
      &twox_128(b"Dmp")[..],
      &twox_128(b"DownwardMessageQueueMeta"),
      &twox_64(&DEST.encode()),
      &DEST.encode(),
    ]
    .concat()
  }
  pub(super) fn quote(&self, height: u32, call: impl FnOnce(&str, &[u8]) -> Vec<u8>) {
    let wire = VersionedXcm::<()>::decode_all(&mut &self.limit.wire[..]).unwrap();
    let dest = VersionedLocation::from(Location::new(0, [Parachain(DEST)]));
    let (_, reads) = super::super::storage_trace::observe(&Self::bounds_key(), || {
      super::super::check_quote(&dest, &wire, height == 11, call)
    });
    let end = if height == 11 { 34u64 } else { 35 };
    assert_eq!(reads, [Some((2u64, end)).encode()], "fee-only validation");
  }
  pub(super) fn observe_send(height: u32, call: impl FnOnce() -> Vec<u8>) -> Vec<u8> {
    let (result, reads) = super::super::storage_trace::observe(&Self::bounds_key(), call);
    let at_last = Some((2u64, 34u64)).encode();
    let full = Some((2u64, 35u64)).encode();
    let expected = if height == 11 {
      vec![at_last.clone(), at_last.clone(), at_last, full]
    } else {
      vec![full]
    };
    assert_eq!(
      reads, expected,
      "queue bounds read during signed send at {height}"
    );
    println!(
      "signed send: block={height}, exact queue metadata reads={}",
      reads.len()
    );
    result
  }
  pub(super) fn check(
    &self,
    state: &mut TestExternalities,
    height: u32,
    tail: &[InboundDownwardMessage],
    base: &[u8],
    actual_mqc: &[u8],
    call: impl FnOnce(&mut TestExternalities, &str, &[u8]) -> Vec<u8>,
  ) {
    let link = |head: Hash, at: u32, body: &[u8]| {
      BlakeTwo256::hash_of(&(head, at, BlakeTwo256::hash_of(&body)))
    };
    let mut expected = Hash::from_slice(base);
    let arrivals: Vec<_> = [8u32, 11].into_iter().filter(|at| *at <= height).collect();
    assert_eq!(tail.len(), arrivals.len());
    for (page, at) in tail.iter().zip(arrivals) {
      assert_eq!(page.sent_at, at);
      assert!(page.msg == self.limit.wire, "controlled body differs");
      expected = link(expected, at, &self.limit.wire);
    }
    assert_eq!(expected.as_bytes(), actual_mqc);
    let raw = call(state, "ParachainHost_dmq_contents", &PEER.encode());
    let peer = Vec::<InboundDownwardMessage>::decode_all(&mut &raw[..]).unwrap();
    assert_eq!(peer.len(), usize::from(height >= 10));
    let head = state.execute_with(|| {
      sp_io::storage::get(&well_known_keys::dmq_mqc_head(Id::from(PEER)))
        .map(|v| Hash::from_slice(&v))
    });
    if let Some(page) = peer.first() {
      assert_eq!(page.sent_at, 10);
      assert!(page.msg == self.oversized.wire, "peer body differs");
      assert_eq!(head, Some(link(Hash::default(), 10, &self.oversized.wire)));
    } else {
      assert_eq!(head, None);
    }
  }
}
