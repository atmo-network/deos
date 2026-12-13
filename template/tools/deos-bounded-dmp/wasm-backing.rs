//! Synthetic commitments only; the two public development keys do not attest to PVF execution.
use codec::{DecodeAll, Encode};
use polkadot_primitives::{
  well_known_keys, BackedCandidate, CandidateCommitments, CandidateDescriptorV2,
  CommittedCandidateReceiptV2, CompactStatement, CoreIndex, CoreState, GroupRotationInfo, Hash,
  HeadData, Header, Id, OccupiedCoreAssumption, PersistedValidationData, SigningContext,
  ValidationCode, ValidationCodeHash, ValidatorId, ValidatorIndex, ValidatorPair,
  ValidityAttestation,
};
use sp_core::Pair;
use sp_io::TestExternalities;

pub(super) fn prepare(
  parent: &Header,
  mut api: impl FnMut(&str, &[u8]) -> Vec<u8>,
) -> BackedCandidate<Hash> {
  let para = Id::from(2000);
  let free = (para, OccupiedCoreAssumption::Free).encode();
  let pvd = Option::<PersistedValidationData>::decode_all(
    &mut &api("ParachainHost_persisted_validation_data", &free)[..],
  )
  .unwrap()
  .expect("PVD before backing");
  assert_eq!(pvd.relay_parent_number, parent.number);
  assert_eq!(pvd.relay_parent_storage_root, parent.state_root);
  assert_eq!(pvd.parent_head, HeadData(vec![1]));
  let code = Option::<ValidationCodeHash>::decode_all(
    &mut &api("ParachainHost_validation_code_hash", &free)[..],
  )
  .unwrap()
  .unwrap();
  assert_eq!(code, ValidationCode(vec![1]).hash());
  let outputs = CandidateCommitments {
    processed_downward_messages: 2,
    hrmp_watermark: parent.number,
    head_data: HeadData(vec![9, 8, 7]),
    ..Default::default()
  };
  assert!(bool::decode_all(
    &mut &api(
      "ParachainHost_check_validation_outputs",
      &(para, &outputs).encode()
    )[..]
  )
  .unwrap());
  let session_index =
    u32::decode_all(&mut &api("ParachainHost_session_index_for_child", &[])[..]).unwrap();
  assert_eq!(session_index, 1);
  let context = SigningContext {
    parent_hash: parent.hash(),
    session_index,
  };
  let (groups, rotation) = <(Vec<Vec<ValidatorIndex>>, GroupRotationInfo)>::decode_all(
    &mut &api("ParachainHost_validator_groups", &[])[..],
  )
  .unwrap();
  let core = CoreIndex(0);
  let group = &groups[rotation.group_for_core(core, groups.len()).0 as usize];
  assert_eq!(group, &[ValidatorIndex(0), ValidatorIndex(1)]);
  let validators =
    Vec::<ValidatorId>::decode_all(&mut &api("ParachainHost_validators", &[])[..]).unwrap();
  let receipt = CommittedCandidateReceiptV2 {
    descriptor: CandidateDescriptorV2::new(
      para,
      context.parent_hash,
      core,
      session_index,
      pvd.hash(),
      Hash::default(),
      Hash::default(),
      outputs.head_data.hash(),
      code,
    ),
    commitments: outputs,
  };
  let hash = receipt.hash();
  let keys = ["//Alice", "//Bob"].map(|uri| ValidatorPair::from_string(uri, None).unwrap());
  let votes = group
    .iter()
    .enumerate()
    .map(|(i, id)| {
      let public = &validators[id.0 as usize];
      let key = keys
        .iter()
        .find(|k| k.public() == *public)
        .expect("development validator");
      let statement = if i == 0 {
        CompactStatement::Seconded(hash)
      } else {
        CompactStatement::Valid(hash)
      };
      let payload = statement.signing_payload(&context);
      let signature = key.sign(&payload);
      assert!(ValidatorPair::verify(&signature, &payload, public));
      assert!(!ValidatorPair::verify(
        &signature,
        statement.signing_payload(&SigningContext {
          session_index: 0,
          ..context
        }),
        public
      ));
      if i == 0 {
        ValidityAttestation::Implicit(signature)
      } else {
        ValidityAttestation::Explicit(signature)
      }
    })
    .collect();
  BackedCandidate::new(receipt, votes, group.iter().map(|_| true).collect(), core)
}

// Sign against the individual bitfield block's parent, not the backing parent.
pub(super) fn availability_vote(
  parent: &Header,
  voter: u32,
  mut api: impl FnMut(&str, &[u8]) -> Vec<u8>,
) -> polkadot_primitives::UncheckedSignedAvailabilityBitfield {
  use polkadot_primitives::{AvailabilityBitfield, UncheckedSignedAvailabilityBitfield};
  let session_index =
    u32::decode_all(&mut &api("ParachainHost_session_index_for_child", &[])[..]).unwrap();
  assert_eq!(session_index, 1);
  let validators =
    Vec::<ValidatorId>::decode_all(&mut &api("ParachainHost_validators", &[])[..]).unwrap();
  let context = SigningContext {
    session_index,
    parent_hash: parent.hash(),
  };
  let field = AvailabilityBitfield([true].into_iter().collect());
  let public = &validators[voter as usize];
  let key = ["//Alice", "//Bob"]
    .into_iter()
    .map(|uri| ValidatorPair::from_string(uri, None).unwrap())
    .find(|pair| pair.public() == *public)
    .unwrap();
  let payload = (&field, &context).encode();
  let signature = key.sign(&payload);
  assert!(ValidatorPair::verify(&signature, &payload, public));
  UncheckedSignedAvailabilityBitfield::new(field, ValidatorIndex(voter), signature)
}

pub(super) fn check_receipt(
  state: &mut TestExternalities,
  receipt: &CommittedCandidateReceiptV2<Hash>,
  height: u32,
  call: impl Fn(&mut TestExternalities, &str, &[u8]) -> Vec<u8>,
) {
  use polkadot_primitives::{CandidateEvent, GroupIndex};
  let para = Id::from(2000);
  let pending = Vec::<CommittedCandidateReceiptV2<Hash>>::decode_all(
    &mut &call(
      state,
      "ParachainHost_candidates_pending_availability",
      &para.encode(),
    )[..],
  )
  .unwrap();
  let cores =
    Vec::<CoreState>::decode_all(&mut &call(state, "ParachainHost_availability_cores", &[])[..])
      .unwrap();
  let events =
    Vec::<CandidateEvent>::decode_all(&mut &call(state, "ParachainHost_candidate_events", &[])[..])
      .unwrap();
  let new_head = &receipt.commitments.head_data;
  let expected_events = match height {
    4 => vec![CandidateEvent::CandidateBacked(
      receipt.to_plain(),
      new_head.clone(),
      CoreIndex(0),
      GroupIndex(0),
    )],
    6 => vec![CandidateEvent::CandidateIncluded(
      receipt.to_plain(),
      new_head.clone(),
      CoreIndex(0),
      GroupIndex(0),
    )],
    5 | 7.. => vec![],
    _ => unreachable!(),
  };
  assert_eq!(events, expected_events);
  let included = height >= 6;
  let head = state.execute_with(|| sp_io::storage::get(&well_known_keys::para_head(para)).unwrap());
  assert_eq!(
    HeadData::decode_all(&mut &head[..]).unwrap(),
    if included {
      new_head.clone()
    } else {
      HeadData(vec![1])
    }
  );
  if included {
    assert!(pending.is_empty());
    assert!(matches!(cores.as_slice(),[CoreState::Scheduled(c)] if c.para_id==para));
    println!(
      "after block={height}: pending=0, included this block={}, new head intact",
      height == 6
    );
    return;
  }
  assert_eq!(pending.as_slice(), std::slice::from_ref(receipt));
  let [CoreState::Occupied(occupied)] = cores.as_slice() else {
    panic!("expected one occupied core: {cores:?}")
  };
  assert_eq!(occupied.candidate_hash, receipt.hash());
  assert_eq!(occupied.candidate_descriptor, receipt.descriptor);
  assert_eq!(occupied.occupied_since, 4);
  assert_eq!(occupied.group_responsible.0, 0);
  assert_eq!(
    occupied.availability.iter().by_vals().collect::<Vec<_>>(),
    [height == 5, false]
  );
  println!(
    "after block={height}: pending={:?}, core=0, availability={}/2, genesis head intact",
    receipt.hash(),
    occupied.availability.count_ones()
  );
}
