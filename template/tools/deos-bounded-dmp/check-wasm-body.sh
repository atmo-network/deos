#!/usr/bin/env bash
set -euo pipefail

usage() {
  printf '%s\n' 'Usage: check-wasm-body.sh [--discovery] CANDIDATE_WASM' \
    'Checks body/queue admission, candidate counts and HRMP notification rollback on synthetic relay states.' \
    'Use --discovery for first-block discovery, core assignment/replay and unknown-version HRMP notification checks.' \
    'Requires the verified polkadot CLI, Node, Rust 1.94.1 and the cached executor graph.' \
    'Uses a temporary genesis/host workspace; set CARGO_TARGET_DIR to retain compiled host dependencies.'
}
case ${1:-} in -h|--help) usage; exit 0;; esac
action=prepare-body; arms=(empty depth-32 depth-33)
if [[ ${1:-} == --discovery ]]; then shift; action=prepare-discovery; arms=(discovery-32 discovery-33 scheduled-33 discovery-empty); fi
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
# The host graph is independent of the guest. Never update the template or guest locks.
cp "$profile/wasm-call.toml" "$work/Cargo.toml"
cp "$profile/wasm-body.rs" "$profile/wasm-discovery.rs" "$profile/wasm-hrmp.rs" "$profile/request-reads.rs" "$profile/wasm-scheduling.rs" "$repo/template/Cargo.lock" "$work/"
cd "$work"
cargo +1.94.1 metadata --offline --format-version 1 >/dev/null
printf '%s  Cargo.lock\n' 9d265a4993389a3dbdfb399a89e865f9f9fc78864e4d64296e8c1379ce5fad7a | sha256sum --check
for arm in "${arms[@]}"; do
  cargo +1.94.1 run --offline --locked --bin wasm-body -- guest.wasm "$arm.raw.json" "$arm"
done
cargo +1.94.1 clippy --offline --locked --all-targets -- -D warnings
