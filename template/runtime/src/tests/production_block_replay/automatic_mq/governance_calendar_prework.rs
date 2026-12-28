//! Common author/validator pre-execution reserve audit on block 200001 and a reachable 2-visit control.
//! Neither test installs a production reserve or claims calibrated physical pricing for unpriced owners.
use super::*;
use crate::configs::MaximumContextMeasuredWeight;
use codec::DecodeAll;
use pallet_governance::WeightInfo as _;
use polkadot_sdk::cumulus_pallet_parachain_system::{
  Call, DidSetValidationCode, HostConfiguration, NewValidationCode, PendingUpwardMessages,
  PendingValidationCode, RelayChainStateProof, UnincludedSegment,
};

#[derive(Debug, Clone, PartialEq, Eq)]
struct Opening {
  maturity_due: usize,
  maturity_visits: u32,
  pending_members: usize,
  pending_due: usize,
  did_set_validation_code: bool,
  announced_hrmp_cap: u32,
  unincluded_len: usize,
  pending_ump_count: usize,
  parent_mq_count: u64,
  parent_mq_bytes: u64,
  parachain_storage_key_count: usize,
  parachain_present_parent_bytes: u64,
  parachain_measured_proof_upper: u64,
  rpsr_digest_bytes: usize,
  dmp_bytes: usize,
  relay_proof_bytes: usize,
  context_call_bytes: usize,
  timestamp_call_bytes: usize,
  prepass_call_bytes: usize,
  total_inherent_length_bytes: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum PreworkVerdict {
  /// Even known/declared owners exceed the system quarter on at least one axis.
  RefusedOverQuarter {
    governance_only_excess: [u64; 2],
    known_total_excess: [u64; 2],
  },
  /// Known/declared owners leave arithmetic room below the quarter, but required context/check
  /// owners still lack calibrated RefTime or bounded ProofSize declarations.
  BlockedUnpricedOwners {
    remaining_for_unpriced: Weight,
    max_context_benchmark_excess: [u64; 2],
  },
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PreworkReserveAudit {
  opening: Opening,
  quarter: Weight,
  retained: Weight,
  governance_common: Weight,
  governance_maturity: Weight,
  inherent_bytes_charge: Weight,
  parachain_init_registered_db: Weight,
  context_registered_leaves: Weight,
  context_uncharged_db_and_bounded_proof: Weight,
  parachain_measured_and_digest_proof: Weight,
  known_total: Weight,
  verdict: PreworkVerdict,
}

fn bounded_storage_proof_addition(
  pallet: &[u8],
  storage: &[u8],
  expected_max_size: u32,
  expected_single_value: bool,
) -> u64 {
  let info = runtime_proof_storage_info()
    .into_iter()
    .find(|item| item.pallet_name == pallet && item.storage_name == storage)
    .expect("configured storage metadata must exist");
  assert_eq!(info.max_size, Some(expected_max_size));
  let overhead = if expected_single_value {
    assert_eq!(info.max_values, Some(1));
    495u64
  } else {
    assert_eq!(info.max_values, None);
    2_475u64
  };
  u64::from(expected_max_size) + overhead
}

fn inspect_opening(parent: &Header, inherents: &[crate::UncheckedExtrinsic]) -> Option<Opening> {
  use polkadot_sdk::sp_runtime::traits::ExtrinsicLike;
  let [context_xt, timestamp_xt, prepass_xt] = inherents else {
    return None;
  };
  if !context_xt.is_bare() || !timestamp_xt.is_bare() || !prepass_xt.is_bare() {
    return None;
  }
  let RuntimeCall::ParachainSystem(Call::set_validation_data {
    data,
    inbound_messages_data,
  }) = &context_xt.function
  else {
    return None;
  };
  if !matches!(
    &timestamp_xt.function,
    RuntimeCall::Timestamp(polkadot_sdk::pallet_timestamp::Call::set { .. })
  ) || !matches!(
    &prepass_xt.function,
    RuntimeCall::Actors(pallet_deos_actors::Call::actor_prepass {})
  ) {
    return None;
  }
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
  if relay.read_upgrade_go_ahead_signal().ok()?.is_some() {
    return None;
  }
  let _ = relay.read_upgrade_restriction_signal().ok()?;
  let host_config = relay.read_abridged_host_configuration().ok()?;
  let channels = relay.read_messaging_state_snapshot(&host_config).ok()?;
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
  if maturity_due == 0 {
    return None;
  }
  let maturity_cap = <Runtime as pallet_governance::Config>::MaxMaturingProposalsPerBlock::get();
  let maturity_visits = u32::try_from(maturity_due).ok()?.min(maturity_cap);
  let pending = PendingEnactments::<Runtime>::get();
  let pending_due = pending
    .iter()
    .filter(|touch| {
      Governance::proposal_pending_enactment_at(touch.domain, touch.item_id)
        .is_some_and(|epoch| epoch <= FIRST)
    })
    .count();
  let did_set_validation_code = DidSetValidationCode::<Runtime>::get();
  let announced_hrmp_cap = HostConfiguration::<Runtime>::get()
    .map(|cfg| cfg.hrmp_max_message_num_per_candidate)
    .unwrap_or(0);
  let unincluded_len = UnincludedSegment::<Runtime>::decode_len().unwrap_or(0);
  let pending_ump_count = PendingUpwardMessages::<Runtime>::decode_len().unwrap_or(0);
  if pending_ump_count != 0
    || NewValidationCode::<Runtime>::exists()
    || PendingValidationCode::<Runtime>::decode_len().unwrap_or(0) != 0
  {
    return None;
  }
  let mut parachain_storage_key_count = 0usize;
  let mut parachain_present_parent_bytes = 0u64;
  for info in runtime_proof_storage_info() {
    if info.pallet_name != b"ParachainSystem" {
      continue;
    }
    assert_eq!(info.max_values, Some(1));
    assert_eq!(info.prefix.len(), 32);
    parachain_storage_key_count += 1;
    if let Some(len) = polkadot_sdk::sp_io::storage::read(&info.prefix, &mut [], 0) {
      parachain_present_parent_bytes += u64::from(len);
    }
  }
  // FRAME StorageValue trie-node overhead (495 B per key) plus exact parent value bytes.
  let parachain_measured_proof_upper =
    (parachain_storage_key_count as u64) * 495 + parachain_present_parent_bytes;
  let rpsr_digest_bytes =
    polkadot_sdk::cumulus_primitives_core::rpsr_digest::relay_parent_storage_root_item(
      data.validation_data.relay_parent_storage_root,
      data.validation_data.relay_parent_number,
    )
    .encoded_size();
  let parent_mq = crate::MessageQueue::footprint(AggregateMessageOrigin::Parent).storage;
  let relay_proof_bytes = data.relay_chain_state.encoded_size();
  let context_call_bytes = context_xt.encoded_size();
  let timestamp_call_bytes = timestamp_xt.encoded_size();
  let prepass_call_bytes = prepass_xt.encoded_size();
  // `relay_chain_state` is embedded inside `context_xt`; count `context_call_bytes` once.
  assert!(relay_proof_bytes < context_call_bytes);
  let total_inherent_length_bytes = context_call_bytes + timestamp_call_bytes + prepass_call_bytes;
  Some(Opening {
    maturity_due,
    maturity_visits,
    pending_members: pending.len(),
    pending_due,
    did_set_validation_code,
    announced_hrmp_cap,
    unincluded_len,
    pending_ump_count,
    parent_mq_count: parent_mq.count,
    parent_mq_bytes: parent_mq.size,
    parachain_storage_key_count,
    parachain_present_parent_bytes,
    parachain_measured_proof_upper,
    rpsr_digest_bytes,
    dmp_bytes: body.msg.len(),
    relay_proof_bytes,
    context_call_bytes,
    timestamp_call_bytes,
    prepass_call_bytes,
    total_inherent_length_bytes,
  })
}

fn evaluate_prework_reserve(
  parent: &Header,
  inherents: &[crate::UncheckedExtrinsic],
) -> Option<PreworkReserveAudit> {
  use polkadot_sdk::cumulus_pallet_parachain_system::WeightInfo as _;
  let opening = inspect_opening(parent, inherents)?;
  let db = <Runtime as polkadot_sdk::frame_system::Config>::DbWeight::get();
  let (quarter, _, retained) = first_fixed_screen();
  let pending_cap = <Runtime as pallet_governance::Config>::MaxPendingEnactmentsPerBlock::get();
  let governance_common = W::service_pending_enactments(pending_cap) + W::service_epoch_catch_up();
  // The actual hook adds one explicit scan DB read beyond the generated maturity leaf.
  let governance_maturity = W::service_maturing_proposals(opening.maturity_visits) + db.reads(1);

  // Mandatory bases are already in the retained envelope. Add each inherent's
  // decoding time and full proof length once, including its embedded relay proof.
  let inherent_bytes_charge = [
    opening.context_call_bytes,
    opening.timestamp_call_bytes,
    opening.prepass_call_bytes,
  ]
  .into_iter()
  .map(|len| System::decode_extrinsic_weight(len).saturating_add_proof_size(len as u64))
  .fold(Weight::zero(), |a, b| a + b);
  assert_eq!(
    inherent_bytes_charge.proof_size(),
    opening.total_inherent_length_bytes as u64
  );

  // Exact DB formula registered by `ParachainSystem::on_initialize` (which prepays `on_finalize`
  // DB counts). Upstream registers zero ProofSize and zero non-DB CPU here.
  let h = u64::from(opening.announced_hrmp_cap);
  let init_writes = u64::from(!opening.did_set_validation_code) + 17 + h;
  let parachain_init_registered_db = db.reads_writes(17 + h, init_writes);

  // Exact sub-formulas registered inside `ParachainSystem::set_validation_data` for 1 full DMP
  // and 0 HRMP messages: ConsensusHook (1r), maybe_drop_included_ancestors (2r/1w + 1r/1w if
  // dropping), enqueue_inbound_downward_messages(1), empty HRMP (1r/2w).
  let drop_db = db.reads(1)
    + db.reads_writes(1, 1)
    + if opening.unincluded_len > 0 {
      db.reads_writes(1, 1)
    } else {
      Weight::zero()
    };
  let dmp_leaf = <Runtime as polkadot_sdk::cumulus_pallet_parachain_system::Config>::WeightInfo::enqueue_inbound_downward_messages(1);
  let context_registered_leaves = db.reads(1) + drop_db + dmp_leaf + db.reads_writes(1, 2);

  // Known uncharged DB ops and MaxEncodedLen ProofSize in ConsensusHook / set_validation_data /
  // empty HRMP / MessageQueue::Pages tail read (still excludes relay-proof CPU, MQC byte-hashing
  // CPU, bare admission/check CPU, and Measured-mode ParachainSystem ProofSize).
  let bounded_context_proof =
    bounded_storage_proof_addition(b"AuraExt", b"RelaySlotInfo", 12, true)
      + bounded_storage_proof_addition(b"Aura", b"CurrentSlot", 8, true)
      + bounded_storage_proof_addition(b"ParachainInfo", b"ParachainId", 4, true)
      + bounded_storage_proof_addition(b"MessageQueue", b"Pages", 105_521, false);
  assert_eq!(bounded_context_proof, 507 + 503 + 499 + 107_996);
  // ConsensusHook: 1 extra r + 1 w; set_validation_data body: 4 r + 7 w; empty HRMP: 1 extra w.
  let context_uncharged_db_and_bounded_proof =
    db.reads_writes(5, 9) + Weight::from_parts(0, bounded_context_proof);

  // Parent-bound upper estimate for all Measured-mode `ParachainSystem` StorageValues plus the
  // `rpsr_digest` BlockSize growth (`delta_z`) emitted by `set_validation_data`.
  let parachain_measured_and_digest_proof = Weight::from_parts(
    0,
    opening.parachain_measured_proof_upper + u64::try_from(opening.rpsr_digest_bytes).unwrap(),
  );

  let governance_only_total = retained + governance_common + governance_maturity;
  let known_total = governance_only_total
    + inherent_bytes_charge
    + parachain_init_registered_db
    + context_registered_leaves
    + context_uncharged_db_and_bounded_proof
    + parachain_measured_and_digest_proof;

  let verdict = if known_total.any_gt(quarter) {
    PreworkVerdict::RefusedOverQuarter {
      governance_only_excess: excess(governance_only_total, quarter),
      known_total_excess: excess(known_total, quarter),
    }
  } else {
    let remaining_for_unpriced = quarter.checked_sub(&known_total).unwrap();
    // Compare against the runtime's sole complete `set_validation_data` benchmark.
    let with_max_context = governance_only_total
      + inherent_bytes_charge
      + parachain_init_registered_db
      + MaximumContextMeasuredWeight::get();
    PreworkVerdict::BlockedUnpricedOwners {
      remaining_for_unpriced,
      max_context_benchmark_excess: excess(with_max_context, quarter),
    }
  };

  Some(PreworkReserveAudit {
    opening,
    quarter,
    retained,
    governance_common,
    governance_maturity,
    inherent_bytes_charge,
    parachain_init_registered_db,
    context_registered_leaves,
    context_uncharged_db_and_bounded_proof,
    parachain_measured_and_digest_proof,
    known_total,
    verdict,
  })
}

fn evaluate_author_and_validator(
  storage: Storage,
  parent: &Header,
  data: &InherentData,
) -> (Vec<crate::UncheckedExtrinsic>, PreworkReserveAudit) {
  let mut author = TestExternalities::new(storage.clone());
  assert_eq!(author.backend.root(), parent.state_root());
  let (inherents, from_author) = author.execute_with(|| {
    let built = data.create_extrinsics();
    assert_eq!(built.len(), 3);
    let audit = evaluate_prework_reserve(parent, &built).unwrap();
    (built, audit)
  });
  let mut validator = TestExternalities::new(storage);
  assert_eq!(validator.backend.root(), parent.state_root());
  let wire: Vec<_> = inherents
    .iter()
    .map(|xt| crate::UncheckedExtrinsic::decode_all(&mut xt.encode().as_slice()).unwrap())
    .collect();
  validator.execute_with(|| {
    let from_validator = evaluate_prework_reserve(parent, &wire).unwrap();
    assert_eq!(from_validator, from_author);
    let mut wrong_parent = parent.clone();
    wrong_parent.set_state_root(H256::zero());
    assert_eq!(evaluate_prework_reserve(&wrong_parent, &wire), None);
    let mut swapped = wire.clone();
    swapped.swap(0, 1);
    assert_eq!(evaluate_prework_reserve(parent, &swapped), None);
  });
  assert!(author.overlayed_changes().is_empty() && validator.overlayed_changes().is_empty());
  (inherents, from_author)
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
  let (inherents, audit) = evaluate_author_and_validator(storage.clone(), &parent, &data);

  // Reject a mutated DMP body against the same MQC head on the validator path.
  let changed_body = InboundDownwardMessage {
    sent_at: FIRST,
    msg: VersionedXcm::from(subscription(u64::from(FIRST + 1))).encode(),
  };
  let wrong_mqc = reward_expiry::parent_context(&parent, FIRST, &[changed_body], &mq);
  let changed_wire: Vec<_> = TestExternalities::new(storage.clone()).execute_with(|| {
    wrong_mqc
      .create_extrinsics()
      .into_iter()
      .map(|xt| crate::UncheckedExtrinsic::decode_all(&mut xt.encode().as_slice()).unwrap())
      .collect()
  });
  TestExternalities::new(storage.clone()).execute_with(|| {
    assert_eq!(evaluate_prework_reserve(&parent, &changed_wire), None);
    crate::tests::common::put_pending_upward(vec![vec![1u8; 8]]);
    assert_eq!(evaluate_prework_reserve(&parent, &inherents), None);
  });

  assert_eq!(
    (
      audit.opening.maturity_due,
      audit.opening.maturity_visits,
      audit.opening.pending_members,
      audit.opening.pending_due,
    ),
    (1, 1, 2, 1)
  );
  assert_eq!(
    audit.quarter - audit.retained - audit.governance_common,
    Weight::from_parts(134_738_213_436, 1_014_408)
  );
  assert_eq!(
    audit.governance_maturity,
    Weight::from_parts(72_716_542_580, 706_719)
  );
  assert_eq!(
    audit.quarter - audit.retained - audit.governance_common - audit.governance_maturity,
    Weight::from_parts(62_021_670_856, 307_689)
  );
  let PreworkVerdict::BlockedUnpricedOwners {
    remaining_for_unpriced,
    max_context_benchmark_excess,
  } = audit.verdict
  else {
    panic!("1-visit known/declared items fit arithmetically before unpriced owners");
  };
  assert_eq!(
    (
      audit.opening.parachain_storage_key_count,
      audit.opening.parachain_present_parent_bytes,
      audit.opening.parachain_measured_proof_upper,
      audit.opening.rpsr_digest_bytes,
    ),
    // PendingUpwardMessagesSize adds an eight-byte StorageValue and 495 bytes of trie overhead.
    (32, 1_260, 17_100, 42)
  );
  assert_eq!(
    audit.parachain_measured_and_digest_proof,
    Weight::from_parts(0, 17_142)
  );
  assert_eq!(
    audit.known_total,
    Weight::from_parts(
      442_905_364_252 + audit.inherent_bytes_charge.ref_time(),
      2_449_482
    )
  );
  assert_eq!(
    remaining_for_unpriced,
    Weight::from_parts(
      57_094_635_748 - audit.inherent_bytes_charge.ref_time(),
      171_958
    )
  );
  // Even on 1 maturity visit, substituting the sole existing complete `set_validation_data`
  // benchmark (`MaximumContextMeasuredWeight`) exceeds the system quarter on RefTime.
  assert_eq!(
    max_context_benchmark_excess,
    [143_994_637_144 + audit.inherent_bytes_charge.ref_time(), 0]
  );

  // Separate diagnostic cross-check (NOT a pre-execution credit or calibrated price): confirm our
  // registered ParachainSystem/context DB formulas, `rpsr_digest` BlockSize delta and parent-bound
  // Measured ProofSize upper estimate against actual hook/dispatch execution on block 200001.
  #[cfg(feature = "try-runtime")]
  TestExternalities::new(storage.clone()).execute_with(|| {
    assert_ok!(Governance::try_state(FIRST - 1));
  });
  let (actual_para_init, para_init_raw_proof, para_init_compact_proof) = {
    let mut ext = TestExternalities::new_with_code_and_state(
      &[],
      storage.clone(),
      crate::VERSION.state_version(),
    );
    assert_eq!(ext.backend.root(), parent.state_root());
    let recorder = Recorder::<polkadot_sdk::sp_core::Blake2Hasher>::default();
    ext.register_extension(ProofSizeExt::new(RecordingProofSizeProvider::new(
      recorder.clone(),
    )));
    let weight = ext.execute_with_recorder(recorder.clone(), || {
      <crate::ParachainSystem as Hooks<crate::BlockNumber>>::on_initialize(FIRST)
    });
    let proof = recorder.to_storage_proof();
    let compact = proof
      .to_compact_proof::<polkadot_sdk::sp_core::Blake2Hasher>(*parent.state_root())
      .unwrap()
      .encoded_size();
    (weight, proof.encoded_size(), compact)
  };
  assert_eq!(actual_para_init, audit.parachain_init_registered_db);

  let (actual_context_delta, actual_block_size_delta, context_added_nodes_bytes) = {
    let mut ext =
      TestExternalities::new_with_code_and_state(&[], storage, crate::VERSION.state_version());
    assert_eq!(ext.backend.root(), parent.state_root());
    let recorder = Recorder::<polkadot_sdk::sp_core::Blake2Hasher>::default();
    ext.register_extension(ProofSizeExt::new(RecordingProofSizeProvider::new(
      recorder.clone(),
    )));
    let header = Header::new(
      FIRST,
      Default::default(),
      Default::default(),
      parent.hash(),
      Digest {
        logs: vec![DigestItem::PreRuntime(
          polkadot_sdk::sp_consensus_aura::AURA_ENGINE_ID,
          u64::from(FIRST).encode(),
        )],
      },
    );
    ext.execute_with_recorder(recorder.clone(), || Executive::initialize_block(&header));
    let nodes_before: BTreeSet<Vec<u8>> =
      recorder.to_storage_proof().iter_nodes().cloned().collect();
    let (weight_delta, size_delta) = ext.execute_with_recorder(recorder.clone(), || {
      let w_before = *System::block_weight().get(DispatchClass::Mandatory);
      let s_before = System::block_size();
      assert_ok!(Executive::apply_extrinsic(inherents[0].clone()));
      let w_after = *System::block_weight().get(DispatchClass::Mandatory);
      let s_after = System::block_size();
      (
        w_after.checked_sub(&w_before).unwrap(),
        s_after.checked_sub(s_before).unwrap(),
      )
    });
    let added_bytes: usize = recorder
      .to_storage_proof()
      .iter_nodes()
      .filter(|node| !nodes_before.contains(*node))
      .map(Vec::len)
      .sum();
    (weight_delta, size_delta, added_bytes)
  };
  assert_eq!(
    actual_context_delta,
    frame_overhead(DispatchClass::Mandatory, audit.opening.context_call_bytes)
      + audit.context_registered_leaves
  );
  assert_eq!(
    usize::try_from(actual_block_size_delta).unwrap(),
    audit.opening.context_call_bytes + audit.opening.rpsr_digest_bytes
  );
  assert!(
    u64::try_from(para_init_raw_proof).unwrap()
      < audit.parachain_measured_and_digest_proof.proof_size()
  );
  assert!(
    u64::try_from(context_added_nodes_bytes).unwrap()
      < audit.parachain_measured_and_digest_proof.proof_size()
        + audit.context_uncharged_db_and_bounded_proof.proof_size()
        + audit.context_registered_leaves.proof_size()
  );

  println!(
    "CALENDAR_PREWORK_1VISIT block={FIRST} parent={:?} contextXtHash={:?} opening={:?} retained={:?} govCommon={:?} govMaturity={:?} inherentBytesCharge={:?} paraInitDb={:?} contextRegLeaves={:?} contextUnchargedDbAndBoundedProof={:?} paraMeasuredAndDigestProof={:?} knownTotal={:?} remainingForUnpriced={remaining_for_unpriced:?} maxContextBenchExcess={max_context_benchmark_excess:?} diagParaInitRawProof={para_init_raw_proof} diagParaInitCompactProof={para_init_compact_proof} diagContextAddedNodeBytes={context_added_nodes_bytes} verdict=blocked_unpriced_owners",
    parent.hash(),
    BlakeTwo256::hash(&inherents[0].encode()),
    audit.opening,
    audit.retained,
    audit.governance_common,
    audit.governance_maturity,
    audit.inherent_bytes_charge,
    audit.parachain_init_registered_db,
    audit.context_registered_leaves,
    audit.context_uncharged_db_and_bounded_proof,
    audit.parachain_measured_and_digest_proof,
    audit.known_total,
  );
}

#[test]
fn reachable_two_visit_maturity_block_refuses_the_one_visit_prework_reserve() {
  let signer = Sr25519Keyring::Alice.pair();
  let (storage, parent, mut mq, _) = first_parent_with_extra_head_maturities(&signer, 1);
  let message = InboundDownwardMessage {
    sent_at: FIRST,
    msg: VersionedXcm::from(subscription(u64::from(FIRST))).encode(),
  };
  mq.extend_downward(&message);
  let data = reward_expiry::parent_context(&parent, FIRST, &[message], &mq);
  #[cfg(feature = "try-runtime")]
  TestExternalities::new(storage.clone()).execute_with(|| {
    assert_ok!(Governance::try_state(FIRST - 1));
  });
  let (inherents, audit) = evaluate_author_and_validator(storage, &parent, &data);

  assert_eq!(
    (
      audit.opening.maturity_due,
      audit.opening.maturity_visits,
      audit.opening.pending_members,
      audit.opening.pending_due,
    ),
    (2, 2, 2, 1)
  );
  assert_eq!(
    audit.governance_maturity,
    Weight::from_parts(140_393_093_160, 1_373_087)
  );
  let PreworkVerdict::RefusedOverQuarter {
    governance_only_excess,
    known_total_excess,
  } = audit.verdict
  else {
    panic!("a reachable 2-visit block must not receive the 1-visit reserve");
  };
  // Even with zero context/length/ParachainSystem cost, 2 maturity visits already exceed both axes.
  assert_eq!(governance_only_excess, [5_654_879_724, 358_679]);
  assert_eq!(
    known_total_excess,
    [
      10_581_914_832 + audit.inherent_bytes_charge.ref_time(),
      494_410
    ]
  );

  println!(
    "CALENDAR_PREWORK_2VISIT block={FIRST} parent={:?} contextXtHash={:?} opening={:?} govMaturity={:?} knownTotal={:?} govOnlyExcess={governance_only_excess:?} knownTotalExcess={known_total_excess:?} verdict=refused_over_quarter",
    parent.hash(),
    BlakeTwo256::hash(&inherents[0].encode()),
    audit.opening,
    audit.governance_maturity,
    audit.known_total,
  );
}

#[test]
fn two_visit_full_electorate_maturity_exceeds_quarter_by_db_and_proof_structure() {
  use crate::tests::governance_integration_tests::ordinary_expiry::{
    COHORT, DOMAIN, advance, assert_approved, cast, initialize, submit,
  };
  use pallet_governance::{
    ExpiryArrivalReservations, ParticipationTotalsByAccount, WinningVoteWindows,
  };
  use polkadot_sdk::frame_support::StoragePrefixedMap;

  // Build two reachable ordinary proposals in one maturity bucket with 2 x 256 distinct funded
  // signed-origin Aye voters (zero Passes, zero administrative writes).
  let mut setup = TestExternalities::new(reference_genesis_storage(&[]));
  setup.state_version = crate::VERSION.state_version();
  let (source, parent_storage, parent_root) = setup.execute_with(|| {
    let alice = Sr25519Keyring::Alice.to_account_id();
    initialize(1);
    assert_ok!(Staking::stake(
      RuntimeOrigin::signed(alice.clone()),
      DOMAIN,
      1000
    ));
    let voters: Vec<crate::AccountId> = (0..(2 * COHORT))
      .map(|index| {
        let mut bytes = [0x61; 32];
        bytes[..20].copy_from_slice(b"deos/2visit/voter///");
        bytes[28..].copy_from_slice(&(index as u32).to_le_bytes());
        let voter = crate::AccountId::new(bytes);
        advance(System::block_number() + 1);
        assert_ok!(Balances::transfer_keep_alive(
          RuntimeOrigin::signed(alice.clone()),
          voter.clone().into(),
          2 * crate::EXISTENTIAL_DEPOSIT,
        ));
        assert_ok!(crate::Assets::transfer(
          RuntimeOrigin::signed(alice.clone()),
          DOMAIN,
          voter.clone().into(),
          1100,
        ));
        assert_ok!(Staking::stake(
          RuntimeOrigin::signed(voter.clone()),
          DOMAIN,
          1000
        ));
        voter
      })
      .collect();
    let (first_cohort, second_cohort) = voters.split_at(COHORT);
    submit(&alice, 10);
    submit(&alice, 11);
    let source = Governance::proposal_scheduled_maturity_epoch(DOMAIN, 10).unwrap();
    assert_eq!(
      Governance::proposal_scheduled_maturity_epoch(DOMAIN, 11),
      Some(source)
    );
    cast(10, first_cohort);
    cast(11, second_cohort);
    advance(source - 1);
    assert_eq!(LastProcessedEpoch::<Runtime>::get(), source - 1);
    assert_eq!(
      ProposalMaturityBuckets::<Runtime>::decode_len(source),
      Some(2)
    );
    let root = H256::from_slice(
      polkadot_sdk::sp_io::storage::root(crate::VERSION.state_version()).as_slice(),
    );
    (source, current_top_storage(), root)
  });

  // Fresh backend committed at parent_root with clean Recorder (zero observer contamination).
  let mut ext =
    TestExternalities::new_with_code_and_state(&[], parent_storage, crate::VERSION.state_version());
  assert_eq!(*ext.as_backend().root(), parent_root);
  let recorder = Recorder::<polkadot_sdk::sp_core::Blake2Hasher>::default();
  ext.register_extension(ProofSizeExt::new(RecordingProofSizeProvider::new(
    recorder.clone(),
  )));
  let returned_weight = ext.execute_with_recorder(recorder.clone(), || {
    System::set_block_number(source);
    <Governance as Hooks<crate::BlockNumber>>::on_initialize(source)
  });
  let proof = recorder.to_storage_proof();
  let raw_proof_bytes = proof.encoded_size();
  let compact_proof_bytes = proof
    .to_compact_proof::<polkadot_sdk::sp_core::Blake2Hasher>(parent_root)
    .unwrap()
    .encoded_size();

  // Count distinct touched original keys (reads) and surviving mutated keys (writes).
  let unique_backend_reads = recorder
    .recorded_keys()
    .into_values()
    .map(|keys| keys.len())
    .sum::<usize>();
  let unique_overlay_writes = ext.overlayed_changes().changes().count();
  let part_prefix = ParticipationTotalsByAccount::<Runtime>::final_prefix();
  let win_prefix = WinningVoteWindows::<Runtime>::final_prefix();
  let part_writes = ext
    .overlayed_changes()
    .changes()
    .filter(|(k, _)| k.starts_with(&part_prefix))
    .count();
  let win_writes = ext
    .overlayed_changes()
    .changes()
    .filter(|(k, _)| k.starts_with(&win_prefix))
    .count();
  ext.execute_with(|| {
    assert_approved(10, source);
    assert_approved(11, source);
    assert_eq!(ExpiryArrivalReservations::<Runtime>::get(), (source, 512));
  });
  assert_eq!((part_writes, win_writes), (512, 512));
  assert_eq!(
    (unique_backend_reads, unique_overlay_writes),
    (1_053, 1_055)
  );

  let db = <Runtime as polkadot_sdk::frame_system::Config>::DbWeight::get();
  let (quarter, _, retained) = first_fixed_screen();
  let pending_cap = <Runtime as pallet_governance::Config>::MaxPendingEnactmentsPerBlock::get();
  let phase_room = quarter
    .checked_sub(
      &(retained + W::service_pending_enactments(pending_cap) + W::service_epoch_catch_up()),
    )
    .unwrap();
  assert_eq!(phase_room, Weight::from_parts(134_738_213_436, 1_014_408));

  // Two per-voter maps DB alone (512+512 reads and writes) plus observed unique DB ops.
  let two_maps_db_rt = db.reads_writes(1_024, 1_024).ref_time();
  assert_eq!(two_maps_db_rt, 128_000_000_000);
  let observed_unique_db_rt = db
    .reads_writes(
      u64::try_from(unique_backend_reads).unwrap(),
      u64::try_from(unique_overlay_writes).unwrap(),
    )
    .ref_time();
  assert_eq!(observed_unique_db_rt, 131_825_000_000);
  // Remaining RefTime below phase_room after observed unique DB alone is too small for CPU + context.
  let remaining_after_db_only = phase_room.ref_time().saturating_sub(observed_unique_db_rt);
  assert_eq!(remaining_after_db_only, 2_913_213_436);
  assert!(compact_proof_bytes > 0 && compact_proof_bytes < raw_proof_bytes);

  // MaxEncodedLen ProofSize structural floor for 512 WinningVoteWindows keys alone:
  // even pure trie-depth overhead (512 * 2,475 = 1,267,200 B) exceeds phase_room (1,014,408 B).
  let win_added = bounded_storage_proof_addition(b"Governance", b"WinningVoteWindows", 128, false);
  let part_added =
    bounded_storage_proof_addition(b"Governance", b"ParticipationTotalsByAccount", 84, false);
  // This includes the typed protection ballot's largest encoded option, not only the normalized fixture.
  let votes_added =
    bounded_storage_proof_addition(b"Governance", b"ProposalVotesByItem", 171_574, false);
  assert_eq!(
    (win_added, part_added, votes_added),
    (2_603, 2_559, 174_049)
  );
  assert!(512 * win_added > phase_room.proof_size());
  assert!(512 * 2_475 > phase_room.proof_size());
  assert!(512 * (win_added + part_added) + 2 * votes_added > quarter.proof_size());

  println!(
    "TWO_VISIT_FULL_ELECTORATE source={source} partWrites={part_writes} winWrites={win_writes} uniqueBackendReads={unique_backend_reads} uniqueOverlayWrites={unique_overlay_writes} observedUniqueDbRt={observed_unique_db_rt} phaseRoomRt={} remAfterDbOnly={remaining_after_db_only} returnedWeight={returned_weight:?} melWin512={} melBothMapsPlusVotes={} rawTrieProofB={raw_proof_bytes} compactTrieProofB={compact_proof_bytes}",
    phase_room.ref_time(),
    512 * win_added,
    512 * (win_added + part_added) + 2 * votes_added,
  );
}

#[test]
fn free_retry_slot_does_not_prevent_pending_full_or_expiry_arrival_late_rollback() {
  use crate::tests::governance_integration_tests::ordinary_expiry::{initialize, intent_calls};
  use pallet_governance::{
    ActiveProposals, Event as GovEvent, ExpiryArrivalReservations, FinalizedProposalTouch,
    ProposalCadenceMode, ProposalPayloadKind, ProposalPendingEnactmentAt, ProposalVoteKind,
  };
  use polkadot_sdk::sp_runtime::{FixedU128, traits::Dispatchable};

  // 1) Prepared parent pair with identical approved proposal and completely empty forward retry
  // buckets (source+1..=source+4): PendingEnactments=127 resolves on source, whereas
  // PendingEnactments=128 (unmatured future entries, matching
  // approval_rolls_back_when_global_pending_destination_is_full and assurance .87) and exhausted
  // ExpiryArrivalReservations BOTH roll back late and defer into free source+1.
  let run_prepared = |pending_fill: u32, exhaust_expiry_arrivals: bool| {
    let mut ext = TestExternalities::new(reference_genesis_storage(&[]));
    ext.state_version = crate::VERSION.state_version();
    ext.execute_with(|| {
      let alice = Sr25519Keyring::Alice.to_account_id();
      let bob = Sr25519Keyring::Bob.to_account_id();
      initialize(1);
      assert_ok!(Staking::stake(
        RuntimeOrigin::signed(alice.clone()),
        DOMAIN,
        1000
      ));
      assert_ok!(Balances::transfer_keep_alive(
        RuntimeOrigin::signed(alice.clone()),
        bob.clone().into(),
        10 * crate::EXISTENTIAL_DEPOSIT,
      ));
      assert_ok!(crate::Assets::transfer(
        RuntimeOrigin::signed(alice.clone()),
        DOMAIN,
        bob.clone().into(),
        1100,
      ));
      assert_ok!(Staking::stake(
        RuntimeOrigin::signed(bob.clone()),
        DOMAIN,
        1000
      ));
      let duration = ProposalLeadInPeriod::get() + ProposalVotingPeriod::get();
      let source = 200_005u32;
      System::set_block_number(source - duration);
      submit(&alice, 10);
      assert_eq!(
        Governance::proposal_scheduled_maturity_epoch(DOMAIN, 10),
        Some(source)
      );
      System::set_block_number(source - ProposalVotingPeriod::get() + 1);
      assert_ok!(Governance::cast_vote(
        RuntimeOrigin::signed(bob.clone()),
        DOMAIN,
        10,
        ProposalVoteKind::Aye,
      ));

      let future_due = source + 10_000;
      let members: Vec<_> = (0..pending_fill)
        .map(|i| {
          ProposalPendingEnactmentAt::<Runtime>::insert(DOMAIN, 9_000 + i, future_due);
          FinalizedProposalTouch {
            domain: DOMAIN,
            item_id: 9_000 + i,
          }
        })
        .collect();
      PendingEnactments::<Runtime>::put(BoundedVec::try_from(members).unwrap());
      for offset in 1..=4u32 {
        assert!(ProposalMaturityBuckets::<Runtime>::get(source + offset).is_empty());
      }
      if exhaust_expiry_arrivals {
        let cap = <Runtime as pallet_governance::Config>::MaxExpiringAccountsPerBlock::get();
        ExpiryArrivalReservations::<Runtime>::put((source, cap));
      }

      LastProcessedEpoch::<Runtime>::put(source - 1);
      CurrentEpochServicePhase::<Runtime>::put(EpochServicePhase::Maturing);
      System::set_block_number(source);
      System::reset_events();
      let _ = <Governance as Hooks<crate::BlockNumber>>::on_initialize(source);
      (
        Governance::finalized_proposal_outcome(DOMAIN, 10).is_some(),
        ActiveProposals::<Runtime>::contains_key(DOMAIN, 10),
        Governance::proposal_scheduled_maturity_epoch(DOMAIN, 10),
        Staking::governance_participation_coefficient(DOMAIN, &bob),
        System::events().iter().any(|r| {
          matches!(
            r.event,
            RuntimeEvent::Governance(GovEvent::ProposalAutoFinalizationDeferred {
              domain: DOMAIN,
              item_id: 10,
              rescheduled: true,
              ..
            })
          )
        }),
      )
    })
  };

  assert_eq!(
    run_prepared(127, false),
    (
      true,
      false,
      None,
      Some(FixedU128::from_rational(1u128, 12u128)),
      false
    )
  );
  assert_eq!(
    run_prepared(128, false),
    (
      false,
      true,
      Some(200_006),
      Some(FixedU128::from_inner(0)),
      true
    )
  );
  assert_eq!(
    run_prepared(0, true),
    (
      false,
      true,
      Some(200_006),
      Some(FixedU128::from_inner(0)),
      true
    )
  );

  // 2) Signed reachability from fresh genesis (separate from prepared parent): 128 ordinary signed
  // Intent proposals fill PendingEnactments to 128/128 well within ProposalEnactmentDelay (43,200),
  // causing the 129th signed approved proposal to roll back late despite empty forward retry slots.
  let mut ext = TestExternalities::new(reference_genesis_storage(&[]));
  ext.state_version = crate::VERSION.state_version();
  ext.execute_with(|| {
    let alice = Sr25519Keyring::Alice.to_account_id();
    initialize(1);
    assert_ok!(Staking::stake(
      RuntimeOrigin::signed(alice.clone()),
      DOMAIN,
      1000
    ));
    let mut authors = vec![alice.clone()];
    for i in 0..10usize {
      let mut raw = [0u8; 32];
      raw[..20].copy_from_slice(b"deos/reg/pendfull///");
      raw[24..].copy_from_slice(&(i as u64).to_le_bytes());
      let peer = crate::AccountId::from(raw);
      assert_ok!(Balances::transfer_keep_alive(
        RuntimeOrigin::signed(alice.clone()),
        peer.clone().into(),
        250 * crate::EXISTENTIAL_DEPOSIT,
      ));
      assert_ok!(crate::Assets::transfer(
        RuntimeOrigin::signed(alice.clone()),
        DOMAIN,
        peer.clone().into(),
        1100,
      ));
      assert_ok!(Staking::stake(
        RuntimeOrigin::signed(peer.clone()),
        DOMAIN,
        1000
      ));
      authors.push(peer);
    }
    let duration = ProposalLeadInPeriod::get() + ProposalVotingPeriod::get();
    let (shared_hash, [shared_note, shared_witness, _]) = intent_calls(1);
    assert_ok!(shared_note.dispatch(RuntimeOrigin::signed(alice.clone())));
    let base = 200_000u32;
    LastProcessedEpoch::<Runtime>::put(base);
    CurrentEpochServicePhase::<Runtime>::put(EpochServicePhase::Maturing);

    let mut clock = base;
    for wave in 0..2u32 {
      let wave_base = base + wave * 700;
      let start_k = wave * 64;
      for k in start_k..(start_k + 64) {
        let id = k + 1;
        let due = wave_base + (k - start_k + 1) * 10;
        let author = &authors[(k as usize) % authors.len()];
        System::set_block_number(due - duration);
        let _ = shared_witness
          .clone()
          .dispatch(RuntimeOrigin::signed(author.clone()));
        assert_ok!(Governance::submit_signed_proposal(
          RuntimeOrigin::signed(author.clone()),
          DOMAIN,
          id,
          ProposalCadenceMode::Ordinary,
          ProposalPayloadKind::Intent,
          shared_hash,
        ));
        System::set_block_number(due - ProposalVotingPeriod::get() + 1);
        assert_ok!(Governance::cast_vote(
          RuntimeOrigin::signed(alice.clone()),
          DOMAIN,
          id,
          ProposalVoteKind::Aye,
        ));
      }
      let target_pending = ((wave + 1) * 64) as usize;
      let wave_limit = wave_base + 900;
      while PendingEnactments::<Runtime>::decode_len().unwrap_or(0) < target_pending
        && clock < wave_limit
      {
        clock += 1;
        System::set_block_number(clock);
        let _ = <Governance as Hooks<crate::BlockNumber>>::on_initialize(clock);
      }
      assert_eq!(
        PendingEnactments::<Runtime>::decode_len(),
        Some(target_pending)
      );
    }
    assert_eq!(PendingEnactments::<Runtime>::decode_len(), Some(128));
    assert!(ActiveProposals::<Runtime>::iter().next().is_none());

    let due_129 = clock + 10; // strictly ahead of clock and LastProcessedEpoch, << 43,200 delay
    System::set_block_number(due_129 - duration);
    let _ = shared_witness
      .clone()
      .dispatch(RuntimeOrigin::signed(authors[0].clone()));
    assert_ok!(Governance::submit_signed_proposal(
      RuntimeOrigin::signed(authors[0].clone()),
      DOMAIN,
      129,
      ProposalCadenceMode::Ordinary,
      ProposalPayloadKind::Intent,
      shared_hash,
    ));
    System::set_block_number(due_129 - ProposalVotingPeriod::get() + 1);
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(alice.clone()),
      DOMAIN,
      129,
      ProposalVoteKind::Aye,
    ));
    for offset in 1..=4u32 {
      assert!(ProposalMaturityBuckets::<Runtime>::get(due_129 + offset).is_empty());
    }
    let due_limit = due_129 + 300;
    while Governance::proposal_scheduled_maturity_epoch(DOMAIN, 129) == Some(due_129)
      && clock < due_limit
    {
      clock += 1;
      System::set_block_number(clock);
      let _ = <Governance as Hooks<crate::BlockNumber>>::on_initialize(clock);
    }
    assert!(ActiveProposals::<Runtime>::contains_key(DOMAIN, 129));
    assert!(Governance::finalized_proposal_outcome(DOMAIN, 129).is_none());
    assert_eq!(
      Governance::proposal_scheduled_maturity_epoch(DOMAIN, 129),
      Some(due_129 + 1)
    );
  });
}

#[test]
fn pending_enactment_cursor_skip_and_terminal_bucket_full_prevent_slot_release_at_due() {
  use crate::{
    configs::governance_config::RuntimeProposalPayloadExecutor,
    tests::governance_integration_tests::ordinary_expiry::initialize,
  };
  use pallet_governance::{
    ActiveProposals, FinalizedProposalOutcome, FinalizedProposalRecord, FinalizedProposalTouch,
    FinalizedProposals, PendingEnactmentCursor, ProposalApproval, ProposalCadenceMode,
    ProposalEnactmentOutcome, ProposalMetadata, ProposalMetadataByItem,
    ProposalPayloadExecutor as _, ProposalPayloadKind, ProposalPendingEnactmentAt,
    ProposalVoteKind,
  };

  let mut ext = TestExternalities::new(reference_genesis_storage(&[]));
  ext.state_version = crate::VERSION.state_version();
  ext.execute_with(|| {
    let alice = Sr25519Keyring::Alice.to_account_id();
    initialize(1);
    assert_ok!(Staking::stake(
      RuntimeOrigin::signed(alice.clone()),
      DOMAIN,
      1000
    ));
    let delay = ProposalEnactmentDelay::get();
    let duration = ProposalLeadInPeriod::get() + ProposalVotingPeriod::get();
    let cap = <Runtime as pallet_governance::Config>::MaxPendingEnactments::get();
    let per_block = <Runtime as pallet_governance::Config>::MaxPendingEnactmentsPerBlock::get();
    let sweep_bound = cap.div_ceil(per_block) - 1;
    assert_eq!((cap, per_block, sweep_bound), (128, 4, 31));

    // 1) Cursor-skip boundary: predecessor 5_003 at index 3 of a full 128-member PendingEnactments
    // first becomes due at p_prev_due while PendingEnactmentCursor = 4 (distance 127).
    let p_prev_due = 243_205u32;
    let dummy_hash = crate::Hash::repeat_byte(9);
    let members: Vec<_> = (0..cap)
      .map(|i| {
        let item_id = 5_000 + i;
        let due = if i == 3 { p_prev_due } else { 250_000 };
        ProposalPendingEnactmentAt::<Runtime>::insert(DOMAIN, item_id, due);
        ProposalMetadataByItem::<Runtime>::insert(
          DOMAIN,
          item_id,
          ProposalMetadata {
            cadence_mode: ProposalCadenceMode::Ordinary,
            payload_kind: ProposalPayloadKind::Intent,
            payload_hash: dummy_hash,
          },
        );
        FinalizedProposals::<Runtime>::insert(
          DOMAIN,
          item_id,
          FinalizedProposalRecord {
            outcome: FinalizedProposalOutcome::Approved {
              approval: ProposalApproval {
                approved_epoch: due - delay,
                winner_count: 1,
              },
              enactment: ProposalEnactmentOutcome::NotAttempted,
            },
            execution_detail: None,
          },
        );
        FinalizedProposalTouch {
          domain: DOMAIN,
          item_id,
        }
      })
      .collect();
    PendingEnactments::<Runtime>::put(BoundedVec::try_from(members).unwrap());
    PendingEnactmentCursor::<Runtime>::put(4);

    // Successor 10 maturing at exact p_prev_due is blocked because cursor visits 4..=7 and skips 3!
    System::set_block_number(p_prev_due - duration);
    submit(&alice, 10);
    System::set_block_number(p_prev_due - ProposalVotingPeriod::get() + 1);
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(alice.clone()),
      DOMAIN,
      10,
      ProposalVoteKind::Aye,
    ));

    // Successor 11 maturing at p_prev_due + 31 (exact round-robin sweep bound):
    let safe_due = p_prev_due + sweep_bound;
    System::set_block_number(safe_due - duration);
    submit(&alice, 11);
    System::set_block_number(safe_due - ProposalVotingPeriod::get() + 1);
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(alice.clone()),
      DOMAIN,
      11,
      ProposalVoteKind::Aye,
    ));

    LastProcessedEpoch::<Runtime>::put(p_prev_due - 1);
    CurrentEpochServicePhase::<Runtime>::put(EpochServicePhase::Maturing);
    System::set_block_number(p_prev_due);
    let _ = <Governance as Hooks<crate::BlockNumber>>::on_initialize(p_prev_due);
    assert_eq!(PendingEnactments::<Runtime>::decode_len(), Some(128));
    assert!(ProposalPendingEnactmentAt::<Runtime>::contains_key(
      DOMAIN, 5_003
    ));
    assert!(ActiveProposals::<Runtime>::contains_key(DOMAIN, 10));
    assert_eq!(
      Governance::proposal_scheduled_maturity_epoch(DOMAIN, 10),
      Some(p_prev_due + 1)
    );

    // Clear rolled-back item 10 so we observe exact release of 5_003 on p_prev_due + 31 and clean
    // resolution of item 11 on that same block (service_pending_enactments runs before maturity).
    assert_ok!(Governance::reject_proposal(
      RuntimeOrigin::root(),
      DOMAIN,
      10
    ));
    let mut freed_at = None;
    for b in (p_prev_due + 1)..=safe_due {
      System::set_block_number(b);
      LastProcessedEpoch::<Runtime>::put(b - 1);
      CurrentEpochServicePhase::<Runtime>::put(EpochServicePhase::Maturing);
      let _ = <Governance as Hooks<crate::BlockNumber>>::on_initialize(b);
      if freed_at.is_none() && !ProposalPendingEnactmentAt::<Runtime>::contains_key(DOMAIN, 5_003) {
        freed_at = Some(b);
      }
    }
    assert_eq!(freed_at, Some(safe_due));
    assert!(!ActiveProposals::<Runtime>::contains_key(DOMAIN, 11));
    assert_eq!(
      Governance::proposal_pending_enactment_at(DOMAIN, 11),
      Some(safe_due + delay)
    );

    // 2) Prepared state: full FinalizedProposalOutcomeExpiryBuckets[due + 16] (1,024) causes
    // maybe_execute_proposal_payload to roll back on visit, leaving PendingEnactments unreleased.
    let block_b = 250_000u32;
    let full_term: BoundedVec<
      _,
      <Runtime as pallet_governance::Config>::MaxFinalizedProposalOutcomesPerEpoch,
    > = BoundedVec::try_from(
      (0..1_024u32)
        .map(|j| FinalizedProposalTouch {
          domain: DOMAIN,
          item_id: 80_000 + j,
        })
        .collect::<Vec<_>>(),
    )
    .unwrap();
    FinalizedProposalOutcomeExpiryBuckets::<Runtime>::insert(block_b + 16, full_term);
    PendingEnactmentCursor::<Runtime>::put(0);
    let len_before = PendingEnactments::<Runtime>::decode_len().unwrap();
    System::set_block_number(block_b);
    let _ = <Governance as Hooks<crate::BlockNumber>>::on_initialize(block_b);
    assert_eq!(PendingEnactments::<Runtime>::decode_len(), Some(len_before));
    assert!(ProposalPendingEnactmentAt::<Runtime>::contains_key(
      DOMAIN, 5_000
    ));

    // Fresh-genesis exclusion invariants: service_pending_enactments runs first in on_initialize(B)
    // adding <= 4 << 1,024 to empty B + 16, and all 3 executable payload kinds return can_execute=true
    // (the 2 advisory kinds unconditionally finalize and release).
    for kind in [
      ProposalPayloadKind::L1RootAction,
      ProposalPayloadKind::L2TreasurySpend,
      ProposalPayloadKind::L2ParameterChange,
    ] {
      assert!(RuntimeProposalPayloadExecutor::can_execute(kind));
    }
    assert_eq!(
      <Runtime as pallet_governance::Config>::MaxFinalizedProposalOutcomesPerEpoch::get(),
      1_024
    );
  });
}

#[test]
fn veto_cancellation_writes_terminal_history_without_touching_expiry_buckets_while_stock_reward512_exceeds_quarter_proof()
 {
  use crate::tests::governance_integration_tests::ordinary_expiry::initialize;
  use pallet_governance::{
    FinalizedProposalIdsByDomain, FinalizedProposals, ParticipationTotalsByAccount,
    ProposalVoteKind,
  };
  const VETO_ID: u32 = primitives::ecosystem::protocol_tokens::VETO_ASSET_ID;

  let mut ext = TestExternalities::new(reference_genesis_storage(&[]));
  ext.state_version = crate::VERSION.state_version();
  ext.execute_with(|| {
    let alice = Sr25519Keyring::Alice.to_account_id();
    let bob = Sr25519Keyring::Bob.to_account_id();
    initialize(1);
    assert_ok!(Staking::stake(
      RuntimeOrigin::signed(alice.clone()),
      DOMAIN,
      1000
    ));
    assert_ok!(Balances::transfer_keep_alive(
      RuntimeOrigin::signed(alice.clone()),
      bob.clone().into(),
      50 * crate::EXISTENTIAL_DEPOSIT,
    ));
    assert_ok!(
      <crate::Assets as polkadot_sdk::frame_support::traits::fungibles::Mutate<
        crate::AccountId,
      >>::mint_into(VETO_ID, &bob, 100)
    );

    // Strictly monotonic block order: submit at block 10, Veto-cancel at block 11, verify deletion at 11+16=27.
    System::set_block_number(10);
    submit(&alice, 42);
    System::set_block_number(11);
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(bob.clone()),
      DOMAIN,
      42,
      ProposalVoteKind::Veto,
    ));
    // Veto publishes terminal history (+16) and updates ParticipationTotalsByAccount,
    // WITHOUT writing ExpiryBuckets (+3)!
    assert!(FinalizedProposals::<Runtime>::contains_key(DOMAIN, 42));
    assert!(FinalizedProposalIdsByDomain::<Runtime>::get(DOMAIN).contains(&42));
    assert_eq!(
      FinalizedProposalOutcomeExpiryBuckets::<Runtime>::get(27).len(),
      1
    );
    assert_eq!(
      ParticipationTotalsByAccount::<Runtime>::get(DOMAIN, &bob).winning_participations,
      1
    );
    assert!(ExpiryBuckets::<Runtime>::get(14).is_empty());

    // Advance naturally to 11 + 16 = 27 -> stock cleanup deletes ID 42 from both finalized surfaces.
    LastProcessedEpoch::<Runtime>::put(11);
    CurrentEpochServicePhase::<Runtime>::put(EpochServicePhase::Maturing);
    for b in 12..=30u32 {
      System::set_block_number(b);
      let _ = <Governance as Hooks<crate::BlockNumber>>::on_initialize(b);
    }
    assert!(!FinalizedProposals::<Runtime>::contains_key(DOMAIN, 42));
    assert!(!FinalizedProposalIdsByDomain::<Runtime>::get(DOMAIN).contains(&42));

    // Under stock old MQ [350B ps, 875_000 B] and unchanged MaxExpiringAccountsPerBlock = 512,
    // installed service_expiring_accounts(512) alone exceeds phase_room on ProofSize by +358,679 B!
    let (quarter, _, retained) = first_fixed_screen();
    let pending_cap = <Runtime as pallet_governance::Config>::MaxPendingEnactmentsPerBlock::get();
    let phase_room = quarter
      .checked_sub(
        &(retained + W::service_pending_enactments(pending_cap) + W::service_epoch_catch_up()),
      )
      .unwrap();
    assert_eq!(phase_room, Weight::from_parts(134_738_213_436, 1_014_408));
    let reward_512 = W::service_expiring_accounts(512);
    assert_eq!(reward_512.proof_size(), 1_373_087);
    assert_eq!(reward_512.proof_size() - phase_room.proof_size(), 358_679);
  });
}

#[test]
fn admin_512_expiry_bucket_and_stock_vs_128_service_weight_coupling() {
  use crate::tests::governance_integration_tests::ordinary_expiry::initialize;
  use pallet_governance::{Error as GovError, Event as GovEvent, WinningVoteWindows};
  use polkadot_sdk::frame_support::assert_noop;

  let mut ext = TestExternalities::new(reference_genesis_storage(&[]));
  ext.state_version = crate::VERSION.state_version();
  ext.execute_with(|| {
    initialize(1);
    let record_block = 200_005u32;
    let due_epoch = 200_008u32;
    System::set_block_number(record_block);
    let accounts: Vec<_> = (0..512usize)
      .map(|i| {
        let mut raw = [0u8; 32];
        raw[..20].copy_from_slice(b"deos/reg/adm512/////");
        raw[24..].copy_from_slice(&(i as u64).to_le_bytes());
        crate::AccountId::from(raw)
      })
      .collect();
    // 2 legal administrative record_winning_vote_batch calls (256 + 256 = 512) saturate arrival_cap = 512;
    // the 513th arrival is refused with ExpiryArrivalBudgetExhausted.
    for (half, chunk) in accounts.chunks(256).enumerate() {
      let bounded: BoundedVec<
        _,
        <Runtime as pallet_governance::Config>::MaxWinningVoteAccountsPerCall,
      > = BoundedVec::try_from(chunk.to_vec()).unwrap();
      assert_ok!(Governance::record_winning_vote_batch(
        RuntimeOrigin::root(),
        DOMAIN,
        75_000 + half as u32,
        bounded,
      ));
    }
    assert_eq!(ExpiryBuckets::<Runtime>::get(due_epoch).len(), 512);
    let extra = BoundedVec::try_from(vec![Sr25519Keyring::Alice.to_account_id()]).unwrap();
    assert_noop!(
      Governance::record_winning_vote_batch(RuntimeOrigin::root(), DOMAIN, 75_002, extra),
      GovError::<Runtime>::ExpiryArrivalBudgetExhausted
    );

    // Stock 0.7.29 couples service_limit to arrival_cap (512), draining all 512 in exact FIFO order in 1 block.
    LastProcessedEpoch::<Runtime>::put(due_epoch - 1);
    CurrentEpochServicePhase::<Runtime>::put(EpochServicePhase::Maturing);
    System::set_block_number(due_epoch);
    System::reset_events();
    let _ = <Governance as Hooks<crate::BlockNumber>>::on_initialize(due_epoch);
    assert!(ExpiryBuckets::<Runtime>::get(due_epoch).is_empty());
    assert_eq!(LastProcessedEpoch::<Runtime>::get(), due_epoch);
    let evicted: Vec<_> = System::events()
      .into_iter()
      .filter_map(|r| match r.event {
        RuntimeEvent::Governance(GovEvent::WinningVoteWindowEvicted {
          domain: DOMAIN,
          account,
          epoch,
        }) => {
          assert_eq!(epoch, due_epoch);
          Some(account)
        }
        _ => None,
      })
      .collect();
    assert_eq!(evicted, accounts);
    for acc in &accounts {
      assert!(WinningVoteWindows::<Runtime>::get(DOMAIN, acc).is_none());
    }

    // Weight comparison: decoupling service_limit to 128 saves 999,552 B ProofSize and 53.49B ps RefTime
    // while keeping ExpiryBuckets storage MEL at 39,361 B (1,024 capacity).
    let stock_512 = W::service_expiring_accounts(512);
    let slice_128 = W::service_expiring_accounts(128);
    assert_eq!(
      (stock_512.proof_size(), slice_128.proof_size()),
      (1_373_087, 373_535)
    );
    assert_eq!(stock_512.proof_size() - slice_128.proof_size(), 999_552);
    assert_eq!(stock_512.ref_time() - slice_128.ref_time(), 53_492_763_264);
    assert_eq!(
      bounded_storage_proof_addition(b"Governance", b"ExpiryBuckets", 36_886, false),
      39_361
    );
  });
}

#[test]
fn stock_admin_record_winning_vote_lacks_target_epoch_guard_and_shifts_rolling_window_on_delay() {
  use crate::tests::governance_integration_tests::ordinary_expiry::initialize;
  use pallet_governance::{ParticipationTotalsByAccount, WinningVoteWindows};

  let mut ext = TestExternalities::new(reference_genesis_storage(&[]));
  ext.state_version = crate::VERSION.state_version();
  ext.execute_with(|| {
    initialize(1);
    let alice = Sr25519Keyring::Alice.to_account_id();
    let bob = Sr25519Keyring::Bob.to_account_id();
    let charlie = Sr25519Keyring::Charlie.to_account_id();

    // Stock 0.7.29 has no target-epoch admission guard on record_winning_vote:
    // in strictly monotonic block order, 1-account Root records write directly into:
    // - ExpiryBuckets[200_005] (%5==0 maturity lane, called at 200_002),
    // - ExpiryBuckets[200_006] (%5==1 idle lane, called at 200_003),
    // - ExpiryBuckets[200_007] (%5==2 admin lane, called at 200_004: +2-block retry vs 200_002),
    // - ExpiryBuckets[200_009] (%5==4 idle lane, called at 200_006).
    let dave = Sr25519Keyring::Dave.to_account_id();
    for (record_block, due_epoch, item_id, who) in [
      (200_002u32, 200_005u32, 85_001u32, alice.clone()),
      (200_003u32, 200_006u32, 85_002u32, bob.clone()),
      (200_004u32, 200_007u32, 85_004u32, dave.clone()),
      (200_006u32, 200_009u32, 85_003u32, charlie.clone()),
    ] {
      System::set_block_number(record_block);
      assert_ok!(Governance::record_winning_vote(
        RuntimeOrigin::root(),
        DOMAIN,
        item_id,
        who,
      ));
      assert_eq!(ExpiryBuckets::<Runtime>::get(due_epoch).len(), 1);
    }

    // Retrying a Root record 2 blocks later (200_002 -> 200_004) gives identical lifetime GovXP counters
    // (ParticipationTotalsByAccount) but shifts the 3-block rolling WinningVoteWindows window
    // from [200_002..=200_004] to [200_004..=200_006] (expiry 200_005 -> 200_007).
    let alice_win = WinningVoteWindows::<Runtime>::get(DOMAIN, &alice).unwrap();
    let dave_win = WinningVoteWindows::<Runtime>::get(DOMAIN, &dave).unwrap();
    assert_eq!(
      (alice_win.last_epoch, dave_win.last_epoch),
      (200_002, 200_004)
    );
    assert_eq!(
      ParticipationTotalsByAccount::<Runtime>::get(DOMAIN, &alice).winning_participations,
      ParticipationTotalsByAccount::<Runtime>::get(DOMAIN, &dave).winning_participations
    );
  });
}

#[test]
fn stock_immediate_urgent_pass_leaks_stale_maturity_touch_and_requeue_collides_with_expiry() {
  use crate::configs::governance_config::{
    ProposalLeadInPeriod, ProposalUrgentVotingPeriod, ProposalVotingPeriod,
    StrategicRuntimeUpgradePayload,
  };
  use crate::tests::governance_integration_tests::ordinary_expiry::{initialize, intent_calls};
  use pallet_governance::{
    ActiveProposals, FinalizedProposalOutcome, FinalizedProposalOutcomeExpiryBuckets,
    FinalizedProposals, PendingEnactments, ProposalCadenceMode, ProposalMaturityBuckets,
    ProposalPayloadKind, ProposalVoteKind,
  };
  use polkadot_sdk::sp_runtime::traits::Dispatchable;

  let duration = ProposalLeadInPeriod::get() + ProposalVotingPeriod::get();
  let urgent_period = ProposalUrgentVotingPeriod::get();
  let veto_id = primitives::ecosystem::protocol_tokens::VETO_ASSET_ID;

  let mut ext = TestExternalities::new(reference_genesis_storage(&[]));
  ext.state_version = crate::VERSION.state_version();
  ext.execute_with(|| {
    let alice = Sr25519Keyring::Alice.to_account_id();
    let bob = Sr25519Keyring::Bob.to_account_id();
    initialize(1);
    assert_ok!(crate::Staking::stake(
      RuntimeOrigin::signed(alice.clone()),
      DOMAIN,
      1000
    ));
    assert_ok!(Balances::transfer_keep_alive(
      RuntimeOrigin::signed(alice.clone()),
      bob.clone().into(),
      50 * crate::EXISTENTIAL_DEPOSIT,
    ));
    assert_ok!(
      <crate::Assets as polkadot_sdk::frame_support::traits::fungibles::Mutate<
        crate::AccountId,
      >>::mint_into(veto_id, &bob, 100)
    );

    // 1) Stock immediate unanimous Pass on Protocol + L1RootAction:
    //    writes 0 ExpiryBuckets entries and executes immediately without PendingEnactments,
    //    BUT authorize_urgent_fast_track leaks 1 stale maturity touch into ProposalMaturityBuckets[urgent_close] (%5 == 1)!
    let due_u = 250_005u32;
    let submit_u = due_u - duration;
    System::set_block_number(submit_u);
    let upgrade_bytes = StrategicRuntimeUpgradePayload {
      code_hash: crate::Hash::repeat_byte(88),
    }
    .encode();
    let upgrade_hash =
      <crate::Runtime as polkadot_sdk::frame_system::Config>::Hashing::hash(&upgrade_bytes);
    assert_ok!(crate::Preimage::note_preimage(
      RuntimeOrigin::signed(alice.clone()),
      upgrade_bytes.clone(),
    ));
    assert_ok!(Governance::prepare_payload_admission_witness(
      RuntimeOrigin::signed(alice.clone()),
      DOMAIN,
      ProposalPayloadKind::L1RootAction,
      upgrade_hash,
      upgrade_bytes.try_into().unwrap(),
    ));
    assert_ok!(Governance::submit_signed_proposal(
      RuntimeOrigin::signed(alice.clone()),
      DOMAIN,
      91,
      ProposalCadenceMode::Ordinary,
      ProposalPayloadKind::L1RootAction,
      upgrade_hash,
    ));
    let vote_block = submit_u + 1;
    let urgent_close = vote_block + urgent_period;
    assert_eq!(
      Governance::proposal_scheduled_maturity_epoch(DOMAIN, 91),
      Some(due_u)
    );
    assert_eq!(urgent_close % 5, 1);
    System::set_block_number(vote_block);
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(bob.clone()),
      DOMAIN,
      91,
      ProposalVoteKind::Pass,
    ));
    assert!(ExpiryBuckets::<Runtime>::get(vote_block + 3).is_empty());
    assert!(!ActiveProposals::<Runtime>::contains_key(DOMAIN, 91));
    assert!(PendingEnactments::<Runtime>::get().is_empty());
    assert!(matches!(
      FinalizedProposals::<Runtime>::get(DOMAIN, 91).map(|r| r.outcome),
      Some(FinalizedProposalOutcome::Approved { .. })
    ));
    assert_eq!(
      FinalizedProposalOutcomeExpiryBuckets::<Runtime>::get(vote_block + 16).len(),
      1
    );
    assert_eq!(
      Governance::proposal_scheduled_maturity_epoch(DOMAIN, 91),
      None
    );
    assert!(ProposalMaturityBuckets::<Runtime>::get(due_u).is_empty());
    let stale = ProposalMaturityBuckets::<Runtime>::get(urgent_close);
    assert_eq!(stale.len(), 1);
    assert_eq!((stale[0].domain, stale[0].item_id), (DOMAIN, 91));

    // 2) Reverse-order & manual bypass in stock 0.7.29:
    //    admin record accepted into ExpiryBuckets[200_007], then requeue moves maturity directly onto 200_007!
    let (hash, [note, _, _]) = intent_calls(1);
    assert_ok!(note.dispatch(RuntimeOrigin::signed(alice.clone())));
    let payload = <crate::Preimage as polkadot_sdk::frame_support::traits::PreimageProvider<
      crate::Hash,
    >>::get_preimage(&hash)
    .unwrap();
    System::set_block_number(200_005 - duration);
    assert_ok!(Governance::prepare_payload_admission_witness(
      RuntimeOrigin::signed(alice.clone()),
      DOMAIN,
      ProposalPayloadKind::Intent,
      hash,
      payload.try_into().unwrap(),
    ));
    assert_ok!(Governance::submit_signed_proposal(
      RuntimeOrigin::signed(alice.clone()),
      DOMAIN,
      92,
      ProposalCadenceMode::Ordinary,
      ProposalPayloadKind::Intent,
      hash,
    ));
    System::set_block_number(200_004);
    assert_ok!(Governance::record_winning_vote(
      RuntimeOrigin::root(),
      DOMAIN,
      86_001,
      alice.clone(),
    ));
    assert_eq!(ExpiryBuckets::<Runtime>::get(200_007).len(), 1);
    System::set_block_number(200_006);
    assert_ok!(Governance::requeue_proposal_for_auto_finalization(
      RuntimeOrigin::root(),
      DOMAIN,
      92,
    ));
    assert_eq!(
      Governance::proposal_scheduled_maturity_epoch(DOMAIN, 92),
      Some(200_007)
    );
    assert!(ProposalMaturityBuckets::<Runtime>::get(200_005).is_empty());
    let moved = ProposalMaturityBuckets::<Runtime>::get(200_007);
    assert_eq!(moved.len(), 1);
    assert_eq!((moved[0].domain, moved[0].item_id), (DOMAIN, 92));
    assert_eq!(ExpiryBuckets::<Runtime>::get(200_007).len(), 1);
  });
}

#[test]
fn stock_direct_record_winning_vote_batch_on_active_proposal_id_poisons_maturity_and_blocks_same_id_split()
 {
  use crate::configs::governance_config::{ProposalLeadInPeriod, ProposalVotingPeriod};
  use crate::tests::governance_integration_tests::ordinary_expiry::{initialize, intent_calls};
  use pallet_governance::{
    ActiveProposals, Error as GovError, Event as GovEvent, FinalizedProposals, ProposalCadenceMode,
    ProposalPayloadKind, ProposalVoteKind,
  };
  use polkadot_sdk::{frame_support::assert_noop, sp_runtime::traits::Dispatchable};

  let lead_in = ProposalLeadInPeriod::get();
  let voting = ProposalVotingPeriod::get();
  let duration = lead_in + voting;

  let mut ext = TestExternalities::new(reference_genesis_storage(&[]));
  ext.state_version = crate::VERSION.state_version();
  ext.execute_with(|| {
    let alice = Sr25519Keyring::Alice.to_account_id();
    initialize(1);
    assert_ok!(crate::Staking::stake(
      RuntimeOrigin::signed(alice.clone()),
      DOMAIN,
      1000
    ));
    let (hash, [note, _, _]) = intent_calls(1);
    assert_ok!(note.dispatch(RuntimeOrigin::signed(alice.clone())));
    let payload =
      <crate::Preimage as polkadot_sdk::frame_support::traits::PreimageProvider<crate::Hash>>::get_preimage(&hash)
        .unwrap();

    // Active proposal (DOMAIN, 1) matures at 200_005 with passing Aye vote.
    System::set_block_number(200_005 - duration);
    assert_ok!(Governance::prepare_payload_admission_witness(
      RuntimeOrigin::signed(alice.clone()),
      DOMAIN,
      ProposalPayloadKind::Intent,
      hash,
      payload.try_into().unwrap(),
    ));
    assert_ok!(Governance::submit_signed_proposal(
      RuntimeOrigin::signed(alice.clone()),
      DOMAIN,
      1,
      ProposalCadenceMode::Ordinary,
      ProposalPayloadKind::Intent,
      hash,
    ));
    System::set_block_number(200_005 - voting + 1);
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(alice.clone()),
      DOMAIN,
      1,
      ProposalVoteKind::Aye,
    ));

    let make_batch = |tag: &[u8; 20], n: usize| {
      let v: Vec<_> = (0..n)
        .map(|i| {
          let mut raw = [0u8; 32];
          raw[..20].copy_from_slice(tag);
          raw[24..].copy_from_slice(&(i as u64).to_le_bytes());
          crate::AccountId::from(raw)
        })
        .collect();
      BoundedVec::<_, <Runtime as pallet_governance::Config>::MaxWinningVoteAccountsPerCall>::try_from(
        v,
      )
      .unwrap()
    };

    // 1) Positive control: foreign ID 77_777 at b = 200_004 succeeds.
    System::set_block_number(200_004);
    assert_ok!(Governance::record_winning_vote_batch(
      RuntimeOrigin::root(),
      DOMAIN,
      77_777,
      make_batch(b"deos/reg/forgn//////", 4),
    ));

    // 2) Direct record_winning_vote_batch on SAME (DOMAIN, 1) at due - 1 (200_004) with other recipients
    //    succeeds in stock 0.7.29 and poisons WinningVoteResolutionWindows[DOMAIN] ->
    //    on_initialize(200_005) fails with DuplicateWinningVoteResolutionItem and defers ID 1!
    assert_ok!(Governance::record_winning_vote_batch(
      RuntimeOrigin::root(),
      DOMAIN,
      1,
      make_batch(b"deos/reg/other//////", 4),
    ));
    LastProcessedEpoch::<Runtime>::put(200_004);
    CurrentEpochServicePhase::<Runtime>::put(EpochServicePhase::Maturing);
    System::set_block_number(200_005);
    System::reset_events();
    let _ = <Governance as Hooks<crate::BlockNumber>>::on_initialize(200_005);
    assert!(ActiveProposals::<Runtime>::contains_key(DOMAIN, 1));
    assert!(!FinalizedProposals::<Runtime>::contains_key(DOMAIN, 1));
    assert!(System::events().iter().any(|r| matches!(
      r.event,
      RuntimeEvent::Governance(GovEvent::ProposalAutoFinalizationDeferred {
        domain: DOMAIN,
        item_id: 1,
        epoch: 200_005,
        ..
      })
    )));
    assert_noop!(
      Governance::resolve_active_proposal_from_votes(DOMAIN, 1),
      GovError::<Runtime>::DuplicateWinningVoteResolutionItem
    );

    // 3) Trimmed/split second batch for the SAME item_id (88_888) on the next block is rejected as duplicate!
    assert_ok!(Governance::record_winning_vote_batch(
      RuntimeOrigin::root(),
      DOMAIN,
      88_888,
      make_batch(b"deos/reg/split1/////", 4),
    ));
    System::set_block_number(200_006);
    assert_noop!(
      Governance::record_winning_vote_batch(
        RuntimeOrigin::root(),
        DOMAIN,
        88_888,
        make_batch(b"deos/reg/split2/////", 4),
      ),
      GovError::<Runtime>::DuplicateWinningVoteResolutionItem
    );
  });
}

#[test]
fn stock_reverse_root_reward_before_submission_allows_same_id_admission_and_blocks_in_window_force_resolve()
 {
  use crate::tests::governance_integration_tests::ordinary_expiry::{initialize, intent_calls};
  use pallet_governance::{
    ActiveProposals, Error as GovError, ProposalCadenceMode, ProposalPayloadKind,
  };
  use polkadot_sdk::{frame_support::assert_noop, sp_runtime::traits::Dispatchable};

  let mut ext = TestExternalities::new(reference_genesis_storage(&[]));
  ext.state_version = crate::VERSION.state_version();
  ext.execute_with(|| {
    let alice = Sr25519Keyring::Alice.to_account_id();
    initialize(1);
    assert_ok!(crate::Staking::stake(
      RuntimeOrigin::signed(alice.clone()),
      DOMAIN,
      1000
    ));
    let (hash, [note, _, _]) = intent_calls(1);
    assert_ok!(note.dispatch(RuntimeOrigin::signed(alice.clone())));
    let payload = <crate::Preimage as polkadot_sdk::frame_support::traits::PreimageProvider<
      crate::Hash,
    >>::get_preimage(&hash)
    .unwrap();

    // Reverse order in stock 0.7.29: Root records winning vote on ID 555 at b = 200_004 BEFORE submission.
    System::set_block_number(200_004);
    assert_ok!(Governance::record_winning_vote(
      RuntimeOrigin::root(),
      DOMAIN,
      555,
      alice.clone(),
    ));

    // Stock 0.7.29 has no admission check against live WinningVoteResolutionWindows ->
    // submit_signed_proposal(DOMAIN, 555) at b = 200_005 succeeds even while 555 is live in lookback=3,
    // and an in-window resolve_proposal at b = 200_006 fails with DuplicateWinningVoteResolutionItem!
    System::set_block_number(200_005);
    assert_ok!(Governance::prepare_payload_admission_witness(
      RuntimeOrigin::signed(alice.clone()),
      DOMAIN,
      ProposalPayloadKind::Intent,
      hash,
      payload.try_into().unwrap(),
    ));
    assert_ok!(Governance::submit_signed_proposal(
      RuntimeOrigin::signed(alice.clone()),
      DOMAIN,
      555,
      ProposalCadenceMode::Ordinary,
      ProposalPayloadKind::Intent,
      hash,
    ));
    assert!(ActiveProposals::<Runtime>::contains_key(DOMAIN, 555));
    System::set_block_number(200_006);
    let winners = BoundedVec::<
      _,
      <Runtime as pallet_governance::Config>::MaxWinningVoteAccountsPerCall,
    >::try_from(vec![alice])
    .unwrap();
    assert_noop!(
      Governance::resolve_proposal(RuntimeOrigin::root(), DOMAIN, 555, winners),
      GovError::<Runtime>::DuplicateWinningVoteResolutionItem
    );
  });
}

#[test]
fn stock_early_root_resolve_proposal_fills_pending_enactments_before_natural_maturity_and_defers_accepted_proposal()
 {
  use crate::configs::governance_config::{ProposalLeadInPeriod, ProposalVotingPeriod};
  use crate::tests::governance_integration_tests::ordinary_expiry::{initialize, intent_calls};
  use pallet_governance::{
    ActiveProposals, Error as GovError, Event as GovEvent, FinalizedProposalTouch,
    PendingEnactments, ProposalCadenceMode, ProposalPayloadKind, ProposalVoteKind,
  };
  use polkadot_sdk::{frame_support::assert_noop, sp_runtime::traits::Dispatchable};

  let lead_in = ProposalLeadInPeriod::get();
  let voting = ProposalVotingPeriod::get();
  let duration = lead_in + voting;

  let mut ext = TestExternalities::new(reference_genesis_storage(&[]));
  ext.state_version = crate::VERSION.state_version();
  ext.execute_with(|| {
    let alice = Sr25519Keyring::Alice.to_account_id();
    initialize(1);
    assert_ok!(crate::Staking::stake(
      RuntimeOrigin::signed(alice.clone()),
      DOMAIN,
      1000
    ));
    let (hash, [note, _, _]) = intent_calls(1);
    assert_ok!(note.dispatch(RuntimeOrigin::signed(alice.clone())));
    let payload = <crate::Preimage as polkadot_sdk::frame_support::traits::PreimageProvider<
      crate::Hash,
    >>::get_preimage(&hash)
    .unwrap();

    // Proposal 128 matures at 200_640; Proposal 129 matures far later at 344_005.
    System::set_block_number(200_640 - duration);
    assert_ok!(Governance::prepare_payload_admission_witness(
      RuntimeOrigin::signed(alice.clone()),
      DOMAIN,
      ProposalPayloadKind::Intent,
      hash,
      payload.clone().try_into().unwrap(),
    ));
    assert_ok!(Governance::submit_signed_proposal(
      RuntimeOrigin::signed(alice.clone()),
      DOMAIN,
      128,
      ProposalCadenceMode::Ordinary,
      ProposalPayloadKind::Intent,
      hash,
    ));
    System::set_block_number(200_640 - voting + 1);
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(alice.clone()),
      DOMAIN,
      128,
      ProposalVoteKind::Aye,
    ));

    // Seed 127 existing pending enactments (1 slot left for ID 128), then submit ID 129 for 344_005.
    let pending_127: Vec<_> = (1..=127u32)
      .map(|item_id| FinalizedProposalTouch {
        domain: DOMAIN,
        item_id,
      })
      .collect();
    PendingEnactments::<Runtime>::put(BoundedVec::try_from(pending_127).unwrap());
    System::set_block_number(200_005);
    assert_ok!(Governance::prepare_payload_admission_witness(
      RuntimeOrigin::signed(alice.clone()),
      DOMAIN,
      ProposalPayloadKind::Intent,
      hash,
      payload.try_into().unwrap(),
    ));
    assert_ok!(Governance::submit_signed_proposal(
      RuntimeOrigin::signed(alice.clone()),
      DOMAIN,
      129,
      ProposalCadenceMode::Ordinary,
      ProposalPayloadKind::Intent,
      hash,
    ));

    // Early Root resolve_proposal(129) at 200_009 takes the 128th PendingEnactments slot!
    System::set_block_number(200_009);
    let winners = BoundedVec::<
      _,
      <Runtime as pallet_governance::Config>::MaxWinningVoteAccountsPerCall,
    >::try_from(vec![alice])
    .unwrap();
    assert_ok!(Governance::resolve_proposal(
      RuntimeOrigin::root(),
      DOMAIN,
      129,
      winners,
    ));
    assert_eq!(PendingEnactments::<Runtime>::get().len(), 128);

    // At 200_640, already-accepted ID 128 hits PendingEnactmentsFull and is deferred!
    LastProcessedEpoch::<Runtime>::put(200_639);
    CurrentEpochServicePhase::<Runtime>::put(EpochServicePhase::Maturing);
    System::set_block_number(200_640);
    System::reset_events();
    let _ = <Governance as Hooks<crate::BlockNumber>>::on_initialize(200_640);
    assert!(ActiveProposals::<Runtime>::contains_key(DOMAIN, 128));
    assert!(System::events().iter().any(|r| matches!(
      r.event,
      RuntimeEvent::Governance(GovEvent::ProposalAutoFinalizationDeferred {
        domain: DOMAIN,
        item_id: 128,
        epoch: 200_640,
        ..
      })
    )));
    assert_noop!(
      Governance::resolve_active_proposal_from_votes(DOMAIN, 128),
      GovError::<Runtime>::PendingEnactmentsFull
    );
  });
}

#[test]
fn stock_immediate_urgent_pass_bypasses_pending_enactments_while_due_cursor_skip_blocks_root_resolve()
 {
  use crate::configs::governance_config::{
    ProposalLeadInPeriod, ProposalVotingPeriod, StrategicRuntimeUpgradePayload,
  };
  use crate::tests::governance_integration_tests::ordinary_expiry::{initialize, intent_calls};
  use pallet_governance::{
    Error as GovError, FinalizedProposalOutcome, FinalizedProposalRecord, FinalizedProposalTouch,
    FinalizedProposals, PendingEnactmentCursor, PendingEnactments, ProposalApproval,
    ProposalCadenceMode, ProposalEnactmentOutcome, ProposalMetadata, ProposalMetadataByItem,
    ProposalPayloadKind, ProposalPendingEnactmentAt, ProposalVoteKind,
  };
  use polkadot_sdk::{frame_support::assert_noop, sp_runtime::traits::Dispatchable};

  let duration = ProposalLeadInPeriod::get() + ProposalVotingPeriod::get();
  let veto_id = primitives::ecosystem::protocol_tokens::VETO_ASSET_ID;

  let mut ext = TestExternalities::new(reference_genesis_storage(&[]));
  ext.state_version = crate::VERSION.state_version();
  ext.execute_with(|| {
    let alice = Sr25519Keyring::Alice.to_account_id();
    let bob = Sr25519Keyring::Bob.to_account_id();
    initialize(1);
    assert_ok!(crate::Staking::stake(
      RuntimeOrigin::signed(alice.clone()),
      DOMAIN,
      1000
    ));
    assert_ok!(Balances::transfer_keep_alive(
      RuntimeOrigin::signed(alice.clone()),
      bob.clone().into(),
      50 * crate::EXISTENTIAL_DEPOSIT,
    ));
    assert_ok!(
      <crate::Assets as polkadot_sdk::frame_support::traits::fungibles::Mutate<
        crate::AccountId,
      >>::mint_into(veto_id, &bob, 100)
    );
    let (hash, [note, _, _]) = intent_calls(1);
    assert_ok!(note.dispatch(RuntimeOrigin::signed(alice.clone())));
    let payload = <crate::Preimage as polkadot_sdk::frame_support::traits::PreimageProvider<
      crate::Hash,
    >>::get_preimage(&hash)
    .unwrap();

    // Seed 128/128 PendingEnactments with item 1 due at 243_205 (rest due at 300_000).
    let pending: Vec<_> = (1..=128u32)
      .map(|item_id| FinalizedProposalTouch {
        domain: DOMAIN,
        item_id,
      })
      .collect();
    PendingEnactments::<Runtime>::put(BoundedVec::try_from(pending).unwrap());
    for i in 1..=128u32 {
      let due = if i == 1 { 243_205 } else { 300_000 };
      ProposalPendingEnactmentAt::<Runtime>::insert(DOMAIN, i, due);
      FinalizedProposals::<Runtime>::insert(
        DOMAIN,
        i,
        FinalizedProposalRecord {
          outcome: FinalizedProposalOutcome::Approved {
            approval: ProposalApproval {
              approved_epoch: 200_005,
              winner_count: 1,
            },
            enactment: ProposalEnactmentOutcome::NotAttempted,
          },
          execution_detail: None,
        },
      );
      ProposalMetadataByItem::<Runtime>::insert(
        DOMAIN,
        i,
        ProposalMetadata {
          cadence_mode: ProposalCadenceMode::Ordinary,
          payload_kind: ProposalPayloadKind::Intent,
          payload_hash: hash,
        },
      );
    }

    // Immediate Pass skips pending admission, but release still visits the full vector.
    let pending_before = PendingEnactments::<Runtime>::get();
    assert_eq!(pending_before.len(), 128);
    let cursor_before = PendingEnactmentCursor::<Runtime>::get();
    System::set_block_number(200_010);
    let upgrade_bytes = StrategicRuntimeUpgradePayload {
      code_hash: crate::Hash::repeat_byte(66),
    }
    .encode();
    let upgrade_hash =
      <crate::Runtime as polkadot_sdk::frame_system::Config>::Hashing::hash(&upgrade_bytes);
    assert_ok!(crate::Preimage::note_preimage(
      RuntimeOrigin::signed(alice.clone()),
      upgrade_bytes.clone(),
    ));
    assert_ok!(Governance::prepare_payload_admission_witness(
      RuntimeOrigin::signed(alice.clone()),
      DOMAIN,
      ProposalPayloadKind::L1RootAction,
      upgrade_hash,
      upgrade_bytes.try_into().unwrap(),
    ));
    assert_ok!(Governance::submit_signed_proposal(
      RuntimeOrigin::signed(alice.clone()),
      DOMAIN,
      130,
      ProposalCadenceMode::Ordinary,
      ProposalPayloadKind::L1RootAction,
      upgrade_hash,
    ));
    assert_ok!(Governance::cast_vote(
      RuntimeOrigin::signed(bob.clone()),
      DOMAIN,
      130,
      ProposalVoteKind::Pass,
    ));
    assert!(matches!(
      FinalizedProposals::<Runtime>::get(DOMAIN, 130).map(|r| r.outcome),
      Some(FinalizedProposalOutcome::Approved { .. })
    ));
    assert_eq!(PendingEnactments::<Runtime>::get(), pending_before);
    assert_eq!(PendingEnactmentCursor::<Runtime>::get(), cursor_before);
    assert_eq!(
      Governance::authorized_runtime_upgrade(),
      Some(pallet_governance::AuthorizedRuntimeUpgrade {
        code_hash: crate::Hash::repeat_byte(66),
        check_version: true,
      })
    );

    // 2) Predecessor item 1 is already due at 243_205, YET skipped by cursor ->
    //    Root resolve_proposal on item 129 fails with PendingEnactmentsFull until item 1 actually exits!
    System::set_block_number(200_015);
    assert_ok!(Governance::prepare_payload_admission_witness(
      RuntimeOrigin::signed(alice.clone()),
      DOMAIN,
      ProposalPayloadKind::Intent,
      hash,
      payload.try_into().unwrap(),
    ));
    assert_ok!(Governance::submit_signed_proposal(
      RuntimeOrigin::signed(alice.clone()),
      DOMAIN,
      129,
      ProposalCadenceMode::Ordinary,
      ProposalPayloadKind::Intent,
      hash,
    ));
    assert_eq!(200_015 + duration, 344_015);
    PendingEnactmentCursor::<Runtime>::put(1);
    LastProcessedEpoch::<Runtime>::put(243_204);
    CurrentEpochServicePhase::<Runtime>::put(EpochServicePhase::Maturing);
    System::set_block_number(243_205);
    let _ = <Governance as Hooks<crate::BlockNumber>>::on_initialize(243_205);
    assert_eq!(PendingEnactments::<Runtime>::get().len(), 128);
    let winners = BoundedVec::<
      _,
      <Runtime as pallet_governance::Config>::MaxWinningVoteAccountsPerCall,
    >::try_from(vec![alice])
    .unwrap();
    assert_noop!(
      Governance::resolve_proposal(RuntimeOrigin::root(), DOMAIN, 129, winners.clone()),
      GovError::<Runtime>::PendingEnactmentsFull
    );
    // Advance until cursor wraps and item 1 actually exits -> Root resolve_proposal(129) succeeds!
    let mut b = 243_205u32;
    while PendingEnactments::<Runtime>::get().len() == 128 {
      b += 1;
      System::set_block_number(b);
      let _ = <Governance as Hooks<crate::BlockNumber>>::on_initialize(b);
    }
    assert_eq!(b, 243_236);
    assert_ok!(Governance::resolve_proposal(
      RuntimeOrigin::root(),
      DOMAIN,
      129,
      winners,
    ));
  });
}
