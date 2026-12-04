//! Synthetic scheduled genesis, public development authorities only. No header seal or node import.
use codec::{DecodeAll, Encode};
use polkadot_primitives::{well_known_keys, Header, Id, InboundDownwardMessage};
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

pub(super) fn check(
  s: &mut TestExternalities,
  replay: &mut TestExternalities,
  call: impl Fn(&mut TestExternalities, &str, &[u8]) -> Vec<u8>,
) {
  let parent = super::scheduling::genesis_header(s);
  let cfg = BabeConfiguration::decode_all(&mut &call(s, "BabeApi_configuration", &[])[..]).unwrap();
  let epoch = Epoch::decode_all(&mut &call(s, "BabeApi_current_epoch", &[])[..]).unwrap();
  assert_eq!(cfg.allowed_slots, AllowedSlots::PrimaryAndSecondaryVRFSlots);
  assert_eq!(cfg.allowed_slots, epoch.config.allowed_slots);
  assert_eq!(cfg.authorities, epoch.authorities);
  assert_eq!(cfg.randomness, epoch.randomness);
  assert_eq!(cfg.epoch_length, epoch.duration);
  assert_eq!(epoch.epoch_index, 0);
  assert_eq!(*epoch.start_slot, 0);
  let pairs = ["//Alice", "//Bob"].map(|uri| sr25519::Pair::from_string(uri, None).unwrap());
  assert_eq!(cfg.authorities.len(), pairs.len());
  for ((id, weight), pair) in cfg.authorities.iter().zip(&pairs) {
    assert_eq!(id.encode(), pair.public().encode());
    assert_eq!(*weight, 1);
  }
  let slot = Slot::from(1u64);
  // SDK secondary_slot_author hashes SCALE(randomness, slot) and takes the big-endian residue.
  let draw = U256::from_big_endian(&(epoch.randomness, slot).using_encoded(blake2_256));
  let index = (draw % U256::from(pairs.len())).as_usize();
  let input = make_vrf_sign_data(&epoch.randomness, slot, epoch.epoch_index);
  let proof = pairs[index].vrf_sign(&input);
  let author = pairs[index].public();
  assert!(author.vrf_verify(&input, &proof));
  assert!(!pairs[1 - index].public().vrf_verify(&input, &proof));
  assert!(!author.vrf_verify(&make_vrf_sign_data(&epoch.randomness, slot + 1, 0), &proof));
  assert!(!author.vrf_verify(&make_vrf_sign_data(&epoch.randomness, slot, 1), &proof));
  let pre = DigestItem::babe_pre_digest(PreDigest::SecondaryVRF(SecondaryVRFPreDigest {
    slot,
    authority_index: index as u32,
    vrf_signature: proof,
  }));
  let mut header = Header {
    number: 1,
    parent_hash: parent.hash(),
    ..parent.clone()
  };
  header.digest.push(pre.clone());
  let queue = |s: &mut TestExternalities| {
    let id = Id::from(2000);
    let raw = call(s, "ParachainHost_dmq_contents", &id.encode());
    let pages = Vec::<InboundDownwardMessage>::decode_all(&mut &raw[..]).unwrap();
    assert_eq!(pages.len(), 33);
    let mqc = s.execute_with(|| sp_io::storage::get(&well_known_keys::dmq_mqc_head(id)).unwrap());
    (pages, mqc)
  };
  let before = queue(s);
  assert_eq!(super::scheduling::genesis_header(s), parent);
  let result = call(s, "Core_initialize_block", &header.encode());
  assert_eq!(
    ExtrinsicInclusionMode::decode_all(&mut &result[..]).unwrap(),
    ExtrinsicInclusionMode::AllExtrinsics
  );
  let timestamp = u64::from(slot).checked_mul(cfg.slot_duration).unwrap();
  let done = super::scheduling::replay_inherent_block(s, replay, &parent, timestamp, &call);
  assert_eq!(done.digest.logs.first(), Some(&pre));
  for state in [s, replay] {
    let active = Epoch::decode_all(&mut &call(state, "BabeApi_current_epoch", &[])[..]).unwrap();
    assert_eq!(active.start_slot, slot);
    assert_eq!(active.epoch_index, 0);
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
    assert_eq!(queue(state), before);
  }
  println!("secondary VRF: first slot=1 author={index} timestamp={timestamp} epoch length={} replay root={:?}; 33 pages and MQC unchanged",epoch.duration,done.state_root);
}
