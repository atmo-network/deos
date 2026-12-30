//! Caller-bound SDK benchmark conformance. The caller owns the parent and row oracles.

use codec::{DecodeAll, Encode};
use polkadot_sdk::{
  frame_benchmarking::{
    BenchmarkBatch, BenchmarkConfig, BenchmarkList, BenchmarkParameter, BenchmarkResult,
  },
  frame_support::traits::StorageInfo,
  sp_core::traits::{CallContext, RuntimeCode, WrappedRuntimeCode},
  sp_externalities::Extensions,
  sp_runtime::traits::{BlakeTwo256, Hash},
  sp_state_machine::{OverlayedChanges, StateMachine},
  sp_trie::proof_size_extension::ProofSizeExt,
  sp_version::RuntimeVersion,
};
use sc_executor::{HeapAllocStrategy, WasmExecutor};
use std::{borrow::Cow, ffi::OsString};

type Host = sc_client_db::BenchmarkingState<BlakeTwo256>;
type HostFunctions = (
  polkadot_sdk::sp_io::SubstrateHostFunctions,
  polkadot_sdk::frame_benchmarking::benchmarking::HostFunctions,
  cumulus_primitives_proof_size_hostfunction::storage_proof_size::HostFunctions,
);

fn digest(bytes: &[u8]) -> String {
  polkadot_sdk::sp_io::hashing::sha2_256(bytes)
    .iter()
    .map(|byte| format!("{byte:02x}"))
    .collect()
}

fn read_bound_wasm(path: Option<OsString>, expected: Option<OsString>) -> Result<Vec<u8>, String> {
  let path = path.ok_or("Wasm path is required")?;
  let expected = expected
    .ok_or("Wasm SHA-256 is required")?
    .into_string()
    .map_err(|_| "Wasm digest must be lowercase ASCII hex")?;
  if expected.len() != 64
    || !expected
      .bytes()
      .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
  {
    return Err("Wasm digest must contain 64 lowercase hex digits".into());
  }
  let code = std::fs::read(path).map_err(|error| format!("Explicit Wasm input: {error}"))?;
  if digest(&code) != expected {
    return Err("Explicit Wasm SHA-256 mismatch".into());
  }
  Ok(code)
}

#[test]
fn artifact_input_refuses_missing_malformed_and_mismatched_identity() {
  let source = OsString::from(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/src/tests/common/benchmark_wasm.rs"
  ));
  assert!(read_bound_wasm(None, Some("0".repeat(64).into())).is_err());
  assert!(read_bound_wasm(Some(source.clone()), None).is_err());
  for value in [
    "".into(),
    "0".repeat(63),
    "G".repeat(64),
    "A".repeat(64),
    format!("{}\n", "0".repeat(64)),
  ] {
    assert!(read_bound_wasm(Some(source.clone()), Some(value.into())).is_err());
  }
  let bytes = std::fs::read(&source).unwrap();
  let actual = digest(&bytes);
  let mut mismatch = actual.clone();
  mismatch.replace_range(..1, if actual.starts_with('0') { "1" } else { "0" });
  assert_eq!(
    read_bound_wasm(Some(source.clone()), Some(mismatch.into())).unwrap_err(),
    "Explicit Wasm SHA-256 mismatch"
  );
  assert_eq!(
    read_bound_wasm(Some(source), Some(actual.into())).unwrap(),
    bytes
  );
}

pub(crate) struct BenchmarkWasm {
  wasm: Vec<u8>,
  executor: WasmExecutor<HostFunctions>,
}

impl BenchmarkWasm {
  pub(crate) fn load(variable: &str) -> Self {
    assert!(
      std::env::var_os("RUST_LOG").is_none() && std::env::var_os("RUNTIME_LOG").is_none(),
      "Unset timing trace selectors for conformance"
    );
    let wasm = read_bound_wasm(
      std::env::var_os(variable),
      std::env::var_os(format!("{variable}_SHA256")),
    )
    .unwrap_or_else(|error| panic!("{variable}: {error}"));
    // Offchain benchmark APIs use the executor's offchain allocator, not RuntimeCode.heap_pages.
    let executor = WasmExecutor::<HostFunctions>::builder()
      .with_onchain_heap_alloc_strategy(HeapAllocStrategy::Static { extra_pages: 8192 })
      .with_offchain_heap_alloc_strategy(HeapAllocStrategy::Static { extra_pages: 8192 })
      .build();
    Self { wasm, executor }
  }

  pub(crate) fn sha256(&self) -> String {
    digest(&self.wasm)
  }

  fn call<R: DecodeAll>(&self, host: &Host, method: &str, input: &[u8]) -> R {
    let code_fetcher = WrappedRuntimeCode(Cow::Borrowed(&self.wasm));
    let code = RuntimeCode {
      code_fetcher: &code_fetcher,
      heap_pages: Some(8192),
      hash: BlakeTwo256::hash(&self.wasm).as_bytes().to_vec(),
    };
    let mut extensions = Extensions::default();
    extensions.register(ProofSizeExt::new(
      host.recorder().expect("SDK recorder is required"),
    ));
    let mut overlay = OverlayedChanges::default();
    let bytes = StateMachine::new(
      host,
      &mut overlay,
      &self.executor,
      method,
      input,
      &mut extensions,
      &code,
      CallContext::Offchain,
      crate::VERSION.state_version(),
    )
    .execute()
    .unwrap_or_else(|error| panic!("Wasm {method} execution: {error}"));
    R::decode_all(&mut bytes.as_slice())
      .unwrap_or_else(|error| panic!("Wasm {method} decode: {error}"))
  }

  pub(crate) fn check_version(&self, host: &Host) {
    let mut version: RuntimeVersion = self.call(host, "Core_version", &[]);
    let mut expected = crate::VERSION;
    version.apis.to_mut().sort_unstable();
    expected.apis.to_mut().sort_unstable();
    assert_eq!(version, expected, "actual Wasm Core/API coordinate");
  }

  pub(crate) fn metadata(
    &self,
    host: &Host,
    extra: bool,
  ) -> (Vec<BenchmarkList>, Vec<StorageInfo>) {
    self.call(host, "Benchmark_benchmark_metadata", &extra.encode())
  }

  /// Check one componentless selection against both inventories on a disposable backend.
  pub(crate) fn check_inventory<P: polkadot_sdk::frame_benchmarking::Benchmarking>(
    &self,
    parent: &polkadot_sdk::sp_core::storage::Storage,
    pallet: &[u8],
    instance: &[u8],
    regular: &[&str],
    extras: &[&str],
  ) {
    super::with_benchmarking_host(parent.clone(), |host| {
      self.check_version(host);
      for extra in [false, true] {
        let (list, _) = self.metadata(host, extra);
        let mut matches = list.iter().filter(|item| item.pallet == pallet);
        let entry = matches.next().expect("benchmark pallet missing");
        assert!(matches.next().is_none());
        assert_eq!(entry.instance, instance);
        assert_eq!(entry.benchmarks, P::benchmarks(extra));
        for name in regular.iter().chain(extras) {
          let mut selected = entry
            .benchmarks
            .iter()
            .filter(|b| b.name == name.as_bytes());
          if extra || regular.contains(name) {
            assert!(
              selected
                .next()
                .unwrap_or_else(|| panic!("missing {name}"))
                .components
                .is_empty()
            );
          }
          assert!(selected.next().is_none(), "unexpected or repeated {name}");
        }
      }
    });
  }

  /// Compare fresh API backends on the same parent and whitelist, never SDK timings.
  /// Only the verification-off row describes body access; both must save the same proof.
  pub(crate) fn check_case(
    &self,
    parent: &polkadot_sdk::sp_core::storage::Storage,
    pallet: &[u8],
    instance: &[u8],
    name: &str,
    components: &[(BenchmarkParameter, u32)],
    check: impl Fn(bool, &BenchmarkResult),
  ) {
    use polkadot_sdk::frame_benchmarking::runtime_decl_for_benchmark::Benchmark;

    let mut body_proof = None;
    for verify in [false, true] {
      let config = BenchmarkConfig {
        pallet: pallet.to_vec(),
        instance: instance.to_vec(),
        benchmark: name.as_bytes().to_vec(),
        selected_components: components.to_vec(),
        verify,
        internal_repeats: 1,
      };
      let run = |wasm: bool| {
        super::with_benchmarking_host(parent.clone(), |host| {
          let mut rows = if wasm {
            self.dispatch(host, &config)
          } else {
            let batches =
              <crate::Runtime as Benchmark<crate::Block>>::dispatch_benchmark(config.clone())
                .unwrap();
            checked_rows(&config, batches)
          };
          super::assert_benchmark_parent(host, parent, name);
          assert_eq!(rows.len(), 1, "{name}");
          let mut row = rows.pop().unwrap();
          assert_eq!(row.components, components, "{name}");
          check(verify, &row);
          row.keys.sort_unstable();
          (
            row.proof_size,
            [row.reads, row.repeat_reads, row.writes, row.repeat_writes],
            row.keys,
          )
        })
      };
      let native = run(false);
      let observed = run(true);
      assert_eq!(observed, native, "{name} verify={verify}");
      if verify {
        assert_eq!(
          body_proof,
          Some(observed.0),
          "{name}: verification moved the proof boundary"
        );
      } else {
        body_proof = Some(observed.0);
        println!(
          "WASM_BENCHMARK_BODY {name} proof={} db={:?} prefixes={} components={components:?}",
          observed.0,
          observed.1,
          observed.2.len()
        );
      }
    }
  }

  pub(crate) fn try_dispatch(
    &self,
    host: &Host,
    config: &BenchmarkConfig,
  ) -> Result<Vec<BenchmarkResult>, String> {
    let batches: Result<Vec<BenchmarkBatch>, String> =
      self.call(host, "Benchmark_dispatch_benchmark", &config.encode());
    batches.map(|rows| checked_rows(config, rows))
  }

  pub(crate) fn dispatch(&self, host: &Host, config: &BenchmarkConfig) -> Vec<BenchmarkResult> {
    self
      .try_dispatch(host, config)
      .unwrap_or_else(|error| panic!("Wasm benchmark API: {error}"))
  }
}

fn checked_rows(
  config: &BenchmarkConfig,
  mut batches: Vec<BenchmarkBatch>,
) -> Vec<BenchmarkResult> {
  assert_eq!(batches.len(), 1);
  let batch = batches.pop().unwrap();
  assert_eq!(batch.pallet, config.pallet);
  assert_eq!(batch.instance, config.instance);
  assert_eq!(batch.benchmark, config.benchmark);
  for row in &batch.results {
    assert!(
      !row
        .keys
        .iter()
        .any(|(key, _, _, _)| key == b"Benchmark Override"),
      "overrides are not source conformance"
    );
  }
  batch.results
}
