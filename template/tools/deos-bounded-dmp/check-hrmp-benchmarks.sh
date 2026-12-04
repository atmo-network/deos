#!/usr/bin/env bash
set -euo pipefail

usage() {
  printf '%s\n' 'Usage: check-hrmp-benchmarks.sh [--whitelist|--discovery-occupancy] BENCHMARK_WASM EXPECTED_SHA256' \
    'Verify the four extra HRMP cases in the separately built non-fast diagnostic relay Wasm.' \
    'Use the digest of the non-fast output from check-wasm-build.sh --hrmp-benchmarks.' \
    'Requires the verified frame-omni-bencher and Node. Builds temporary synthetic genesis from local_testnet.' \
    'Use --whitelist to compare discovery/version pre-reads in the same guest and genesis at each endpoint.' \
    'Use --discovery-occupancy for the original controls plus matched absent, update and append discovery states.' \
    'Runs verification and one diagnostic sample per case. No production weights, node or network.'
}
case ${1:-} in -h|--help) usage; exit 0;; esac
mode=endpoints
case ${1:-} in --whitelist|--discovery-occupancy) mode=${1#--}; shift;; esac
[[ $# == 2 && -f $1 && $2 =~ ^[0-9a-f]{64}$ ]] || { usage >&2; exit 2; }
profile=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
repo=$(cd "$profile/../../.." && pwd)
source "$profile/_profile.sh"
[[ $2 != "$profile_wasm_sha" ]] || { echo 'Expected a benchmark build, not the ordinary pinned relay.' >&2; exit 1; }
work=$(mktemp -d); trap 'rm -rf -- "$work"' EXIT
cp -- "$1" "$work/guest.wasm"
printf '%s  %s\n' "$2" "$work/guest.wasm" | sha256sum --check
"$repo/scripts/01-download-binaries.sh" --check --only frame-omni-bencher >/dev/null
bencher=${DEOS_BINARY_DIR:-$repo/bin}/frame-omni-bencher
cd "$work"
# The stock queue threshold must exceed 33 (32 MiB / 512 KiB = 64).
printf '%s\n' '{
  "configuration":{"config":{"scheduler_params":{"max_validators_per_core":2},"max_downward_message_size":524288,"hrmp_channel_max_message_size":65536}},
  "xcmPallet":{"safeXcmVersion":5,"supportedVersion":[[{"parents":0,"interior":{"X1":[{"Parachain":1033}]}},5]]}
}' > genesis-patch.json
pallet=polkadot_runtime_parachains::hrmp
cases=controlled_open_last_slot,controlled_open_full,controlled_accept_last_slot,controlled_accept_full
steps=2
range=()
if [[ $mode != endpoints ]]; then
  cases+=,controlled_notification_whitelist
  if [[ $mode == whitelist ]]; then steps=16; range=(--high 15); else steps=64; fi
fi
"$bencher" v1 benchmark pallet --runtime guest.wasm --genesis-builder runtime --genesis-builder-preset local_testnet \
  --genesis-patch genesis-patch.json --pallet "$pallet" --extrinsic "$cases" --extra \
  --steps "$steps" "${range[@]}" --repeat 1 --min-duration 0 --json-file results.json > bencher.log 2>&1 || { tail -60 bencher.log >&2; exit 1; }
node "$profile/hrmp-benchmark-results.mjs" results.json "$pallet" "$cases" "$mode"
