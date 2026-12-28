#!/usr/bin/env bash
set -euo pipefail

usage() {
  printf '%s\n' 'Usage: check-wasm-formation.sh --legacy-2609-2 [--discovery-width] CANDIDATE_WASM' \
    '       check-wasm-formation.sh --diagnostic-2611 [--discovery-width] RELAY_CLI CANDIDATE_WASM' \
    'Opt-in 2611 requires the pinned Linux x86_64 CLI and ordinary guest.' \
    'Legacy mode requires an explicit DEOS_BINARY_DIR containing the pinned 2609-2 stock executable(s).' \
    'Runs three offline HRMP preopen genesis controls with synthetic para heads/code.' \
    'Use --discovery-width to check 100 maximum-width child locations and a saturated discovery miss.' \
    'Requires the verified polkadot CLI, Node and the pinned ordinary relay Wasm.' \
    'Uses temporary files only. Does not launch a node or generate a usable joint preset.'
}
case ${1:-} in -h|--help) usage; exit 0;; esac
mode=${1:-}
[[ $mode == --legacy-2609-2 || $mode == --diagnostic-2611 ]] || { usage >&2; exit 2; }
shift
width=0
case ${1:-} in --discovery-width) width=1; shift;; esac
profile=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
repo=$(cd "$profile/../../.." && pwd)
source "$profile/_profile.sh"
work=$(mktemp -d); trap 'rm -rf -- "$work"' EXIT
if [[ $mode == --diagnostic-2611 ]]; then
  [[ $# == 2 && -f $1 && -f $2 ]] || { usage >&2; exit 2; }
  copy_2611_diagnostic_inputs "$1" "$2" "$work"
  cli=$bin
else
  [[ $# == 1 && -f $1 ]] || { usage >&2; exit 2; }
  "$repo/scripts/01-download-binaries.sh" --legacy-2609-2 --check --only polkadot >/dev/null
  cli=$(CDPATH= cd -P -- "$DEOS_BINARY_DIR" && pwd -P)/polkadot
  cp -- "$1" "$work/guest.wasm"
  printf '%s  %s\n' "$profile_wasm_sha" "$work/guest.wasm" | sha256sum --check
fi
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
