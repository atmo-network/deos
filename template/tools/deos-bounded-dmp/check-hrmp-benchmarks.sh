#!/usr/bin/env bash
set -euo pipefail

usage() {
  printf '%s\n' 'Usage: check-hrmp-benchmarks.sh [--whitelist|--discovery-occupancy|--discovery-limit|--deposit|--deposit-limit|--deposit-width|--deposit-timing-canary] BENCHMARK_WASM EXPECTED_SHA256' \
    'Verify the four extra HRMP cases in the separately built non-fast diagnostic relay Wasm.' \
    'Use the digest of the non-fast output from check-wasm-build.sh --hrmp-benchmarks.' \
    'Requires the verified frame-omni-bencher and Node. Builds temporary synthetic genesis from local_testnet.' \
    'Use --whitelist to compare discovery/version pre-reads in the same guest and genesis at each endpoint.' \
    'Use --discovery-occupancy for the original controls plus matched absent, update and append discovery states.' \
    'Use --discovery-limit to include the 99/100-entry controls with a matched empty queue.' \
    'Use --deposit to compare paid and zero non-system deposits, with one uncalibrated timing sample per case.' \
    'Use --deposit-limit to cross both deposit settings with the four discovery-limit setups.' \
    'Use --deposit-width for the matched maximum-width child-ID setups.' \
    'Use --deposit-timing-canary to check recorder-free timing and separate proof/DB capture for those cases.' \
    'Runs verification plus separate DB and timing passes. No production weights, node or network.'
}
case ${1:-} in -h|--help) usage; exit 0;; esac
mode=endpoints
case ${1:-} in --whitelist|--discovery-occupancy|--discovery-limit|--deposit|--deposit-limit|--deposit-width|--deposit-timing-canary) mode=${1#--}; shift;; esac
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
benchmark() {
  local patch=$1 results=$2; shift 2
  "$bencher" v1 benchmark pallet --runtime guest.wasm --genesis-builder runtime --genesis-builder-preset local_testnet \
    --genesis-patch "$patch" --pallet "$pallet" --extra --min-duration 0 --json-file "$results" \
    "$@" > bencher.log 2>&1 || { tail -60 bencher.log >&2; return 1; }
}
if [[ $mode == deposit* ]]; then
  node --input-type=module <<'JS'
import fs from 'node:fs';
const patch = JSON.parse(fs.readFileSync('genesis-patch.json'));
patch.xcmPallet.supportedVersion[0][0].interior.X1[0].Parachain = 2002;
let cfg = patch.configuration.config;
cfg.hrmp_sender_deposit = cfg.hrmp_recipient_deposit = 0;
fs.writeFileSync('zero.json', JSON.stringify(patch));
cfg.hrmp_sender_deposit = 700_000_000_000;
cfg.hrmp_recipient_deposit = 900_000_000_000;
fs.writeFileSync('paid.json', JSON.stringify(patch));
JS
  cases=controlled_notification_deposit
  # FRAME installs its whitelist once per API call, not per internal repeat. Keep
  # the fixture's strict preflight for both keys; repeat with a fresh invocation.
  case "$mode" in
    deposit) start=0 steps=4;;
    deposit-limit) start=8 steps=16;;
    deposit-width|deposit-timing-canary) start=40 steps=16;;
  esac
  flags=()
  if [[ $mode == deposit-timing-canary ]]; then
    flags=(--disable-proof-recording --wasm-execution compiled --wasm-instantiation-strategy pooling-copy-on-write)
  fi
  benchmark zero.json zero-results.json --extrinsic "$cases" --steps "$steps" --low "$start" --high "$((start + steps - 1))" --repeat 1 "${flags[@]}"
  benchmark paid.json paid-results.json --extrinsic "$cases" --steps "$steps" --low "$((start + steps))" --high "$((start + 2 * steps - 1))" --repeat 1 "${flags[@]}"
  node "$profile/hrmp-benchmark-results.mjs" zero-results.json "$pallet" "$cases" "$mode" paid-results.json
  exit
fi
cases=controlled_open_last_slot,controlled_open_full,controlled_accept_last_slot,controlled_accept_full
steps=2
range=()
if [[ $mode != endpoints ]]; then
  cases+=,controlled_notification_whitelist
  case "$mode" in
    whitelist) steps=16;;
    discovery-occupancy) steps=64;;
    discovery-limit) steps=128;;
  esac
  range=(--high "$((steps - 1))")
fi
benchmark genesis-patch.json results.json --extrinsic "$cases" --steps "$steps" "${range[@]}" --repeat 1
node "$profile/hrmp-benchmark-results.mjs" results.json "$pallet" "$cases" "$mode"
