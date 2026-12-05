#!/usr/bin/env bash
set -euo pipefail

usage() {
  printf '%s\n' 'Usage: check-wasm-formation.sh [--discovery-width] CANDIDATE_WASM' \
    'Runs three offline HRMP preopen genesis controls with synthetic para heads/code.' \
    'Use --discovery-width to check 100 maximum-width child locations and a saturated discovery miss.' \
    'Requires the verified polkadot CLI, Node and the pinned ordinary relay Wasm.' \
    'Uses temporary files only. Does not launch a node or generate a usable joint preset.'
}
width=0
case ${1:-} in
  -h|--help) usage; exit 0;;
  --discovery-width) width=1; shift;;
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
if ((width)); then
  node "$profile/wasm-formation.mjs" prepare-discovery-width "$work" "$work/guest.wasm"
  for arm in discovery-limit discovery-over-limit; do
    "$cli" export-chain-spec --chain "$work/$arm.json" --raw --output "$work/$arm.raw.json"
  done
  node "$profile/wasm-formation.mjs" verify-discovery-width "$work" "$work/guest.wasm"
  exit
fi
node "$profile/wasm-formation.mjs" prepare "$work" "$work/guest.wasm"
for arm in last-slot other-destination; do
  "$cli" export-chain-spec --chain "$work/$arm.json" --raw --output "$work/$arm.raw.json"
done
node "$profile/wasm-formation.mjs" verify "$work" "$work/guest.wasm"
if "$cli" export-chain-spec --chain "$work/full.json" --raw --output "$work/full.raw.json" >"$work/full.log" 2>&1; then
  echo 'Unexpectedly exported a 34th notification to para 2000' >&2; exit 1
fi
# Do not count CLI/parse errors as a refusal. This backtrace is not a typed dispatch error.
if [[ -e $work/full.raw.json ]] || ! grep -Fq 'wasm trap: wasm `unreachable`' "$work/full.log" || \
    ! grep -Fq 'rococo_runtime.wasm!GenesisBuilder_build_state' "$work/full.log"; then
  tail -c 2048 "$work/full.log" >&2; exit 1
fi
echo 'full: guest genesis rejected the 34th preopen; no raw output'
