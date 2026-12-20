//! Exact relay Wasm: body dry-runs, router admission and candidate output checks.
use codec::{DecodeAll, Encode};
use polkadot_primitives::{CandidateCommitments, Id, InboundDownwardMessage};
use sp_core::{
  storage::{StateVersion, Storage},
  traits::{CallContext, CodeExecutor, RuntimeCode, WrappedRuntimeCode},
};
use std::{borrow::Cow, fs};
use xcm::{latest::prelude::*, VersionedAssetId, VersionedAssets, VersionedLocation, VersionedXcm};
use xcm_runtime_apis::dry_run::{CallDryRunEffects, Error};

#[path = "wasm-discovery.rs"]
mod discovery;
#[path = "wasm-hrmp.rs"]
mod hrmp;
#[path = "wasm-scheduling.rs"]
mod scheduling;
mod sdk;
#[path = "wasm-slot.rs"]
mod slot;
#[path = "request-reads.rs"]
mod storage_trace;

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

// Only the processed count varies within a destination. Querying the runtime API does
// not submit a candidate; observe the entire eligible queue on both sides of the sweep.
fn check_processed_counts(id: u32, length: u32, mut read: impl FnMut(&str, &[u8]) -> Vec<u8>) {
  let dest = Id::from(id);
  let contents =
    |bytes: Vec<u8>| Vec::<InboundDownwardMessage>::decode_all(&mut &bytes[..]).unwrap();
  let before = contents(read("ParachainHost_dmq_contents", &dest.encode()));
  assert_eq!(before.len(), length as usize);
  assert!(before.iter().all(|m| m.sent_at == 0));
  for count in (0..=34).chain([u32::MAX]) {
    let outputs = CandidateCommitments {
      processed_downward_messages: count,
      hrmp_watermark: 0u32,
      ..Default::default()
    };
    let reply = read(
      "ParachainHost_check_validation_outputs",
      &(dest, outputs).encode(),
    );
    let accepted = bool::decode_all(&mut &reply[..]).unwrap();
    let expected = if length == 0 {
      count == 0
    } else {
      (1..=length).contains(&count)
    };
    assert_eq!(accepted, expected, "para={id} depth={length} count={count}");
  }
  assert_eq!(
    contents(read("ParachainHost_dmq_contents", &dest.encode())),
    before
  );
  println!("candidate outputs: para={id} depth={length}; 36 counts checked, queue unchanged");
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
fn main() {
  let args: Vec<_> = std::env::args_os().skip(1).collect();
  assert_eq!(args.len(), 3);
  let arm = args[2].to_str().unwrap();
  let slot_replay = matches!(
    arm,
    "slot"
      | "recovery"
      | "replacement"
      | "compound"
      | "direct-open"
      | "direct-accept"
      | "deposit-open"
      | "deposit-accept"
      | "zero-open"
      | "zero-accept"
      | "signed-size"
  );
  let depth = match arm {
    "empty" | "discovery-empty" => 0u32,
    "depth-32" | "discovery-32" => 32,
    "depth-33" | "discovery-33" | "scheduled-33" => 33,
    _ if slot_replay => 33,
    _ => panic!("unknown genesis arm: {arm}"),
  };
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
  if depth == 0 {
    // Only the DMP pallet storage version may exist before the first call.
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
  }
  let fetcher = WrappedRuntimeCode(Cow::Borrowed(&code));
  let subject = RuntimeCode {
    code_fetcher: &fetcher,
    heap_pages: None,
    hash: sp_io::hashing::blake2_256(&code).to_vec(),
  };
  let executor = sc_executor::WasmExecutor::<sp_io::SubstrateHostFunctions>::builder().build();
  // TestExternalities::new replaces :code with empty bytes, even for an imported raw spec.
  let replay = (slot_replay || matches!(arm, "discovery-33" | "scheduled-33")).then(|| {
    sp_io::TestExternalities::new_with_code_and_state(&code, storage.clone(), StateVersion::V1)
  });
  let mut state =
    sp_io::TestExternalities::new_with_code_and_state(&code, storage, StateVersion::V1);
  state.execute_with(|| assert_eq!(&sp_io::storage::get(b":code").unwrap()[..], code.as_slice()));
  let root =
    |s: &mut sp_io::TestExternalities| s.execute_with(|| sp_io::storage::root(StateVersion::V1));
  let before = root(&mut state);
  let call = |state: &mut sp_io::TestExternalities, method: &str, input: &[u8]| {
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
  if slot_replay {
    slot::check(&mut state, &mut replay.unwrap(), arm, call);
    return;
  }
  if arm == "discovery-empty" {
    hrmp::unknown_versions(&mut state, call);
    return;
  }
  if arm.starts_with("discovery-") || arm == "scheduled-33" {
    let parent = scheduling::genesis_header(&mut state);
    discovery::check(&mut state, depth, parent.hash(), call);
    if let Some(mut replay) = replay {
      scheduling::check(
        &mut state,
        &mut replay,
        &parent,
        arm == "scheduled-33",
        call,
      );
    }
    return;
  }
  let mut check = |id, length| {
    check_processed_counts(id, length, |method, input| {
      let response = call(&mut state, method, input);
      assert_eq!(root(&mut state), before, "{method} changed state");
      response
    })
  };
  check(2000, depth);
  if depth != 0 {
    // At 32 only para 2001 has sent an open request to 1032; at 33 both senders have.
    check(1032, if depth == 32 { 1 } else { 2 });
    check(1033, 0);
  }
  let quote = |state: &mut sp_io::TestExternalities,
               dest: &VersionedLocation,
               xcm: &VersionedXcm<()>,
               allowed: bool| {
    check_quote(dest, xcm, allowed, |method, args| call(state, method, args));
    assert_eq!(root(state), before, "quote must not enqueue or reserve");
  };

  if depth != 0 {
    // Inspect the actual guest DMQ. DryRunApi clears it before dispatch and cannot serve this check.
    for (id, count, allowed) in [(2000u32, depth, depth == 32), (2001, 33, true)] {
      let expected: Vec<_> = (1000..1000 + count)
        .map(|recipient| {
          let msg = VersionedXcm::from(Xcm::<()>(vec![HrmpChannelAccepted { recipient }]));
          (0u32, msg.encode())
        })
        .collect();
      let contents = |s: &mut sp_io::TestExternalities| {
        let bytes = call(s, "ParachainHost_dmq_contents", &id.encode());
        Vec::<(u32, Vec<u8>)>::decode_all(&mut &bytes[..]).unwrap()
      };
      assert_eq!(contents(&mut state), expected);
      let dest = VersionedLocation::from(Location::new(0, [Parachain(id)]));
      for msg in [
        VersionedXcm::from(Xcm::<()>(vec![SetTopic([7; 32])])),
        body(105_467),
      ] {
        quote(&mut state, &dest, &msg, allowed);
        println!(
          "quote: para={id} depth={count} body={} allowed={allowed}",
          msg.encoded_size()
        );
      }
      assert_eq!(contents(&mut state), expected);
      assert_eq!(root(&mut state), before);
    }
    if depth == 32 {
      // This genesis already contains the established 2000 -> 1000 channel.
      hrmp::close(&mut state, call);
    }
    return;
  }
  for (id, size, allowed) in [
    (2000u32, 105_467, true),
    (2000, 105_468, false),
    (2001, 105_468, true),
  ] {
    let xcm = body(size);
    let dest = VersionedLocation::from(Location::new(0, [Parachain(id)]));
    quote(&mut state, &dest, &xcm, allowed);

    // Compare the direct Root wrapper with Root XcmPallet::send (router validate and deliver).
    // Both receive the same versioned body with an explicit topic, so routing adds no bytes.
    for (name, pallet, expected_error, args) in [
      ("sudo", 250, 2, ([250u8, 4], id, &xcm).encode()),
      ("router", 99, 1, ([99u8, 0], &dest, &xcm).encode()),
    ] {
      let input = [[0u8, 0].as_slice(), &args, &xcm::latest::VERSION.encode()].concat();
      let response = call(&mut state, "DryRunApi_dry_run_call", &input);
      let effects = Result::<CallDryRunEffects<()>, Error>::decode_all(&mut &response[..])
        .unwrap()
        .unwrap();
      assert!(effects.emitted_events.is_empty() && effects.local_xcm.is_none());
      if allowed {
        effects.execution_result.unwrap();
        assert_eq!(
          effects.forwarded_xcms,
          vec![(dest.clone(), vec![xcm.clone()])]
        );
      } else {
        let error = effects.execution_result.unwrap_err().error;
        assert!(
          matches!(error, sp_runtime::DispatchError::Module(m)
          if m.index == pallet && m.error == [expected_error,0,0,0]),
          "{name}: {error:?}"
        );
        assert!(effects.forwarded_xcms.is_empty());
      }
      assert_eq!(root(&mut state), before);
      println!("{name}: para={id} body={size} forwarded={allowed}");
    }
  }
  hrmp::compound(&mut state, call);
}
