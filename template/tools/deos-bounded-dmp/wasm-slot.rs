//! Synthetic scheduled genesis, public development authorities only. No header seal or node import.
#[path = "wasm-backing.rs"]
mod backing;
#[path = "wasm-replacement.rs"]
mod replacement;
#[path = "wasm-signed-size.rs"]
mod signed_size;
use codec::{DecodeAll, Encode};
use polkadot_primitives::{
  well_known_keys, CommittedCandidateReceiptV2, CoreIndex, CoreState, GroupRotationInfo, Hash,
  Header, Id, InboundDownwardMessage, ValidatorId, ValidatorIndex,
};
use sp_consensus_babe::{
  digests::{CompatibleDigestItem, PreDigest, SecondaryVRFPreDigest},
  make_vrf_sign_data, AllowedSlots, BabeConfiguration, Epoch, Slot,
};
use sp_core::{
  crypto::{VrfPublic, VrfSecret},
  sr25519, Pair, U256,
};
use sp_io::{
  hashing::{blake2_256, twox_128},
  TestExternalities,
};
use sp_runtime::{DigestItem, ExtrinsicInclusionMode};
use std::collections::{BTreeMap, VecDeque};

fn pre_digest(epoch: &Epoch, slot: Slot) -> (usize, DigestItem) {
  assert_eq!(
    epoch.config.allowed_slots,
    AllowedSlots::PrimaryAndSecondaryVRFSlots
  );
  let pairs = ["//Alice", "//Bob"].map(|uri| sr25519::Pair::from_string(uri, None).unwrap());
  assert_eq!(epoch.authorities.len(), pairs.len());
  for ((id, weight), pair) in epoch.authorities.iter().zip(&pairs) {
    assert_eq!(id.encode(), pair.public().encode());
    assert_eq!(*weight, 1);
  }
  // SDK secondary_slot_author hashes SCALE(randomness, slot) and takes the big-endian residue.
  let draw = U256::from_big_endian(&(epoch.randomness, slot).using_encoded(blake2_256));
  let index = (draw % U256::from(pairs.len())).as_usize();
  let input = make_vrf_sign_data(&epoch.randomness, slot, epoch.epoch_index);
  let proof = pairs[index].vrf_sign(&input);
  let author = pairs[index].public();
  assert!(author.vrf_verify(&input, &proof));
  assert!(!pairs[1 - index].public().vrf_verify(&input, &proof));
  assert!(!author.vrf_verify(
    &make_vrf_sign_data(&epoch.randomness, slot + 1, epoch.epoch_index),
    &proof
  ));
  assert!(!author.vrf_verify(
    &make_vrf_sign_data(&epoch.randomness, slot, epoch.epoch_index ^ 1),
    &proof
  ));
  let pre = DigestItem::babe_pre_digest(PreDigest::SecondaryVRF(SecondaryVRFPreDigest {
    slot,
    authority_index: index as u32,
    vrf_signature: proof,
  }));
  (index, pre)
}

// Read the scheduler projection for the child of this finalized relay block.
fn check_schedule(session: u32, height: u32, mut api: impl FnMut(&str, &[u8]) -> Vec<u8>) {
  let index = u32::decode_all(&mut &api("ParachainHost_session_index_for_child", &[])[..]).unwrap();
  let (groups, rotation) = <(Vec<Vec<ValidatorIndex>>, GroupRotationInfo)>::decode_all(
    &mut &api("ParachainHost_validator_groups", &[])[..],
  )
  .unwrap();
  let validators =
    Vec::<ValidatorId>::decode_all(&mut &api("ParachainHost_validators", &[])[..]).unwrap();
  let cores =
    Vec::<CoreState>::decode_all(&mut &api("ParachainHost_availability_cores", &[])[..]).unwrap();
  let claims = BTreeMap::<CoreIndex, VecDeque<Id>>::decode_all(
    &mut &api("ParachainHost_claim_queue", &[])[..],
  )
  .unwrap();
  let para = Id::from(2000);
  let pending = Vec::<CommittedCandidateReceiptV2<Hash>>::decode_all(
    &mut &api(
      "ParachainHost_candidates_pending_availability",
      &para.encode(),
    )[..],
  )
  .unwrap();
  println!("after block {height}: child session={index} groups={groups:?} cores={cores:?} claims={claims:?} pending={}",pending.len());
  assert_eq!(index, session);
  assert_eq!(rotation.now, height + 1);
  assert!(pending.is_empty());
  assert_eq!(validators.len(), 2);
  assert_ne!(validators[0], validators[1]);
  if session == 0 {
    assert!(groups.is_empty() && cores.is_empty() && claims.is_empty());
  } else {
    assert_eq!(rotation.session_start_block, height + 1);
    assert_eq!(groups, [vec![ValidatorIndex(0), ValidatorIndex(1)]]);
    assert_eq!(rotation.group_for_core(CoreIndex(0), cores.len()).0, 0);
    assert!(
      matches!(cores.as_slice(),[CoreState::Scheduled(c)] if c.para_id == para && c.collator.is_none())
    );
    assert_eq!(
      claims,
      BTreeMap::from([(CoreIndex(0), VecDeque::from([para; 5]))])
    );
  }
}

pub(super) fn check(
  s: &mut TestExternalities,
  replay: &mut TestExternalities,
  mode: &str,
  call: impl Fn(&mut TestExternalities, &str, &[u8]) -> Vec<u8>,
) {
  let mut parent = super::scheduling::genesis_header(s);
  let genesis = parent.hash();
  let recovery = mode == "recovery";
  let sizes = (mode == "signed-size").then(signed_size::Fixture::new);
  let manager = match mode {
    "replacement" => Some(replacement::Case::Replacement),
    "compound" => Some(replacement::Case::Compound),
    "direct-open" => Some(replacement::Case::DirectOpen),
    "direct-accept" => Some(replacement::Case::DirectAccept),
    "deposit-open" => Some(replacement::Case::DepositOpen(true)),
    "deposit-accept" => Some(replacement::Case::DepositAccept(true)),
    "zero-open" => Some(replacement::Case::DepositOpen(false)),
    "zero-accept" => Some(replacement::Case::DepositAccept(false)),
    _ => None,
  };
  let accounts = manager.filter(|case| case.deposit()).map(|case| {
    let expected = replacement::deposit_genesis(case, s);
    assert_eq!(replacement::deposit_genesis(case, replay), expected);
    expected
  });
  let mut recovered = None;
  let cfg = BabeConfiguration::decode_all(&mut &call(s, "BabeApi_configuration", &[])[..]).unwrap();
  let epoch = Epoch::decode_all(&mut &call(s, "BabeApi_current_epoch", &[])[..]).unwrap();
  assert_eq!(cfg.allowed_slots, AllowedSlots::PrimaryAndSecondaryVRFSlots);
  assert_eq!(cfg.allowed_slots, epoch.config.allowed_slots);
  assert_eq!(cfg.authorities, epoch.authorities);
  assert_eq!(cfg.randomness, epoch.randomness);
  assert_eq!(cfg.epoch_length, epoch.duration);
  assert_eq!(epoch.epoch_index, 0);
  assert_eq!(*epoch.start_slot, 0);
  let queue = |s: &mut TestExternalities| {
    let id = Id::from(2000);
    let raw = call(s, "ParachainHost_dmq_contents", &id.encode());
    let pages = Vec::<InboundDownwardMessage>::decode_all(&mut &raw[..]).unwrap();
    let mqc = s.execute_with(|| sp_io::storage::get(&well_known_keys::dmq_mqc_head(id)).unwrap());
    (pages, mqc)
  };
  let (original_pages, original_mqc) = queue(s);
  assert_eq!(original_pages.len(), 33);
  let mut receipt = None;
  assert_eq!(super::scheduling::genesis_header(s), parent);
  assert_eq!(epoch.duration, 600);
  // One block before and one at the boundary. Empty slots are not fabricated blocks.
  let mut remaining = Vec::new();
  for height in 1..=if recovery {
    39
  } else if sizes.is_some() {
    12
  } else if manager.is_some() {
    9
  } else {
    7
  } {
    let slot_number = if height == 1 {
      1
    } else {
      598 + u64::from(height)
    };
    let session = u32::from(height >= 3);
    let slot = Slot::from(slot_number);
    let epoch_method = if height == 3 {
      "BabeApi_next_epoch"
    } else {
      "BabeApi_current_epoch"
    };
    let selected = Epoch::decode_all(&mut &call(s, epoch_method, &[])[..]).unwrap();
    assert_eq!(selected.epoch_index, u64::from(session));
    assert_eq!(
      *selected.start_slot,
      match height {
        1 => 0,
        2 => 1,
        _ => 601,
      }
    );
    assert_eq!(selected.duration, epoch.duration);
    let candidate =
      (height == 4).then(|| backing::prepare(&parent, |method, args| call(s, method, args)));
    if let Some(ref backed) = candidate {
      receipt = Some(backed.candidate().clone());
    }
    let bitfields = if matches!(height, 5 | 6) {
      vec![backing::availability_vote(
        &parent,
        height - 5,
        |method, args| call(s, method, args),
      )]
    } else {
      vec![]
    };
    let (index, pre) = pre_digest(&selected, slot);
    let mut header = Header {
      number: height,
      parent_hash: parent.hash(),
      state_root: Default::default(),
      extrinsics_root: Default::default(),
      digest: Default::default(),
    };
    header.digest.push(pre.clone());
    let result = call(s, "Core_initialize_block", &header.encode());
    assert_eq!(
      ExtrinsicInclusionMode::decode_all(&mut &result[..]).unwrap(),
      ExtrinsicInclusionMode::AllExtrinsics
    );
    if let Some(case) = manager.filter(|case| case.direct() && matches!(height, 5 | 7)) {
      let root = |s: &mut TestExternalities| {
        s.execute_with(|| sp_io::storage::root(sp_core::storage::StateVersion::V1))
      };
      let before = root(s);
      replacement::check_direct_declaration(case, |method, args| call(s, method, args));
      assert_eq!(root(s), before, "dispatch-info query changed state");
    }
    let timestamp = u64::from(slot).checked_mul(cfg.slot_duration).unwrap();
    let backed = candidate.iter().cloned().collect();
    let extra = if let Some(fixture) = &sizes {
      fixture.transaction(genesis, &parent, &call(s, "Core_version", &[]))
    } else {
      let xt = if let Some(case) = manager {
        replacement::transaction(case, genesis, &parent, &call(s, "Core_version", &[]))
      } else {
        (height == 37)
          .then(|| super::discovery::traffic(genesis, &parent, &call(s, "Core_version", &[])))
      };
      xt.map(|xt| (xt, Ok(())))
    };
    let paras = polkadot_primitives::InherentData {
      parent_header: parent.clone(),
      bitfields,
      backed_candidates: backed,
      disputes: vec![],
    };
    let traced_xt = if let Some(fixture) = sizes.as_ref().filter(|_| height >= 11) {
      let root = |s: &mut TestExternalities| {
        s.execute_with(|| sp_io::storage::root(sp_core::storage::StateVersion::V1))
      };
      let before = root(s);
      fixture.quote(height, |method, args| call(s, method, args));
      assert_eq!(root(s), before, "fee quote changed the initialized state");
      Some(extra.as_ref().unwrap().0.encode())
    } else {
      None
    };
    let checked_call = |state: &mut TestExternalities, method: &str, input: &[u8]| {
      if method == "BlockBuilder_apply_extrinsic" && traced_xt.as_deref() == Some(input) {
        signed_size::Fixture::observe_send(height, || call(state, method, input))
      } else {
        call(state, method, input)
      }
    };
    let execute =
      || super::scheduling::replay_block(s, replay, timestamp, paras, extra, checked_call);
    let done = if let Some(case) = manager.filter(|_| replacement::has_call(height)) {
      replacement::check_manager_result(case, height, execute)
    } else {
      execute()
    };
    assert_eq!(done.digest.logs.first(), Some(&pre));
    for state in [&mut *s, &mut *replay] {
      let active = Epoch::decode_all(&mut &call(state, "BabeApi_current_epoch", &[])[..]).unwrap();
      let mut expected = selected.clone();
      if height == 1 {
        expected.start_slot = slot;
      }
      assert_eq!(active, expected);
      let session_key = [twox_128(b"Session"), twox_128(b"CurrentIndex")].concat();
      let raw = state.execute_with(|| sp_io::storage::get(&session_key));
      assert_eq!(
        raw
          .map(|v| u32::decode_all(&mut &v[..]).unwrap())
          .unwrap_or_default(),
        session
      );
      if let Some(subject) = &receipt {
        backing::check_receipt(state, subject, height, &call);
      } else {
        check_schedule(session, height, |method, args| call(state, method, args));
      }
      if recovery && (6..=36).contains(&height) {
        super::discovery::quiet(state, height, &remaining, &call);
      }
      for (pallet, field, value) in [
        ("Timestamp", "Now", timestamp),
        ("Babe", "CurrentSlot", u64::from(slot)),
      ] {
        let key = [twox_128(pallet.as_bytes()), twox_128(field.as_bytes())].concat();
        assert_eq!(
          state.execute_with(|| sp_io::storage::get(&key).unwrap().to_vec()),
          value.encode()
        );
      }
      let (pages, mqc) = queue(state);
      let pruned = if height >= 6 { 2 } else { 0 };
      let prefix = &original_pages[pruned..];
      if let Some(fixture) = &sizes {
        assert_eq!(&pages[..prefix.len()], prefix);
        fixture.check(
          state,
          height,
          &pages[prefix.len()..],
          &original_mqc,
          &mqc,
          &call,
        );
      } else if let Some(case) = manager {
        assert_eq!(&pages[..prefix.len()], prefix);
        replacement::check(
          case,
          state,
          height,
          &pages[prefix.len()..],
          &original_mqc,
          &mqc,
          &call,
        );
        if let Some(baseline) = &accounts {
          replacement::check_deposits(case, state, height, baseline);
        }
        if case.direct() && height >= 8 {
          if recovered.is_none() {
            recovered = Some((pages.clone(), mqc.clone()));
          }
          assert_eq!(Some(&(pages, mqc)), recovered.as_ref());
        }
      } else if height <= 36 {
        assert_eq!(pages.as_slice(), prefix);
        assert_eq!(mqc, original_mqc);
      } else {
        assert_eq!(&pages[..prefix.len()], prefix);
        super::discovery::fresh(state, height, &pages[prefix.len()..], &original_mqc, &mqc);
        if height == 38 && recovered.is_none() {
          recovered = Some((pages.clone(), mqc.clone()));
        }
        if height >= 38 {
          assert_eq!(Some(&(pages, mqc)), recovered.as_ref());
        }
      }
    }
    println!("secondary VRF: height={height} slot={slot_number} author={index} timestamp={timestamp} epoch={session} replay root={:?}; DMP suffix and MQC matched",done.state_root);
    if recovery && (6..36).contains(&height) {
      remaining = super::discovery::demand(s);
    }
    parent = done;
  }
}
