//! Test-only comparison with the isolated Rococo fixed allocation, not grant admission.
use super::*;
use polkadot_sdk::{
  cumulus_pallet_parachain_system::{
    Call, RelayChainStateProof,
    relay_state_snapshot::{Error as ProofError, ReadEntryErr},
  },
  frame_support::storage::storage_prefix,
};

#[test]
fn parent_intake_distinguishes_intermediate_link_from_grant_authority() {
  let notice = |i| VersionedXcm::from(Xcm::<()>(vec![SetTopic([i; 32])])).encode();
  let mut bodies: Vec<_> = (0..31).map(notice).collect();
  let mut split = RELAY_SPLIT_PAYLOAD.to_vec();
  let topic_start = split.len() - 32;
  split[topic_start..].copy_from_slice(&ROUTER_SPLIT_TOPIC);
  bodies.push(split);
  bodies.push(notice(0));
  let batch: Vec<_> = bodies.iter().map(Vec::as_slice).collect();
  // Same ordered bytes, height and relay-side hash formula as one_grant_at_two_free_slots.
  let links: Vec<_> = bodies
    .iter()
    .scan(H256::zero(), |head, body| {
      *head = BlakeTwo256::hash_of(&(*head, 2u32, BlakeTwo256::hash_of(body)));
      Some(*head)
    })
    .collect();
  let signer = sr25519::Pair::from_seed(&[0; 32]);
  let para = crate::PARACHAIN_ID.into();
  let key = storage_prefix(b"Dmp", b"SplitUse");
  for preset in crate::genesis_config_presets::preset_names() {
    let mut base = ParentChain::new(&preset, preset_genesis_storage(&[], &preset), &[]);
    base.advance(&signer, "empty before grant", [], |_, _| {});
    let previous = base.dmq.head();
    assert_eq!(previous, H256::zero());
    let mut roots = Vec::new();
    for (record, expected) in [
      (None, None),
      (Some(None), None),
      (Some(Some(links[32])), None),
      (Some(Some(links[31])), Some(31)),
    ] {
      let mut chain = ParentChain {
        parent: base.parent.clone(),
        storage: base.storage.clone(),
        dmq: base.dmq.clone(),
        ..base
      };
      let entries = record
        .into_iter()
        .map(|value| (key.to_vec(), value.encode()))
        .collect();
      let authored = chain.author_with_entries(&signer, batch.iter().copied(), entries);
      chain.accept(authored, "intermediate grant link", |block| {
        assert_transport(block, previous, &batch, 2, 0);
        let RuntimeCall::ParachainSystem(Call::set_validation_data {
          data,
          inbound_messages_data,
        }) = &block.extrinsics[0].function
        else {
          unreachable!()
        };
        let (full, _) = inbound_messages_data.downward_messages.messages();
        let mut prefix = MessageQueueChain::new(previous);
        let observed: Vec<_> = full
          .iter()
          .map(|message| prefix.extend_downward(message).head())
          .collect();
        assert_eq!(observed, links);
        let root = data.validation_data.relay_parent_storage_root;
        let proof = &data.relay_chain_state;
        for &other in &roots {
          assert_ne!(root, other);
          assert!(matches!(
            RelayChainStateProof::new(para, other, proof.clone()),
            Err(ProofError::RootMismatch)
          ));
        }
        roots.push(root);
        let relay = RelayChainStateProof::new(para, root, proof.clone()).unwrap();
        let snapshot = relay
          .read_messaging_state_snapshot(&relay.read_abridged_host_configuration().unwrap())
          .unwrap();
        assert_eq!(snapshot.dmq_mqc_head, observed[32]);
        assert_ne!(observed[31], observed[32]);

        // Missing key and pending value are distinct; a missing proof is an error.
        let used: Option<Option<H256>> = relay.read_optional_entry(&key).unwrap();
        assert_eq!(used, record);
        let selected = observed
          .iter()
          .zip(full)
          .position(|(link, msg)| Some(*link) == used.flatten() && msg.msg == bodies[31]);
        assert_eq!(selected, expected);
        if expected.is_some() {
          // Remove only the external V1 value node, without changing the root.
          let mut nodes = proof.clone().into_nodes();
          assert!(nodes.remove(&Some(links[31]).encode()));
          let partial = RelayChainStateProof::new(para, root, StorageProof::new(nodes)).unwrap();
          let host = partial.read_abridged_host_configuration().unwrap();
          assert_eq!(
            partial
              .read_messaging_state_snapshot(&host)
              .unwrap()
              .dmq_mqc_head,
            observed[32]
          );
          assert!(matches!(
            partial.read_optional_entry::<Option<H256>>(&key),
            Err(ProofError::ReadOptionalEntry(ReadEntryErr::Proof))
          ));
        }
        assert_fee_custody(
          AssetRegistry::location_to_asset(Location::parent()).unwrap(),
          0,
          0,
        );
      });
    }
  }
}
