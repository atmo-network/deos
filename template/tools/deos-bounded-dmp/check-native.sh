#!/usr/bin/env bash
set -euo pipefail

usage() {
  printf '%s\n' 'Usage: check-native.sh [--hrmp-benchmarks] CACHE_DIR' \
    '       check-native.sh --check-{2611,2612}-{source,lock,native,hrmp-benchmarks} CACHE_DIR' \
    '       check-native.sh --check-2612-{split-refusal,split-funded} CACHE_DIR' \
    'split-funded adds a diagnostic signed fixed-term call; neither overlay qualifies a relay.' \
    'split-refusal tests an isolated deny-only append overlay, not the qualified relay or a funded writer.' \
    'The default retains the 2609 harness. Each published profile accepts exactly one check.' \
    'source verifies the archive and all formation patch preimages and postimages without Cargo.' \
    'lock also verifies the Rococo archive and derives the exact offline native lock.' \
    'native runs 12 formation and two signed-sender tests. hrmp-benchmarks runs five fixture tests.' \
    'Both suites lint all targets with warnings denied. Use Rust 1.94.1 and a populated offline CARGO_HOME.' \
    'Requires Bash, git, sha256sum and tar. CARGO_TARGET_DIR retains compiled dependencies.' \
    'Uses a fresh temporary workspace. No node, Wasm, ChainSpec or network.'
}
case ${1:-} in -h|--help) usage; exit 0;; esac
bench=0
check=
if [[ ${1:-} == --hrmp-benchmarks ]]; then
  bench=1
  shift
elif [[ ${1:-} =~ ^--check-2612-(split-refusal|split-funded)$ ]]; then
  generation=2612
  check=${BASH_REMATCH[1]}
  shift
elif [[ ${1:-} =~ ^--check-(2611|2612)-(source|lock|native|hrmp-benchmarks)$ ]]; then
  generation=${BASH_REMATCH[1]}
  check=${BASH_REMATCH[2]}
  shift
fi
[[ $# == 1 && -d $1 && $1 != -* ]] || { usage >&2; exit 2; }
archives=$(cd "$1" && pwd)
profile=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
work=$(mktemp -d); trap 'rm -rf -- "$work"' EXIT
export SKIP_WASM_BUILD=1 CARGO_NET_OFFLINE=true
source "$profile/_profile.sh"
if [[ -n $check ]]; then
  select_published_relay "$generation"
  "check_published_${check//-/_}" "$profile" "$archives" "$work"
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
