//! Test-only comparison with the isolated Rococo fixed allocation, not grant admission.
use super::*;
use polkadot_sdk::{
  cumulus_pallet_parachain_system::{Call, RelayChainStateProof},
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
    let mut chain = ParentChain::new(&preset, preset_genesis_storage(&[], &preset), &[]);
    chain.advance(&signer, "empty before grant", [], |_, _| {});
    chain.advance(
      &signer,
      "intermediate grant link",
      batch.iter().copied(),
      |block, previous| {
        assert_eq!(previous, H256::zero());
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
        let proven_head = |proof: &RelayChainStateProof| {
          proof
            .read_messaging_state_snapshot(&proof.read_abridged_host_configuration().unwrap())
            .unwrap()
            .dmq_mqc_head
        };
        let transport = RelayChainStateProof::new(
          para,
          data.validation_data.relay_parent_storage_root,
          data.relay_chain_state.clone(),
        )
        .unwrap();
        assert_eq!(proven_head(&transport), observed[32]);
        assert_ne!(observed[31], observed[32]);
        assert!(transport.read_entry::<Option<H256>>(&key, None).is_err());
        assert_fee_custody(
          AssetRegistry::location_to_asset(Location::parent()).unwrap(),
          0,
          0,
        );

        // Separate synthetic proof controls: same transport head, different use values.
        // Only a matching link AND the authorized body can select an occurrence.
        let mut roots = Vec::new();
        for (record, expected) in [
          (None, None),
          (Some(links[31]), Some(31)),
          (Some(links[32]), None),
        ] {
          let (root, proof) = RelayStateSproofBuilder {
            para_id: para,
            dmq_mqc_head: Some(links[32]),
            additional_key_values: vec![(key.to_vec(), record.encode())],
            ..Default::default()
          }
          .into_state_root_and_proof();
          assert!(!roots.contains(&root));
          roots.push(root);
          let relay = RelayChainStateProof::new(para, root, proof).unwrap();
          assert_eq!(proven_head(&relay), proven_head(&transport));
          let used: Option<H256> = relay.read_entry(&key, None).unwrap();
          assert_eq!(used, record);
          let selected = observed
            .iter()
            .zip(full)
            .position(|(link, msg)| Some(*link) == used && msg.msg == bodies[31]);
          assert_eq!(selected, expected);
        }
      },
    );
  }
}
