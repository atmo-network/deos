//! Offline Root dry-run on an empty synthetic relay genesis. No native Rococo dispatch.
use codec::{DecodeAll, Encode};
use sp_core::{
  storage::{StateVersion, Storage},
  traits::{CallContext, CodeExecutor, RuntimeCode, WrappedRuntimeCode},
};
use std::{borrow::Cow, fs};
use xcm::{latest::prelude::*, VersionedAssetId, VersionedAssets, VersionedLocation, VersionedXcm};
use xcm_runtime_apis::dry_run::{CallDryRunEffects, Error};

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
  let fetcher = WrappedRuntimeCode(Cow::Borrowed(&code));
  let subject = RuntimeCode {
    code_fetcher: &fetcher,
    heap_pages: None,
    hash: sp_io::hashing::blake2_256(&code).to_vec(),
  };
  let executor = sc_executor::WasmExecutor::<sp_io::SubstrateHostFunctions>::builder().build();
  // TestExternalities::new replaces :code with empty bytes, even for an imported raw spec.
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
  for (id, size, allowed) in [
    (2000u32, 105_467, true),
    (2000, 105_468, false),
    (2001, 105_468, true),
  ] {
    let xcm = body(size);
    let dest = VersionedLocation::from(Location::new(0, [Parachain(id)]));
    let fee_id = AssetId(Location::here());
    let quote_args = (&dest, &xcm, VersionedAssetId::from(fee_id.clone())).encode();
    let response = call(&mut state, "XcmPaymentApi_query_delivery_fees", &quote_args);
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
    assert_eq!(
      root(&mut state),
      before,
      "quote must not enqueue or reserve"
    );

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
}
