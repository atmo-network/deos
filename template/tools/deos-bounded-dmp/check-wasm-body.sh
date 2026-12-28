#!/usr/bin/env bash
set -euo pipefail

usage() {
  local modes='[--discovery|--slot|--recovery|--replacement|--compound|--direct|--deposit|--signed-size]'
  printf '%s\n' "Usage: check-wasm-body.sh --legacy-2609-2 $modes CANDIDATE_WASM" \
    '       check-wasm-body.sh --check-2612-host NEW_STAGE_DIRECTORY' \
    '       check-wasm-body.sh --check-2611-host CANDIDATE_WASM NEW_STAGE_DIRECTORY' \
    "       check-wasm-body.sh --diagnostic-2611 $modes RELAY_CLI CANDIDATE_WASM" \
    'Diagnostic 2611: verify pinned inputs and run the selected checks with the locked host. Omit the mode for body checks.' \
    'Host checks stage the locked offline host graph (Rust 1.94.1). Only 2611 also checks its historical guest.' \
    'Retains the new stage, including a link to the repository crypto-bigint patch. No CLI, compilation or replay.' \
    'Legacy mode requires an explicit DEOS_BINARY_DIR containing the pinned 2609-2 stock executable(s).' \
    'Checks body/queue admission, candidate counts and HRMP notification rollback on synthetic relay states.' \
    'Use --discovery for first-block discovery, core assignment/replay and unknown-version HRMP notification checks.' \
    'Use --slot to replay secondary VRF blocks across the first session boundary and verify backing, availability and DMP prefix removal.' \
    'Use --recovery to compare idle and fresh-message discovery after inclusion frees two slots.' \
    'Use --replacement or --compound to test the corresponding HRMP call before and after slot release.' \
    'Use --direct to retry para-origin open and acceptance with an unknown destination version.' \
    'Use --deposit to check the non-system sovereign deposit on the same direct-call retry paths.' \
    'Use --signed-size to check signed sends at the routed body limit and compare quotes at the last slot and full depth.' \
    'Requires the verified polkadot CLI, Node, Rust 1.94.1 and the cached executor graph.' \
    'Uses a temporary genesis/host workspace; set CARGO_TARGET_DIR to retain compiled host dependencies.'
}
case ${1:-} in -h|--help) usage; exit 0;; esac
profile=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
repo=$(cd "$profile/../../.." && pwd)
source "$profile/_profile.sh"

# The host graph is independent of the guest. Only resolve a disposable lock copy.
stage_body_host() (
  local manifest=$1 expected=$2
  cp "$profile/$manifest" "$work/Cargo.toml"
  # The notification error index and open-step events are identical in both published profiles.
  local abi=${manifest%.toml}
  if [[ $abi == wasm-call-2612 ]]; then abi=wasm-call-2611; fi
  cp "$profile/$abi.rs" "$work/sdk.rs"
  cp "$profile/wasm-body.rs" "$profile/wasm-discovery.rs" "$profile/wasm-hrmp.rs" "$profile/request-reads.rs" "$profile/wasm-scheduling.rs" "$profile/wasm-slot.rs" "$profile/wasm-backing.rs" "$profile/wasm-replacement.rs" "$profile/wasm-signed-size.rs" "$repo/template/Cargo.lock" "$work/"
  cd "$work"
  cargo +1.94.1 metadata --offline --format-version 1 >/dev/null
  printf '%s  Cargo.lock\n' "$expected" | sha256sum --check
  cargo +1.94.1 metadata --offline --locked --format-version 1 >/dev/null
)

stage_published_body_host() {
  local generation=$1 expected
  case $generation in
    2611) expected=e097a158bcc793aca6b78fcc3f6dac77f88bf8bf939893796448cd2dbad57b0c ;;
    2612) expected=b36db9529d6e231fe8a9b0416c5bd3a1272754fd61e3a02f46bb97dc936771af ;;
    *) usage >&2; exit 2 ;;
  esac
  mkdir "$work/vendor"
  ln -s "$repo/template/vendor/crypto-bigint" "$work/vendor/crypto-bigint"
  stage_body_host "wasm-call-$generation.toml" "$expected"
}

if [[ ${1:-} == --check-2611-host || ${1:-} == --check-2612-host ]]; then
  generation=${1:8:4}
  shift
  if [[ $generation == 2611 ]]; then
    [[ $# == 2 && -f $1 ]] || { usage >&2; exit 2; }
    [[ $(sha256sum < "$1") == "$ordinary_2611_sha  -" ]] || { echo '2611 ordinary guest SHA256 mismatch' >&2; exit 2; }
    shift
  fi
  [[ $# == 1 && $1 != -* && ! -e $1 && ! -L $1 ]] || { usage >&2; exit 2; }
  work=$(realpath -m -- "$1")
  mkdir -- "$work"
  stage_published_body_host "$generation"
  printf 'PASS %s locked offline host metadata. No compilation or replay. Stage: %s\n' "$generation" "$work"
  exit 0
fi
sdk=${1:-}
[[ $sdk == --legacy-2609-2 || $sdk == --diagnostic-2611 ]] || { usage >&2; exit 2; }
shift
action=prepare-body; arms=(empty depth-32 depth-33)
mode=
case ${1:-} in
  --discovery) shift; action=prepare-discovery; arms=(discovery-32 discovery-33 scheduled-33 discovery-empty);;
  --direct) mode=direct; shift; action=prepare-direct; arms=(scheduled-33);;
  --deposit) mode=deposit; shift; action=prepare-deposit; arms=(scheduled-33 paid);;
  --replacement|--compound|--signed-size) mode=${1#--}; shift; action=prepare-replacement; arms=(scheduled-33);;
  --slot|--recovery) mode=${1#--}; shift; action=prepare-discovery; arms=(scheduled-33);;
esac
work=$(mktemp -d); trap 'rm -rf -- "$work"' EXIT
if [[ $sdk == --diagnostic-2611 ]]; then
  # Body and discovery use the raw state name. A shared genesis does not
  # qualify every check that uses it (e.g. signed-size also uses prepare-replacement).
  case $mode in
    ''|slot|recovery|replacement|compound|direct|deposit|signed-size) ;;
    *) usage >&2; exit 2;;
  esac
  [[ $# == 2 && -f $1 && -f $2 ]] || { usage >&2; exit 2; }
  copy_2611_diagnostic_inputs "$1" "$2" "$work"
  cli=$bin
  stage_published_body_host 2611
else
  [[ $# == 1 && -f $1 ]] || { usage >&2; exit 2; }
  "$repo/scripts/01-download-binaries.sh" --legacy-2609-2 --check --only polkadot >/dev/null
  cli=$(CDPATH= cd -P -- "$DEOS_BINARY_DIR" && pwd -P)/polkadot
  cp -- "$1" "$work/guest.wasm"
  printf '%s  %s\n' "$profile_wasm_sha" "$work/guest.wasm" | sha256sum --check
  stage_body_host wasm-call.toml 6f2b29ad40a4ee33f76a8d19c0364ccc41f6394f1647fd6f0ac15f59cd05e065
fi
"$cli" export-chain-spec --chain rococo-local --output "$work/origin.json"
node "$profile/wasm-formation.mjs" "$action" "$work" "$work/guest.wasm"
for arm in "${arms[@]}"; do
  "$cli" export-chain-spec --chain "$work/$arm.json" --raw --output "$work/$arm.raw.json"
done
if [[ $mode == deposit ]]; then
  node "$profile/wasm-formation.mjs" verify-deposit "$work" "$work/guest.wasm"
fi
cd "$work"
for arm in "${arms[@]}"; do
  checks=("${mode:-$arm}")
  case $mode:$arm in
    direct:*) checks=(direct-open direct-accept);;
    deposit:scheduled-33) checks=(zero-open zero-accept);;
    deposit:paid) checks=(deposit-open deposit-accept);;
  esac
  for check in "${checks[@]}"; do
    cargo +1.94.1 run --offline --locked --bin wasm-body -- guest.wasm "$arm.raw.json" "$check"
    printf 'PASS wasm-body %s %s\n' "$sdk" "$check"
  done
done
cargo +1.94.1 clippy --offline --locked --all-targets -- -D warnings
