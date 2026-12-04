//! Offline relay runtime control. Neither genesis contains an executable parachain PVF.
use codec::{DecodeAll, Encode};
use polkadot_primitives::{
  well_known_keys, BackedCandidate, CommittedCandidateReceiptV2, CoreIndex, CoreState,
  GroupRotationInfo, Hash, Header, Id, InboundDownwardMessage, InherentData, ValidatorId,
  ValidatorIndex, PARACHAINS_INHERENT_IDENTIFIER,
};
use sp_core::storage::StateVersion;
use sp_io::TestExternalities;
use sp_runtime::{
  generic::Block,
  traits::{BlakeTwo256, Hash as _},
  ApplyExtrinsicResult, OpaqueExtrinsic,
};
use std::collections::{BTreeMap, VecDeque};

fn root(s: &mut TestExternalities) -> Hash {
  s.execute_with(|| Hash::decode_all(&mut &sp_io::storage::root(StateVersion::V1)[..]).unwrap())
}

pub(super) fn genesis_header(s: &mut TestExternalities) -> Header {
  Header {
    number: 0,
    parent_hash: Hash::default(),
    state_root: root(s),
    extrinsics_root: BlakeTwo256::ordered_trie_root(vec![], StateVersion::V1),
    digest: Default::default(),
  }
}

pub(super) fn check(
  s: &mut TestExternalities,
  replay: &mut TestExternalities,
  parent: &Header,
  scheduled: bool,
  call: impl Fn(&mut TestExternalities, &str, &[u8]) -> Vec<u8>,
) {
  let para = Id::from(2000);
  let snapshot = |s: &mut TestExternalities| {
    let pages = call(s, "ParachainHost_dmq_contents", &para.encode());
    let pages = Vec::<InboundDownwardMessage>::decode_all(&mut &pages[..]).unwrap();
    let head =
      s.execute_with(|| sp_io::storage::get(&well_known_keys::dmq_mqc_head(para)).unwrap());
    assert_eq!(pages.len(), 33);
    (pages, head)
  };
  let before = snapshot(s);
  // Inspect the untouched genesis, before the first inherent consumes schedule entries.
  let assignment = replay.execute_with(|| {
    use sp_io::hashing::{twox_128, twox_64};
    let index = (1u32, CoreIndex(0)).encode();
    let key = [
      &twox_128(b"ParaScheduler")[..],
      &twox_128(b"CoreSchedules"),
      &twox_64(&index),
      &index,
    ]
    .concat();
    sp_io::storage::get(&key).map(|v| v.to_vec())
  });
  // Schedule { assignments: [(CoreAssignment::Task(2000), FULL)], end_hint: None, next_schedule: None }.
  assert_eq!(
    assignment,
    scheduled.then(|| (vec![(2u8, para, 57600u16)], None::<u32>, None::<u32>).encode())
  );
  // Existing unsealed slot-zero control; the guest sets its minimum timestamp.
  let header = replay_inherent_block(s, replay, parent, 0, vec![], vec![], &call);
  assert_eq!(snapshot(s), before);
  assert_eq!(snapshot(replay), before);
  let claims = call(replay, "ParachainHost_claim_queue", &[]);
  let claims = BTreeMap::<CoreIndex, VecDeque<Id>>::decode_all(&mut &claims[..]).unwrap();
  let cores = call(replay, "ParachainHost_availability_cores", &[]);
  let cores = Vec::<CoreState>::decode_all(&mut &cores[..]).unwrap();
  let groups = call(replay, "ParachainHost_validator_groups", &[]);
  let (groups, _) =
    <(Vec<Vec<ValidatorIndex>>, GroupRotationInfo)>::decode_all(&mut &groups[..]).unwrap();
  let validators = call(replay, "ParachainHost_validators", &[]);
  let validators = Vec::<ValidatorId>::decode_all(&mut &validators[..]).unwrap();
  println!("first-block scheduler: genesis_assignment={scheduled}, validators={}, groups={groups:?}, cores={cores:?}, claims={claims:?}", validators.len());
  assert_eq!(validators.len(), 2);
  assert!(
    groups.is_empty() && cores.is_empty() && claims.is_empty(),
    "reassess backing eligibility on changed session evidence"
  );
  let pending = call(
    replay,
    "ParachainHost_candidates_pending_availability",
    &para.encode(),
  );
  assert!(
    Vec::<CommittedCandidateReceiptV2<Hash>>::decode_all(&mut &pending[..])
      .unwrap()
      .is_empty()
  );
  assert_eq!(root(replay), header.state_root);
  println!(
    "inherent-only block: genesis_assignment={scheduled}, author/replay root={:?}, pending=0, DMP=33",
    header.state_root
  );
}

pub(super) fn replay_inherent_block(
  s: &mut TestExternalities,
  replay: &mut TestExternalities,
  parent: &Header,
  timestamp: u64,
  backed_candidates: Vec<BackedCandidate<Hash>>,
  bitfields: polkadot_primitives::UncheckedSignedAvailabilityBitfields,
  call: impl Fn(&mut TestExternalities, &str, &[u8]) -> Vec<u8>,
) -> Header {
  let paras = InherentData {
    bitfields,
    backed_candidates,
    disputes: vec![],
    parent_header: parent.clone(),
  };
  let inputs = BTreeMap::from([
    (*b"timstap0", timestamp.encode()),
    (PARACHAINS_INHERENT_IDENTIFIER, paras.encode()),
  ]);
  // The client discards inherent-construction writes; preserve that boundary for a direct Wasm call.
  let entry = root(s);
  s.execute_with(sp_io::storage::start_transaction);
  let generated = call(s, "BlockBuilder_inherent_extrinsics", &inputs.encode());
  s.execute_with(sp_io::storage::rollback_transaction);
  assert_eq!(root(s), entry);
  let xts = Vec::<OpaqueExtrinsic>::decode_all(&mut &generated[..]).unwrap();
  assert_eq!(xts.len(), 2);
  let xt = &xts[1];
  assert_eq!(&xt.inner()[1..3], &[54, 0], "expected ParaInherent::enter");
  assert_eq!(&xt.inner()[3..], paras.encode());
  assert_eq!(&xts[0].inner()[1..3], &[2, 0], "expected Timestamp::set");
  for xt in &xts {
    let out = call(s, "BlockBuilder_apply_extrinsic", &xt.encode());
    ApplyExtrinsicResult::decode_all(&mut &out[..])
      .unwrap()
      .unwrap()
      .unwrap();
  }
  let out = call(s, "BlockBuilder_finalize_block", &[]);
  let header = Header::decode_all(&mut &out[..]).unwrap();
  assert_eq!(header.number, parent.number.checked_add(1).unwrap());
  assert_eq!(header.parent_hash, parent.hash());
  assert_eq!(header.state_root, root(s));
  let block = Block {
    header,
    extrinsics: xts,
  };
  assert_eq!(root(replay), parent.state_root);
  let out = call(replay, "Core_execute_block", &block.encode());
  <()>::decode_all(&mut &out[..]).unwrap();
  assert_eq!(root(replay), block.header.state_root);
  block.header
}
