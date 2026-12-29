//! Compare processor evidence, not queue execution, per-attempt prices or timing.

use super::{
  asset_registry_integration_tests::for_each_parent_preset,
  common::{self, benchmark_wasm::BenchmarkWasm},
};
use crate::{
  Runtime,
  configs::xcm_deposit::{
    Pallet,
    case_names::{self, ACTORS, CASES, CLAIMS, SPLITS},
  },
};
use polkadot_sdk::{
  frame_benchmarking::{BenchmarkResult, Benchmarking},
  frame_support::storage::storage_prefix,
};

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

fn check_native_cases(names: &[&str], check: fn(&str, bool, &BenchmarkResult)) {
  for_each_parent_preset(|_, parent| {
    for &name in names {
      for verify in [false, true] {
        common::with_benchmarking_host(parent.clone(), |host| {
          let rows =
            <Pallet<Runtime> as Benchmarking>::run_benchmark(name.as_bytes(), &[], &[], verify, 1)
              .unwrap();
          assert_eq!(rows.len(), 1);
          check(name, verify, &rows[0]);
          common::assert_benchmark_parent(host, parent, name);
        });
      }
    }
  });
}

#[test]
fn parent_split_extras_verify_meter_and_custody() {
  check_native_cases(&SPLITS, check_split_row);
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

fn check_actor_row(name: &str, verify: bool, row: &BenchmarkResult) {
  assert!(row.proof_size > 0);
  let access = |pallet: &[u8], item: &[u8]| {
    let prefix = storage_prefix(pallet, item);
    row
      .keys
      .iter()
      .find(|(key, ..)| key == &prefix)
      .map(|(_, reads, writes, excluded)| (*reads, *writes, *excluded))
  };
  if !verify {
    assert!(
      access(b"Actors", b"ActorSemanticStates").is_some_and(|(reads, _, _)| reads > 0),
      "{name}: {:?}",
      row.keys
    );
    let node_writes = access(b"Actors", b"ServiceNodes").map_or(0, |(_, writes, _)| writes);
    assert_eq!(
      node_writes > 0,
      name == "mixed_deposit_actor_latch",
      "{name}: {:?}",
      row.keys
    );
    let trap = access(b"PolkadotXcm", b"HeldAssetTraps");
    let refused = matches!(
      name,
      "mixed_deposit_actor_refusal" | "mixed_deposit_actor_rollback"
    );
    assert_eq!(
      trap,
      if refused { Some((2, 2, false)) } else { None },
      "{name}"
    );
  }
}

#[test]
fn mixed_actor_extras_body_and_verifier_access() {
  check_native_cases(&ACTORS, check_actor_row);
}

#[test]
#[ignore = "Requires an ordinary benchmark Wasm and SHA-256; no timing evidence"]
fn mixed_deposits_match_native_and_wasm_apis() {
  let guest = BenchmarkWasm::load("DEOS_MIXED_DEPOSIT_BENCHMARK_WASM");
  for_each_parent_preset(|preset, parent| {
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
        for name in case_names::all() {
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
      guest.check_case(parent, pallet, instance, name, &[], |verify, row| {
        check_deposit_row(row, delivered, verify);
      });
    }
    for name in ACTORS {
      guest.check_case(parent, pallet, instance, name, &[], |verify, row| {
        check_actor_row(name, verify, row);
      });
    }
    for name in CLAIMS {
      guest.check_case(parent, pallet, instance, name, &[], |_, row| {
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
      guest.check_case(parent, pallet, instance, name, &[], |verify, row| {
        check_split_row(name, verify, row);
      });
    }
    println!(
      "MIXED_DEPOSIT_WASM_CONFORMANCE sha256={} cases={} verify_modes=2 timings_discarded=true preset={preset}",
      guest.sha256(),
      case_names::all().count()
    );
  });
}
