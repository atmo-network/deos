//! Minimal closed-profile guest execution: block initialization, candidate output and body boundary.
use codec::{Compact, Decode, DecodeAll, Encode};
use polkadot_primitives::{
  CandidateCommitments, Hash, Header, Id, InboundDownwardMessage, InboundHrmpMessage, InherentData,
  PARACHAINS_INHERENT_IDENTIFIER,
};
use sp_core::{
  sr25519,
  storage::{StateVersion, Storage},
  traits::{CallContext, CodeExecutor, RuntimeCode, WrappedRuntimeCode},
  Pair as _,
};
use sp_io::TestExternalities;
use sp_runtime::{
  generic::{Block, Era},
  traits::{AccountIdConversion as _, BlakeTwo256, Hash as _},
  ApplyExtrinsicResult, DispatchError, ExtrinsicInclusionMode, MultiAddress, MultiSignature,
  OpaqueExtrinsic,
};
use std::{borrow::Cow, collections::BTreeMap, fs};
use xcm::{latest::prelude::*, VersionedAssetId, VersionedAssets, VersionedLocation, VersionedXcm};
use xcm_runtime_apis::dry_run::{CallDryRunEffects, Error};

#[derive(Debug, Decode)]
enum RelayEvent {
  #[codec(index = 99)]
  XcmPallet(XcmEvent),
}

#[allow(dead_code)]
#[derive(Debug, Decode)]
enum XcmEvent {
  #[codec(index = 1)]
  Sent {
    origin: Location,
    destination: Location,
    message: Xcm<()>,
    message_id: [u8; 32],
  },
}

#[derive(Decode)]
#[allow(dead_code)]
struct RuntimeVersion {
  spec_name: String,
  impl_name: String,
  authoring_version: u32,
  spec_version: u32,
  impl_version: u32,
  apis: Vec<([u8; 8], u32)>,
  transaction_version: u32,
  system_version: u8,
}

fn body(size: usize) -> VersionedXcm<()> {
  let make = |n| {
    VersionedXcm::from(Xcm(vec![
      ExpectPallet {
        index: 0,
        name: vec![b'x'; n],
        module_name: vec![],
        crate_major: 0,
        min_crate_minor: 0,
      },
      SetTopic([42; 32]),
    ]))
  };
  let n = size - 128;
  let overhead = make(n).encoded_size() - n;
  let body = make(size - overhead);
  assert_eq!(body.encoded_size(), size);
  body.check_is_decodable().unwrap();
  body
}

fn check_quote(
  dest: &VersionedLocation,
  xcm: &VersionedXcm<()>,
  allowed: bool,
  call: impl FnOnce(&str, &[u8]) -> Vec<u8>,
) {
  let fee_id = AssetId(Location::here());
  let quote_args = (dest, xcm, VersionedAssetId::from(fee_id.clone())).encode();
  let response = call("XcmPaymentApi_query_delivery_fees", &quote_args);
  let quote =
    Result::<VersionedAssets, xcm_runtime_apis::fees::Error>::decode_all(&mut &response[..])
      .unwrap();
  if allowed {
    let fees = Assets::try_from(quote.unwrap()).unwrap();
    assert!(
      matches!(fees.inner().as_slice(), [Asset { id, fun: Fungible(amount) }]
        if id == &fee_id && *amount > 0)
    );
  } else {
    assert_eq!(
      quote.unwrap_err(),
      xcm_runtime_apis::fees::Error::Unroutable
    );
  }
}

fn signed_extrinsic(
  genesis: Hash,
  parent: &Header,
  version: &RuntimeVersion,
  pair: &sr25519::Pair,
  nonce: u32,
  function: impl Encode,
) -> OpaqueExtrinsic {
  let era = Era::mortal(4, parent.number.into());
  assert_eq!(
    era.birth(u64::from(parent.number) + 1),
    u64::from(parent.number)
  );
  let extra = (era, Compact(nonce), Compact(0u128), 0u8);
  let implicit = (
    version.spec_version,
    version.transaction_version,
    genesis,
    parent.hash(),
    None::<[u8; 32]>,
  );
  let payload = (&function, extra, implicit).encode();
  let signed = if payload.len() > 256 {
    pair.sign(&sp_io::hashing::blake2_256(&payload))
  } else {
    pair.sign(&payload)
  };
  let signer = MultiAddress::<sp_runtime::AccountId32, ()>::Id(pair.public().into());
  let signature = MultiSignature::from(signed);
  OpaqueExtrinsic::from_blob((0x84u8, signer, signature, extra, function).encode())
}

fn hrmp_storage(state: &mut TestExternalities) -> BTreeMap<Vec<u8>, Vec<u8>> {
  state.execute_with(|| {
    let prefix = sp_io::hashing::twox_128(b"Hrmp");
    let mut entries = BTreeMap::new();
    let mut cursor = prefix.to_vec();
    while let Some(key) = sp_io::storage::next_key(&cursor) {
      if !key.starts_with(&prefix) {
        break;
      }
      if let Some(value) = sp_io::storage::get(&key) {
        entries.insert(key.clone(), value.to_vec());
      }
      cursor = key;
    }
    entries
  })
}

fn main() {
  let args: Vec<_> = std::env::args_os().skip(1).collect();
  assert_eq!(args.len(), 2);
  let code = fs::read(&args[0]).unwrap();
  let raw: serde_json::Value = serde_json::from_slice(&fs::read(&args[1]).unwrap()).unwrap();
  assert_eq!(
    raw["genesis"]["raw"]["childrenDefault"],
    serde_json::json!({})
  );
  let mut storage = Storage::default();
  for (k, v) in raw["genesis"]["raw"]["top"].as_object().unwrap() {
    let bytes = |s: &str| hex::decode(s.strip_prefix("0x").unwrap()).unwrap();
    storage.top.insert(bytes(k), bytes(v.as_str().unwrap()));
  }
  assert_eq!(storage.top.get(b":code".as_slice()), Some(&code));

  // The closed empty genesis has only the DMP storage version before execution.
  let prefix = sp_io::hashing::twox_128(b"Dmp");
  let dmp_keys: Vec<_> = storage
    .top
    .iter()
    .filter(|(k, _)| k.starts_with(&prefix))
    .collect();
  assert_eq!(dmp_keys.len(), 1);
  let (k, v) = dmp_keys[0];
  assert_eq!(
    hex::encode(k),
    "63f78c98723ddc9073523ef3beefda0c4e7b9012096b41c4eb3aaf947f6ea429"
  );
  assert_eq!(v.as_slice(), [1, 0]);

  let fetcher = WrappedRuntimeCode(Cow::Borrowed(&code));
  let subject = RuntimeCode {
    code_fetcher: &fetcher,
    heap_pages: None,
    hash: sp_io::hashing::blake2_256(&code).to_vec(),
  };
  let executor = sc_executor::WasmExecutor::<sp_io::SubstrateHostFunctions>::builder().build();
  let baseline = storage.clone();
  let mut state = TestExternalities::new_with_code_and_state(&code, storage, StateVersion::V1);
  state.execute_with(|| assert_eq!(&sp_io::storage::get(b":code").unwrap()[..], code.as_slice()));

  let root = |s: &mut TestExternalities| s.execute_with(|| sp_io::storage::root(StateVersion::V1));
  let call = |state: &mut TestExternalities, method: &str, input: &[u8]| {
    let (result, native) = executor.call(
      &mut state.ext(),
      &subject,
      method,
      input,
      CallContext::Onchain { import: false },
    );
    assert!(!native);
    result.unwrap()
  };

  let version =
    RuntimeVersion::decode_all(&mut &call(&mut state, "Core_version", &[])[..]).unwrap();
  assert_eq!(version.spec_name, "rococo");
  assert_eq!(version.impl_name, "parity-rococo-v2.0");
  assert_eq!(version.authoring_version, 0);
  assert_eq!(version.spec_version, 1_026_001);
  assert_eq!(version.impl_version, 0);
  assert_eq!(version.transaction_version, 26);
  assert_eq!(version.system_version, 1);
  println!("core version: spec_version={}", version.spec_version);

  let genesis_root = root(&mut state);
  let genesis = Header {
    number: 0,
    parent_hash: Default::default(),
    state_root: Hash::decode_all(&mut &genesis_root[..]).unwrap(),
    extrinsics_root: BlakeTwo256::ordered_trie_root(Vec::<Vec<u8>>::new(), StateVersion::V1),
    digest: Default::default(),
  };
  let block1 = Header {
    number: 1,
    parent_hash: genesis.hash(),
    ..genesis.clone()
  };
  let reply = call(&mut state, "Core_initialize_block", &block1.encode());
  assert_eq!(
    ExtrinsicInclusionMode::decode_all(&mut &reply[..]).unwrap(),
    ExtrinsicInclusionMode::AllExtrinsics
  );
  let initialized = root(&mut state);
  println!("block 1 initialized: root={}", hex::encode(&initialized));

  let para = Id::from(2000u32);
  let dmq = call(&mut state, "ParachainHost_dmq_contents", &para.encode());
  assert!(Vec::<InboundDownwardMessage>::decode_all(&mut &dmq[..])
    .unwrap()
    .is_empty());
  for count in (0..=34).chain([u32::MAX]) {
    let outputs = CandidateCommitments {
      processed_downward_messages: count,
      hrmp_watermark: 1u32,
      ..Default::default()
    };
    let response = call(
      &mut state,
      "ParachainHost_check_validation_outputs",
      &(para, outputs).encode(),
    );
    assert_eq!(
      bool::decode_all(&mut &response[..]).unwrap(),
      count == 0,
      "empty DMP count={count}"
    );
  }
  assert_eq!(root(&mut state), initialized);
  println!("candidate outputs: empty DMP accepts only processed_downward_messages=0");

  let dest = VersionedLocation::from(Location::new(0, [Parachain(2000u32)]));
  for (size, allowed) in [(12_283usize, true), (12_284, false)] {
    let xcm = body(size);
    check_quote(&dest, &xcm, allowed, |method, input| {
      call(&mut state, method, input)
    });
    assert_eq!(root(&mut state), initialized);
    for (name, pallet, expected_error, args) in [
      ("wrapper", 250, 2, ([250u8, 4], 2000u32, &xcm).encode()),
      ("router", 99, 1, ([99u8, 0], &dest, &xcm).encode()),
    ] {
      let input = [[0u8, 0].as_slice(), &args, &xcm::latest::VERSION.encode()].concat();
      let response = call(&mut state, "DryRunApi_dry_run_call", &input);
      let effects = Result::<CallDryRunEffects<RelayEvent>, Error>::decode_all(&mut &response[..])
        .unwrap()
        .unwrap();
      assert!(effects.local_xcm.is_none());
      if allowed {
        effects.execution_result.unwrap();
        if name == "router" {
          assert_eq!(effects.emitted_events.len(), 1);
          assert!(matches!(
            &effects.emitted_events[0],
            RelayEvent::XcmPallet(XcmEvent::Sent {
              origin,
              destination,
              message,
              ..
            }) if origin == &Location::here() && destination == &Location::new(0, [Parachain(2000u32)]) && message == &Xcm::<()>::try_from(xcm.clone()).unwrap()
          ));
        } else {
          assert!(effects.emitted_events.is_empty());
        }
        assert_eq!(
          effects.forwarded_xcms,
          vec![(dest.clone(), vec![xcm.clone()])]
        );
      } else {
        assert!(effects.emitted_events.is_empty());
        let error = effects.execution_result.unwrap_err().error;
        assert!(
          matches!(error, DispatchError::Module(m)
            if m.index == pallet && m.error == [expected_error, 0, 0, 0]),
          "{name}: {error:?}"
        );
        assert!(effects.forwarded_xcms.is_empty());
      }
      assert_eq!(root(&mut state), initialized);
      println!("{name}: para=2000 body={size} forwarded={allowed}");
    }
    println!("quote: para=2000 body={size} allowed={allowed}");
  }

  // HRMP requires native Origin::Parachain(id). Exercise both root and the signed sovereign
  // account of para 2000 directly, without committing anything for this probe.
  let hrmp_account: sp_runtime::AccountId32 = Id::from(2000u32).into_account_truncating();
  let hrmp_account_bytes = hrmp_account.encode();
  assert_eq!(hrmp_account_bytes.len(), 32);
  let hrmp_call = ([60u8, 0], 1000u32, 8u32, 4096u32);
  let hrmp_args = hrmp_call.encode();
  let hrmp_origins = [
    ("root", vec![0u8, 0]),
    (
      "signed-sovereign",
      [&[0u8, 1][..], hrmp_account_bytes.as_slice()].concat(),
    ),
  ];
  for (name, origin) in hrmp_origins {
    let input = [
      origin.as_slice(),
      &hrmp_args,
      &xcm::latest::VERSION.encode(),
    ]
    .concat();
    let response = call(&mut state, "DryRunApi_dry_run_call", &input);
    let effects = Result::<CallDryRunEffects<RelayEvent>, Error>::decode_all(&mut &response[..])
      .unwrap()
      .unwrap();
    assert!(effects.local_xcm.is_none());
    assert!(effects.emitted_events.is_empty());
    assert!(effects.forwarded_xcms.is_empty());
    assert_eq!(
      effects.execution_result.unwrap_err().error,
      DispatchError::BadOrigin,
      "{name}"
    );
    assert_eq!(root(&mut state), initialized);
    println!("hrmp origin dry-run: {name} BadOrigin");
  }

  // Author a block-1 transition through a real signed sudo extrinsic: one bounded DMP body
  // queues, the next refused body is included but leaves the queue unchanged.
  let alice = sr25519::Pair::from_string("//Alice", None).unwrap();
  let xcm_small = body(12_283);
  let xcm_large = body(12_284);
  let sudo = [255u8, 0];
  let call_small = (sudo, ([250u8, 4], 2000u32, &xcm_small));
  let call_large = (sudo, ([250u8, 4], 2000u32, &xcm_large));
  let paras_inherent = InherentData {
    parent_header: genesis.clone(),
    bitfields: Vec::new(),
    backed_candidates: Vec::new(),
    disputes: Vec::new(),
  };
  let inputs = BTreeMap::from([
    (*b"timstap0", 0u64.encode()),
    (PARACHAINS_INHERENT_IDENTIFIER, paras_inherent.encode()),
  ]);
  let before_inherent = root(&mut state);
  state.execute_with(sp_io::storage::start_transaction);
  let generated = call(
    &mut state,
    "BlockBuilder_inherent_extrinsics",
    &inputs.encode(),
  );
  state.execute_with(sp_io::storage::rollback_transaction);
  assert_eq!(root(&mut state), before_inherent);
  let mut xts = Vec::<OpaqueExtrinsic>::decode_all(&mut &generated[..]).unwrap();
  assert_eq!(xts.len(), 2);
  assert_eq!(
    &xts[1].inner()[1..3],
    &[54, 0],
    "expected ParaInherent::enter"
  );
  assert_eq!(&xts[0].inner()[1..3], &[2, 0], "expected Timestamp::set");
  let small_xt = signed_extrinsic(genesis.hash(), &genesis, &version, &alice, 0, call_small);
  let large_xt = signed_extrinsic(genesis.hash(), &genesis, &version, &alice, 1, call_large);
  xts.push(small_xt);
  xts.push(large_xt);
  for (index, xt) in xts.iter().enumerate() {
    let out = call(&mut state, "BlockBuilder_apply_extrinsic", &xt.encode());
    let dispatch = ApplyExtrinsicResult::decode_all(&mut &out[..])
      .unwrap()
      .unwrap();
    assert_eq!(dispatch, Ok(()), "authored extrinsic {index}");
  }
  let dmq = call(&mut state, "ParachainHost_dmq_contents", &para.encode());
  let messages = Vec::<InboundDownwardMessage>::decode_all(&mut &dmq[..]).unwrap();
  assert_eq!(messages.len(), 1);
  assert_eq!(messages[0].sent_at, 1);
  assert_eq!(messages[0].msg, xcm_small.encode());
  for count in (0..=2).chain([u32::MAX]) {
    let outputs = CandidateCommitments {
      processed_downward_messages: count,
      hrmp_watermark: 1u32,
      ..Default::default()
    };
    let response = call(
      &mut state,
      "ParachainHost_check_validation_outputs",
      &(para, outputs).encode(),
    );
    assert_eq!(
      bool::decode_all(&mut &response[..]).unwrap(),
      count == 1,
      "authored DMP count={count}"
    );
  }
  let out = call(&mut state, "BlockBuilder_finalize_block", &[]);
  let header = Header::decode_all(&mut &out[..]).unwrap();
  assert_eq!(header.number, 1);
  assert_eq!(header.parent_hash, genesis.hash());
  assert_eq!(
    header.state_root,
    Hash::decode_all(&mut &root(&mut state)[..]).unwrap()
  );
  // Runtime system_version=1 pins the extrinsic trie root to V0 while state stays V1.
  let expected_extrinsics_root = BlakeTwo256::ordered_trie_root(
    xts.iter().map(|xt| xt.encode()).collect::<Vec<_>>(),
    StateVersion::V0,
  );
  assert_eq!(header.extrinsics_root, expected_extrinsics_root);
  let final_root = header.state_root;
  println!(
    "authored block 1: queued_dmp=1 sent_at=1 body={} refused_body={} root={} extrinsics_root={}",
    xcm_small.encoded_size(),
    xcm_large.encoded_size(),
    hex::encode(final_root),
    hex::encode(header.extrinsics_root)
  );
  let mut replay =
    TestExternalities::new_with_code_and_state(&code, baseline.clone(), StateVersion::V1);
  let block = Block {
    header,
    extrinsics: xts,
  };
  let out = call(&mut replay, "Core_execute_block", &block.encode());
  <()>::decode_all(&mut &out[..]).unwrap();
  assert_eq!(
    Hash::decode_all(&mut &root(&mut replay)[..]).unwrap(),
    final_root
  );
  println!(
    "authored block 1 re-executed from fresh genesis root={}",
    hex::encode(final_root)
  );

  // Fresh block-1 control: signed sudo_as from para 2000's sovereign account cannot obtain the
  // native child-parachain origin required by Hrmp, so the committed call leaves Hrmp untouched.
  let hrmp_who = MultiAddress::<sp_runtime::AccountId32, ()>::Id(hrmp_account);
  let hrmp_function = ([255u8, 3], hrmp_who, hrmp_call);
  let mut blocker =
    TestExternalities::new_with_code_and_state(&code, baseline.clone(), StateVersion::V1);
  let reply = call(&mut blocker, "Core_initialize_block", &block1.encode());
  assert_eq!(
    ExtrinsicInclusionMode::decode_all(&mut &reply[..]).unwrap(),
    ExtrinsicInclusionMode::AllExtrinsics
  );
  assert_eq!(root(&mut blocker), initialized);
  let hrmp_before_inherent = root(&mut blocker);
  blocker.execute_with(sp_io::storage::start_transaction);
  let hrmp_generated = call(
    &mut blocker,
    "BlockBuilder_inherent_extrinsics",
    &inputs.encode(),
  );
  blocker.execute_with(sp_io::storage::rollback_transaction);
  assert_eq!(root(&mut blocker), hrmp_before_inherent);
  let mut hrmp_xts = Vec::<OpaqueExtrinsic>::decode_all(&mut &hrmp_generated[..]).unwrap();
  assert_eq!(hrmp_xts.len(), 2);
  for (index, xt) in hrmp_xts.iter().enumerate() {
    let out = call(&mut blocker, "BlockBuilder_apply_extrinsic", &xt.encode());
    let dispatch = ApplyExtrinsicResult::decode_all(&mut &out[..])
      .unwrap()
      .unwrap();
    assert_eq!(dispatch, Ok(()), "HRMP probe inherent {index}");
  }
  let before_hrmp = hrmp_storage(&mut blocker);
  let hrmp_xt = signed_extrinsic(genesis.hash(), &genesis, &version, &alice, 0, hrmp_function);
  let out = call(
    &mut blocker,
    "BlockBuilder_apply_extrinsic",
    &hrmp_xt.encode(),
  );
  let dispatch = ApplyExtrinsicResult::decode_all(&mut &out[..])
    .unwrap()
    .unwrap();
  assert_eq!(dispatch, Ok(()), "HRMP probe sudo_as extrinsic");
  let after_hrmp = hrmp_storage(&mut blocker);
  assert_eq!(before_hrmp, after_hrmp);
  for id in [1000u32, 2000] {
    let response = call(
      &mut blocker,
      "ParachainHost_inbound_hrmp_channels_contents",
      &Id::from(id).encode(),
    );
    let contents =
      BTreeMap::<Id, Vec<InboundHrmpMessage<u32>>>::decode_all(&mut &response[..]).unwrap();
    assert!(contents.is_empty(), "inbound HRMP contents for {id}");
  }
  hrmp_xts.push(hrmp_xt);
  let out = call(&mut blocker, "BlockBuilder_finalize_block", &[]);
  let blocker_header = Header::decode_all(&mut &out[..]).unwrap();
  assert_eq!(blocker_header.number, 1);
  assert_eq!(blocker_header.parent_hash, genesis.hash());
  assert_eq!(
    blocker_header.state_root,
    Hash::decode_all(&mut &root(&mut blocker)[..]).unwrap()
  );
  let expected_extrinsics_root = BlakeTwo256::ordered_trie_root(
    hrmp_xts.iter().map(|xt| xt.encode()).collect::<Vec<_>>(),
    StateVersion::V0,
  );
  assert_eq!(blocker_header.extrinsics_root, expected_extrinsics_root);
  let blocker_root = blocker_header.state_root;
  println!(
    "authored HRMP origin blocker: signed sudo_as para=2000 sovereign included, hrmp_keys={}, root={} extrinsics_root={}",
    before_hrmp.len(),
    hex::encode(blocker_root),
    hex::encode(blocker_header.extrinsics_root)
  );
  let mut blocker_replay =
    TestExternalities::new_with_code_and_state(&code, baseline, StateVersion::V1);
  let hrmp_block = Block {
    header: blocker_header,
    extrinsics: hrmp_xts,
  };
  let out = call(
    &mut blocker_replay,
    "Core_execute_block",
    &hrmp_block.encode(),
  );
  <()>::decode_all(&mut &out[..]).unwrap();
  assert_eq!(
    Hash::decode_all(&mut &root(&mut blocker_replay)[..]).unwrap(),
    blocker_root
  );
  println!(
    "authored HRMP origin blocker re-executed from fresh genesis root={}",
    hex::encode(blocker_root)
  );
  println!("PASS closed guest executable body boundary (native=false, no PVF or qualification)");
}
