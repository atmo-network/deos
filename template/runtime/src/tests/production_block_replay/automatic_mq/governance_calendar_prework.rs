//! A parent/call parity screen, not an installed or physically qualified reserve.
use super::*;
use codec::DecodeAll;
use pallet_governance::WeightInfo as _;
use polkadot_sdk::cumulus_pallet_parachain_system::{Call, RelayChainStateProof};

#[derive(Debug, PartialEq, Eq)]
struct Opening {
  maturity_due: usize,
  pending_members: usize,
  pending_due: usize,
  dmp_bytes: usize,
  relay_proof_bytes: usize,
  call_bytes: usize,
}

fn inspect_opening(parent: &Header, inherent: &crate::UncheckedExtrinsic) -> Option<Opening> {
  use polkadot_sdk::sp_runtime::traits::ExtrinsicLike;
  if !inherent.is_bare() {
    return None;
  }
  let RuntimeCall::ParachainSystem(Call::set_validation_data {
    data,
    inbound_messages_data,
  }) = &inherent.function
  else {
    return None;
  };
  if data.validation_data.parent_head.0 != parent.encode()
    || data.validation_data.relay_parent_number != FIRST
    || !data.relay_parent_descendants.is_empty()
    || data.collator_peer_id.is_some()
    || crate::apis::validate_inbound_messages_geometry(inbound_messages_data).is_err()
  {
    return None;
  }
  let (dmp, dmp_hashed) = inbound_messages_data.downward_messages.messages();
  let (hrmp, hrmp_hashed) = inbound_messages_data.horizontal_messages.messages();
  let [body] = dmp else { return None };
  if body.sent_at != FIRST || !(dmp_hashed.is_empty() && hrmp.is_empty() && hrmp_hashed.is_empty())
  {
    return None;
  }
  let relay = RelayChainStateProof::new(
    crate::PARACHAIN_ID.into(),
    data.validation_data.relay_parent_storage_root,
    data.relay_chain_state.clone(),
  )
  .ok()?;
  let channels = relay
    .read_messaging_state_snapshot(&relay.read_abridged_host_configuration().ok()?)
    .ok()?;
  if relay.read_included_para_head().ok()? != data.validation_data.parent_head
    || u64::from(relay.read_slot().ok()?) != u64::from(FIRST)
    || !channels.ingress_channels.is_empty()
    || !channels.egress_channels.is_empty()
  {
    return None;
  }
  let mut head = LastDmqMqcHead::<Runtime>::get();
  head.extend_downward(body);
  if channels.dmq_mqc_head != head.head()
    || System::block_number() != *parent.number()
    || CurrentEpochServicePhase::<Runtime>::get() != EpochServicePhase::Maturing
  {
    return None;
  }
  let maturity_due =
    ProposalMaturityBuckets::<Runtime>::decode_len(LastProcessedEpoch::<Runtime>::get() + 1)?;
  let pending = PendingEnactments::<Runtime>::get();
  let pending_due = pending
    .iter()
    .filter(|touch| {
      Governance::proposal_pending_enactment_at(touch.domain, touch.item_id)
        .is_some_and(|epoch| epoch <= FIRST)
    })
    .count();
  Some(Opening {
    maturity_due,
    pending_members: pending.len(),
    pending_due,
    dmp_bytes: body.msg.len(),
    relay_proof_bytes: data.relay_chain_state.encoded_size(),
    call_bytes: inherent.encoded_size(),
  })
}

#[test]
fn first_mixed_calendar_block_binds_the_one_item_prework_screen() {
  let signer = Sr25519Keyring::Alice.pair();
  let (storage, parent, mut mq, _) = first_parent(&signer);
  let message = InboundDownwardMessage {
    sent_at: FIRST,
    msg: VersionedXcm::from(subscription(u64::from(FIRST))).encode(),
  };
  mq.extend_downward(&message);
  let data = reward_expiry::parent_context(&parent, FIRST, &[message], &mq);
  let changed_body = InboundDownwardMessage {
    sent_at: FIRST,
    msg: VersionedXcm::from(subscription(u64::from(FIRST + 1))).encode(),
  };
  let wrong_mqc = reward_expiry::parent_context(&parent, FIRST, &[changed_body], &mq);
  let mut author = TestExternalities::new(storage.clone());
  assert_eq!(author.backend.root(), parent.state_root());
  let (xt, changed_xt, from_author) = author.execute_with(|| {
    let mut built = data.create_extrinsics();
    assert_eq!(built.len(), 3);
    let xt = built.remove(0);
    let facts = inspect_opening(&parent, &xt).unwrap();
    let changed_xt = wrong_mqc.create_extrinsics().remove(0);
    (xt, changed_xt, facts)
  });
  let mut validator = TestExternalities::new(storage);
  assert_eq!(validator.backend.root(), parent.state_root());
  let from_wire = crate::UncheckedExtrinsic::decode_all(&mut xt.encode().as_slice()).unwrap();
  validator.execute_with(|| {
    assert_eq!(
      inspect_opening(&parent, &from_wire),
      Some(Opening { ..from_author })
    );
    let mut wrong_parent = parent.clone();
    wrong_parent.set_state_root(H256::zero());
    assert_eq!(inspect_opening(&wrong_parent, &from_wire), None);
    let changed_wire =
      crate::UncheckedExtrinsic::decode_all(&mut changed_xt.encode().as_slice()).unwrap();
    assert_eq!(inspect_opening(&parent, &changed_wire), None);
  });
  assert!(author.overlayed_changes().is_empty() && validator.overlayed_changes().is_empty());
  assert_eq!(
    (
      from_author.maturity_due,
      from_author.pending_members,
      from_author.pending_due
    ),
    (1, 2, 1)
  );

  let (quarter, _, retained) = first_fixed_screen();
  let pending_cap = <Runtime as pallet_governance::Config>::MaxPendingEnactmentsPerBlock::get();
  let room = quarter
    .checked_sub(
      &(retained + W::service_pending_enactments(pending_cap) + W::service_epoch_catch_up()),
    )
    .unwrap();
  assert_eq!(room, Weight::from_parts(134_738_213_436, 1_014_408));
  let maturity_cap = <Runtime as pallet_governance::Config>::MaxMaturingProposalsPerBlock::get();
  let cap_arm = W::service_maturing_proposals(maturity_cap);
  assert_eq!(cap_arm, Weight::from_parts(140_368_093_160, 1_373_087));
  assert_eq!(excess(cap_arm, room), [5_629_879_724, 358_679]);
  // The actual hook adds one explicit scan DB read beyond the generated maturity leaf.
  let maturity_one =
    W::service_maturing_proposals(u32::try_from(from_author.maturity_due).unwrap())
      + <Runtime as polkadot_sdk::frame_system::Config>::DbWeight::get().reads(1);
  assert_eq!(maturity_one, Weight::from_parts(72_716_542_580, 706_719));
  let unpriced_room = room.checked_sub(&maturity_one).unwrap();
  assert_eq!(unpriced_room, Weight::from_parts(62_021_670_856, 307_689));

  // Only the SDK's DMP enqueue declaration, not a quotation for the complete context.
  use polkadot_sdk::cumulus_pallet_parachain_system::WeightInfo as _;
  let dmp_leaf = <Runtime as polkadot_sdk::cumulus_pallet_parachain_system::Config>::WeightInfo::enqueue_inbound_downward_messages(1);
  println!(
    "CALENDAR_PREWORK block={FIRST} parent={:?} contextXtHash={:?} facts={from_author:?} retained={retained:?} phaseRoom={room:?} maturityOne={maturity_one:?} unpricedRoom={unpriced_room:?} sdkDmpLeaf={dmp_leaf:?} commonReserve=unavailable",
    parent.hash(),
    BlakeTwo256::hash(&xt.encode())
  );
}
