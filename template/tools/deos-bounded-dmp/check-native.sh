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
cd "$archives"
sha256sum --check <<'EOF'
fec6e8c20dad8f68008b959acd40d1dd9d79240e7b9dcf6ee620089da618d33c  rococo-runtime-40.0.0.crate
b4422be345c02db85fe6fb6d824757be3fb8460828674f7a058c6c0309d9fc98  polkadot-runtime-parachains-30.0.0.crate
EOF
cd "$work"
mkdir -p polkadot/runtime/parachains
tar -xzf "$archives/polkadot-runtime-parachains-30.0.0.crate" --strip-components=1 -C polkadot/runtime/parachains
tar -xOzf "$archives/rococo-runtime-40.0.0.crate" rococo-runtime-40.0.0/Cargo.lock > Cargo.lock
# --unidiff-zero is safe only on the exact archive verified above.
git apply --unidiff-zero "$profile/formation.patch"
cp "$profile/native-check.toml" Cargo.toml
cp "$profile/formation_checks.rs" .
cargo +1.94.1 metadata --offline --format-version 1 >/dev/null
printf '%s  Cargo.lock\n' ff4800ab302d1caed9b0173ef163b3fa58f0581fff5554b43cbd5462b16b40fc | sha256sum --check
sha256sum formation_checks.rs "$profile/formation.patch"
log="$work/tests.log"
cargo +1.94.1 test --locked --offline --test bounded_dmp -- --test-threads=1 >"$log" 2>&1 || { tail -80 "$log" >&2; exit 1; }
grep -E 'test .*\.\.\.|test result:' "$log"
grep -qF '4 passed; 0 failed' "$log"
cargo +1.94.1 clippy --locked --offline --all-targets -- -D warnings
