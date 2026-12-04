#!/usr/bin/env bash
set -euo pipefail

usage() {
  printf '%s\n' 'Usage: check-native.sh [--hrmp-benchmarks] /path/to/cargo/registry/cache/index.crates.io-...' \
    'Tests controlled DMP ingress on the native relay Runtime. Requires Rust 1.94.1, git, sha256sum, tar and the cached Cargo graph.' \
    'Verifies published source archives, applies formation.patch to a temporary copy, then tests and lints the locked harness offline.' \
    'With --hrmp-benchmarks, stage the separate FRAME benchmark overlay and verify its four direct HRMP cases without timing.' \
    'Uses CARGO_TARGET_DIR if set; otherwise removes build outputs with the temporary workspace. No node, Wasm, ChainSpec or network.'
}
case ${1:-} in -h|--help) usage; exit 0;; esac
bench=0
if [[ ${1:-} == --hrmp-benchmarks ]]; then bench=1; shift; fi
[[ $# == 1 && -d $1 ]] || { usage >&2; exit 2; }
archives=$(cd "$1" && pwd)
profile=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
work=$(mktemp -d); trap 'rm -rf -- "$work"' EXIT
export SKIP_WASM_BUILD=1 CARGO_NET_OFFLINE=true
source "$profile/_profile.sh"
stage_profile "$profile" "$archives" "$work"
cd "$work"
if ((bench)); then
  src=polkadot/runtime/parachains/src/hrmp
  printf '%s  %s\n' 4f0e4b4d5f8244e8cc92eba9bb353e36164a4842dea6b6d1d5b3da4dcabacdc6 "$src/benchmarking.rs" | sha256sum --check
  git apply --unidiff-zero "$profile/hrmp-benchmark.patch"
  cp "$profile/hrmp-benchmark.rs" "$src/direct_notification.rs"
  cp "$profile/hrmp-benchmark-tests.rs" formation_checks.rs
  flags=(--features rococo-runtime/runtime-benchmarks)
  count=4
else
  flags=()
  count=10
fi
log="$work/tests.log"
cargo +1.94.1 test --locked --offline "${flags[@]}" --test bounded_dmp -- --test-threads=1 >"$log" 2>&1 || { tail -80 "$log" >&2; exit 1; }
grep -E 'test .*\.\.\.|test result:' "$log"
grep -qF "test result: ok. $count passed; 0 failed; 0 ignored" "$log"
cargo +1.94.1 clippy --locked --offline "${flags[@]}" --all-targets -- -D warnings
