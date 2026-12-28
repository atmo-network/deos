#!/usr/bin/env bash
set -euo pipefail

usage() {
  printf '%s\n' 'Usage: check-native.sh [--hrmp-benchmarks] /path/to/cargo/registry/cache/index.crates.io-...' \
    '       check-native.sh --check-2611-source /path/to/cargo/registry/cache/index.crates.io-...' \
    '       check-native.sh --check-2611-lock /path/to/cargo/registry/cache/index.crates.io-...' \
    '       check-native.sh --check-2611-native /path/to/cargo/registry/cache/index.crates.io-...' \
    '       check-native.sh --check-2611-hrmp-benchmarks /path/to/cargo/registry/cache/index.crates.io-...' \
    'Tests controlled DMP ingress on the native relay Runtime. Requires Rust 1.94.1, git, sha256sum, tar and the cached Cargo graph.' \
    'Verifies published source archives, applies formation.patch to a temporary copy, then tests and lints the locked harness offline.' \
    'With --hrmp-benchmarks, stage the separate FRAME benchmark overlay and verify its direct HRMP fixtures without timing.' \
    'With --check-2611-source, verify only the cached 31.0.0 source archive and formation-2611.patch in a disposable copy: exact pre/post hashes, then check and apply with zero context and whitespace errors. Requires only git, sha256sum and tar; runs no Cargo, build, tests or network.' \
    'With --check-2611-lock, reuse --check-2611-source, then verify the cached rococo-runtime 41.0.0 archive and lock, preseed the root registry identity, stage the shared Parent DMP test payloads from template/runtime, and run cargo +1.94.1 update --offline --workspace to derive and verify the exact lock digest (559 packages, pallet-recovery 51.0.0). Requires Rust 1.94.1, git, sha256sum and tar; checks lock derivation only, not full metadata, graph validation, compilation or tests, and uses no network.' \
    'With --check-2611-native, reuse --check-2611-lock, then run the locked offline 12-test formation suite, two signed-sender checks (split transfer and claim retry) and all-targets Clippy with -D warnings for the 2611 profile. Requires Rust 1.94.1 and an isolated CARGO_HOME registry index; incompatible with --hrmp-benchmarks and the other opt-in modes, and uses no network.' \
    'With --check-2611-hrmp-benchmarks, reuse --check-2611-lock, stage the HRMP benchmark overlay with exact pre/post hashes, then run its locked offline five-test suite with rococo-runtime/runtime-benchmarks and all-targets Clippy with -D warnings. Requires Rust 1.94.1 and an isolated CARGO_HOME registry index; incompatible with --hrmp-benchmarks and the other opt-in modes, and uses no network.' \
    'Uses CARGO_TARGET_DIR if set; otherwise removes build outputs with the temporary workspace. No node, Wasm, ChainSpec or network.'
}
case ${1:-} in -h|--help) usage; exit 0;; esac
bench=0
if [[ ${1:-} == --hrmp-benchmarks ]]; then bench=1; shift; fi
source2611=0
lock2611=0
native2611=0
hrmp2611=0
if [[ ${1:-} == --check-2611-source ]]; then
  ((!bench)) || { usage >&2; exit 2; }
  source2611=1; shift
elif [[ ${1:-} == --check-2611-lock ]]; then
  ((!bench)) || { usage >&2; exit 2; }
  lock2611=1; shift
elif [[ ${1:-} == --check-2611-native ]]; then
  ((!bench)) || { usage >&2; exit 2; }
  native2611=1; shift
elif [[ ${1:-} == --check-2611-hrmp-benchmarks ]]; then
  ((!bench)) || { usage >&2; exit 2; }
  hrmp2611=1; shift
fi
[[ $# == 1 && -d $1 ]] || { usage >&2; exit 2; }
archives=$(cd "$1" && pwd)
profile=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
work=$(mktemp -d); trap 'rm -rf -- "$work"' EXIT
export SKIP_WASM_BUILD=1 CARGO_NET_OFFLINE=true
source "$profile/_profile.sh"
if ((source2611)); then
  check_2611_source "$profile" "$archives" "$work"
  exit 0
fi
if ((lock2611)); then
  check_2611_lock "$profile" "$archives" "$work"
  exit 0
fi
if ((native2611)); then
  check_2611_native "$profile" "$archives" "$work"
  exit 0
fi
if ((hrmp2611)); then
  check_2611_hrmp_benchmarks "$profile" "$archives" "$work"
  exit 0
fi
stage_profile "$profile" "$archives" "$work"
cd "$work"
if ((bench)); then
  stage_hrmp_benchmarks "$profile"
  cp "$profile/hrmp-benchmark-tests.rs" formation_checks.rs
  flags=(--features rococo-runtime/runtime-benchmarks)
  count=5
else
  flags=()
  count=12
fi
log="$work/tests.log"
cargo +1.94.1 test --locked --offline "${flags[@]}" --test bounded_dmp -- --test-threads=1 >"$log" 2>&1 || { tail -80 "$log" >&2; exit 1; }
grep -E 'test .*\.\.\.|test result:' "$log"
grep -qF "test result: ok. $count passed; 0 failed; 0 ignored" "$log"
cargo +1.94.1 clippy --locked --offline "${flags[@]}" --all-targets -- -D warnings
