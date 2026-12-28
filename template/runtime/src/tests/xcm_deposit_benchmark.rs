//! Compare processor evidence, not queue execution, per-attempt prices or timing.

use super::common::{self, benchmark_wasm::BenchmarkWasm};
use crate::{Runtime, configs::xcm_deposit::Pallet};
use polkadot_sdk::{
  frame_benchmarking::{BenchmarkResult, Benchmarking},
  frame_support::storage::storage_prefix,
  sp_genesis_builder::DEV_RUNTIME_PRESET,
};

const CASES: [(&str, bool); 2] = [
  ("mixed_deposit_success", true),
  ("mixed_deposit_retry_refusal", false),
];

const CLAIMS: [&str; 2] = ["exact_claim_success", "exact_claim_missing_leg"];

const SPLITS: [&str; 3] = [
  "parent_split_covered",
  "parent_split_rollback",
  "parent_split_deferred",
];

fn check_split_row(name: &str, verify: bool, row: &BenchmarkResult) {
  // Verification reads balances too. Only the body can establish the admission cut.
  if !verify {
    for (pallet, item) in [
      (
        b"AssetRegistry".as_slice(),
        b"ForeignAssetMapping".as_slice(),
      ),
      (b"Assets".as_slice(), b"Account".as_slice()),
    ] {
      let prefix = storage_prefix(pallet, item);
      let read = row
        .keys
        .iter()
        .any(|(key, reads, _, _)| key == &prefix && *reads > 0);
      assert_eq!(read, name != "parent_split_deferred", "{name}: {item:?}");
    }
  }
}

#[test]
fn parent_split_extras_verify_meter_and_custody() {
  let parent =
    super::production_block_replay::preset_genesis_storage(&[], &DEV_RUNTIME_PRESET.into());
  for name in SPLITS {
    for verify in [false, true] {
      common::with_benchmarking_host(parent.clone(), |host| {
        let rows =
          <Pallet<Runtime> as Benchmarking>::run_benchmark(name.as_bytes(), &[], &[], verify, 1)
            .unwrap();
        assert_eq!(rows.len(), 1);
        check_split_row(name, verify, &rows[0]);
        common::assert_benchmark_parent(host, &parent, name);
      });
    }
  }
}

fn check_deposit_row(row: &BenchmarkResult, delivered: bool, verify: bool) {
  let access = |pallet: &[u8], item: &[u8]| {
    let prefix = storage_prefix(pallet, item);
    row
      .keys
      .iter()
      .find(|(key, ..)| key == &prefix)
      .map(|(_, reads, writes, excluded)| (*reads, *writes, *excluded))
  };
  assert!(row.proof_size > 0);
  assert_eq!(
    access(b"AssetRegistry", b"ForeignAssetMapping"),
    Some((1, 0, false))
  );
  assert_eq!(
    access(b"Assets", b"Account"),
    Some((if delivered && !verify { 1 } else { 2 }, 1, false))
  );
  // On success only the optional verifier reads the absent trap. On refusal the
  // processor itself must retain the pair, not just report a delivery error.
  let trap = match (delivered, verify) {
    (true, false) => None,
    (true, true) => Some((2, 0, false)),
    (false, _) => Some((2, 2, false)),
  };
  assert_eq!(access(b"PolkadotXcm", b"HeldAssetTraps"), trap);
}

#[test]
#[ignore = "Requires an ordinary benchmark Wasm and SHA-256; no timing evidence"]
fn mixed_deposits_match_native_and_wasm_apis() {
  let guest = BenchmarkWasm::load("DEOS_MIXED_DEPOSIT_BENCHMARK_WASM");
  let parent =
    super::production_block_replay::preset_genesis_storage(&[], &DEV_RUNTIME_PRESET.into());
  let pallet = b"runtime_xcm_deposit";
  let instance = b"crate::configs::xcm_deposit::Pallet::<Runtime>";
  common::with_benchmarking_host(parent.clone(), |host| {
    guest.check_version(host);
    for extra in [false, true] {
      let (list, _) = guest.metadata(host, extra);
      let mut matches = list.iter().filter(|item| item.pallet == pallet);
      let entry = matches.next().expect("mixed-deposit benchmark pallet");
      assert!(matches.next().is_none());
      assert_eq!(entry.instance, instance);
      assert_eq!(
        entry.benchmarks,
        <Pallet<Runtime> as Benchmarking>::benchmarks(extra)
      );
      for name in CASES
        .map(|(name, _)| name)
        .into_iter()
        .chain(CLAIMS)
        .chain(SPLITS)
      {
        let cases: Vec<_> = entry
          .benchmarks
          .iter()
          .filter(|b| b.name == name.as_bytes())
          .collect();
        assert_eq!(cases.len(), usize::from(extra), "{name}");
        if extra {
          assert!(cases[0].components.is_empty());
          assert_eq!(
            cases[0].pov_modes,
            vec![(b"ALL".to_vec(), b"Measured".to_vec())]
          );
        }
      }
    }
  });
  for (name, delivered) in CASES {
    guest.check_case(&parent, pallet, instance, name, &[], |verify, row| {
      check_deposit_row(row, delivered, verify);
    });
  }
  for name in CLAIMS {
    guest.check_case(&parent, pallet, instance, name, &[], |_, row| {
      assert!(row.proof_size > 0);
      let trap = storage_prefix(b"PolkadotXcm", b"HeldAssetTraps");
      assert!(
        row
          .keys
          .iter()
          .any(|(key, reads, _, _)| key == &trap && *reads > 0)
      );
    });
  }
  for name in SPLITS {
    guest.check_case(&parent, pallet, instance, name, &[], |verify, row| {
      check_split_row(name, verify, row);
    });
  }
  println!(
    "MIXED_DEPOSIT_WASM_CONFORMANCE sha256={} cases={} verify_modes=2 timings_discarded=true",
    guest.sha256(),
    CASES.len() + CLAIMS.len() + SPLITS.len()
  );
}
