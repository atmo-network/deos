#!/usr/bin/env bash
set -euo pipefail

usage() {
  printf '%s\n' 'Usage: check-wasm-body.sh [--discovery|--slot|--recovery|--replacement|--compound|--direct|--deposit|--signed-size] CANDIDATE_WASM' \
    'Checks body/queue admission, candidate counts and HRMP notification rollback on synthetic relay states.' \
    'Use --discovery for first-block discovery, core assignment/replay and unknown-version HRMP notification checks.' \
    'Use --slot to replay secondary VRF blocks across the first session boundary and verify backing, availability and DMP prefix removal.' \
    'Use --recovery to compare idle and fresh-message discovery after inclusion frees two slots.' \
    'Use --replacement or --compound to test the corresponding HRMP call before and after slot release.' \
    'Use --direct to retry para-origin open and acceptance with an unknown destination version.' \
    'Use --deposit to check the non-system sovereign deposit on the same direct-call retry paths.' \
    'Use --signed-size to check routed body limits in blocks with spare DMP slots.' \
    'Requires the verified polkadot CLI, Node, Rust 1.94.1 and the cached executor graph.' \
    'Uses a temporary genesis/host workspace; set CARGO_TARGET_DIR to retain compiled host dependencies.'
}
case ${1:-} in -h|--help) usage; exit 0;; esac
action=prepare-body; arms=(empty depth-32 depth-33)
mode=
case ${1:-} in
  --discovery) shift; action=prepare-discovery; arms=(discovery-32 discovery-33 scheduled-33 discovery-empty);;
  --direct) mode=direct; shift; action=prepare-direct; arms=(scheduled-33);;
  --deposit) mode=deposit; shift; action=prepare-deposit; arms=(scheduled-33 paid);;
  --replacement|--compound|--signed-size) mode=${1#--}; shift; action=prepare-replacement; arms=(scheduled-33);;
  --slot|--recovery) mode=${1#--}; shift; action=prepare-discovery; arms=(scheduled-33);;
esac
[[ $# == 1 && -f $1 ]] || { usage >&2; exit 2; }
profile=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
repo=$(cd "$profile/../../.." && pwd)
source "$profile/_profile.sh"
work=$(mktemp -d); trap 'rm -rf -- "$work"' EXIT
cp -- "$1" "$work/guest.wasm"
printf '%s  %s\n' "$profile_wasm_sha" "$work/guest.wasm" | sha256sum --check
"$repo/scripts/01-download-binaries.sh" --check --only polkadot >/dev/null
cli=${DEOS_BINARY_DIR:-$repo/bin}/polkadot
"$cli" export-chain-spec --chain rococo-local --output "$work/origin.json"
node "$profile/wasm-formation.mjs" "$action" "$work" "$work/guest.wasm"
for arm in "${arms[@]}"; do
  "$cli" export-chain-spec --chain "$work/$arm.json" --raw --output "$work/$arm.raw.json"
done
if [[ $mode == deposit ]]; then
  node "$profile/wasm-formation.mjs" verify-deposit "$work" "$work/guest.wasm"
fi
# The host graph is independent of the guest. Never update the template or guest locks.
cp "$profile/wasm-call.toml" "$work/Cargo.toml"
cp "$profile/wasm-body.rs" "$profile/wasm-discovery.rs" "$profile/wasm-hrmp.rs" "$profile/request-reads.rs" "$profile/wasm-scheduling.rs" "$profile/wasm-slot.rs" "$profile/wasm-backing.rs" "$profile/wasm-replacement.rs" "$profile/wasm-signed-size.rs" "$repo/template/Cargo.lock" "$work/"
cd "$work"
cargo +1.94.1 metadata --offline --format-version 1 >/dev/null
printf '%s  Cargo.lock\n' 6f2b29ad40a4ee33f76a8d19c0364ccc41f6394f1647fd6f0ac15f59cd05e065 | sha256sum --check
for arm in "${arms[@]}"; do
  checks=("${mode:-$arm}")
  case $mode:$arm in
    direct:*) checks=(direct-open direct-accept);;
    deposit:scheduled-33) checks=(zero-open zero-accept);;
    deposit:paid) checks=(deposit-open deposit-accept);;
  esac
  for check in "${checks[@]}"; do
    cargo +1.94.1 run --offline --locked --bin wasm-body -- guest.wasm "$arm.raw.json" "$check"
  done
done
cargo +1.94.1 clippy --offline --locked --all-targets -- -D warnings
