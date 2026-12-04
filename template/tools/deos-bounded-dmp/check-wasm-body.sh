#!/usr/bin/env bash
set -euo pipefail

usage() {
  printf '%s\n' 'Usage: check-wasm-body.sh CANDIDATE_WASM' \
    'Checks body and queue admission on synthetic relay genesis states. Occupied queues are queried without dry-run.' \
    'Requires the verified polkadot CLI, Node, Rust 1.94.1 and the cached executor graph.' \
    'Uses a temporary genesis/host workspace; set CARGO_TARGET_DIR to retain compiled host dependencies.'
}
case ${1:-} in -h|--help) usage; exit 0;; esac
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
node "$profile/wasm-formation.mjs" prepare-body "$work" "$work/guest.wasm"
for arm in empty depth-32 depth-33; do
  "$cli" export-chain-spec --chain "$work/$arm.json" --raw --output "$work/$arm.raw.json"
done
# The host graph is independent of the guest. Never update the template or guest locks.
cp "$profile/wasm-call.toml" "$work/Cargo.toml"
cp "$profile/wasm-body.rs" "$repo/template/Cargo.lock" "$work/"
cd "$work"
cargo +1.94.1 metadata --offline --format-version 1 >/dev/null
printf '%s  Cargo.lock\n' 66bd111cdfc51ebfb4a17ce7192baaeae29728872085668419feb799efbf4fc9 | sha256sum --check
for depth in 0 32 33; do
  arm=depth-$depth; if [[ $depth == 0 ]]; then arm=empty; fi
  cargo +1.94.1 run --offline --locked --bin wasm-body -- guest.wasm "$arm.raw.json" "$depth"
done
cargo +1.94.1 clippy --offline --locked --all-targets -- -D warnings
