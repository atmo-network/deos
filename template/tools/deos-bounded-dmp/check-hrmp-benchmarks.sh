#!/usr/bin/env bash
set -euo pipefail

usage() {
  printf '%s\n' 'Usage: check-hrmp-benchmarks.sh BENCHMARK_WASM EXPECTED_SHA256' \
    'Verify the four extra HRMP cases in the separately built non-fast diagnostic relay Wasm.' \
    'Use the digest of the non-fast output from check-wasm-build.sh --hrmp-benchmarks.' \
    'Requires the verified frame-omni-bencher and Node. Builds temporary synthetic genesis from local_testnet.' \
    'Runs verification and one diagnostic sample per branch. No production weights, node or network.'
}
case ${1:-} in -h|--help) usage; exit 0;; esac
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
"$bencher" v1 benchmark pallet --runtime guest.wasm --genesis-builder runtime --genesis-builder-preset local_testnet \
  --genesis-patch genesis-patch.json --pallet "$pallet" --extrinsic "$cases" --extra \
  --steps 2 --repeat 1 --min-duration 0 --json-file results.json > bencher.log 2>&1 || { tail -60 bencher.log >&2; exit 1; }
node --input-type=module - "$pallet" "$cases" <<'JS'
import assert from 'node:assert/strict';
import fs from 'node:fs';
const [pallet, cases] = process.argv.slice(2);
const rows = JSON.parse(fs.readFileSync('results.json'));
assert.deepEqual(rows.map(r => r.benchmark).sort(), cases.split(',').sort());
for (const row of rows) {
  assert.equal(row.pallet, pallet);
  assert.equal(row.instance, 'Hrmp');
  for (const samples of [row.db_results, row.time_results]) {
    assert.equal(samples.length, 1);
    assert.deepEqual(samples[0].components, []);
  }
  console.log(`verified ${row.pallet}::${row.benchmark} (separate DB and time passes; not calibrated)`);
}
JS
