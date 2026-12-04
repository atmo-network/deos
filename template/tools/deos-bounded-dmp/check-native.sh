#!/usr/bin/env bash
set -euo pipefail

usage() {
  printf '%s\n' 'Usage: check-native.sh /path/to/cargo/registry/cache/index.crates.io-...' \
    'Tests controlled DMP ingress on the native relay Runtime. Requires Rust 1.94.1, git, sha256sum, tar and the cached Cargo graph.' \
    'Verifies published source archives, applies formation.patch to a temporary copy, then tests and lints the locked harness offline.' \
    'Uses CARGO_TARGET_DIR if set; otherwise removes build outputs with the temporary workspace. No node, Wasm, ChainSpec or network.'
}
case ${1:-} in -h|--help) usage; exit 0;; esac
[[ $# == 1 && -d $1 ]] || { usage >&2; exit 2; }
archives=$(cd "$1" && pwd)
profile=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
work=$(mktemp -d); trap 'rm -rf -- "$work"' EXIT
export SKIP_WASM_BUILD=1 CARGO_NET_OFFLINE=true
source "$profile/_profile.sh"
stage_profile "$profile" "$archives" "$work"
cd "$work"
log="$work/tests.log"
cargo +1.94.1 test --locked --offline --test bounded_dmp -- --test-threads=1 >"$log" 2>&1 || { tail -80 "$log" >&2; exit 1; }
grep -E 'test .*\.\.\.|test result:' "$log"
grep -qF '10 passed; 0 failed' "$log"
cargo +1.94.1 clippy --locked --offline --all-targets -- -D warnings
