#!/usr/bin/env bash
set -euo pipefail

usage() {
  printf '%s\n' 'Usage: check-wasm-build.sh [--hrmp-benchmarks] CARGO_REGISTRY_ARCHIVES NEW_BUILD_DIRECTORY' \
    '       check-wasm-build.sh --check-{2611,2612}-producer [--hrmp-benchmarks] CARGO_REGISTRY_ARCHIVES NEW_STAGE_DIRECTORY' \
    'Rebuilds the pinned 2609 diagnostic relay guest (ordinary default features) with Rust 1.94.1 and wasm32v1-none.' \
    'With --hrmp-benchmarks, build a separate diagnostic guest with the four extra HRMP cases, not an ordinary-guest reproduction.' \
    'Needs the offline Cargo graph, SDK native build tools and several GiB. Never reuses an existing build directory.' \
    'Retains staged sources, logs and target even on failure. No node, genesis, onboarding or production qualification.' \
    'With either producer check, only stage the production producer sources and verify the derived lock and locked metadata offline.' \
    'Add --hrmp-benchmarks to stage the verified HRMP overlay and resolve rococo-runtime/runtime-benchmarks.' \
    'The staging mode needs a separate offline CARGO_HOME and Rust 1.94.1, but no Wasm target; it never compiles or qualifies a guest.'
}
case ${1:-} in -h|--help) usage; exit 0;; esac
bench=0
producer=0
while [[ ${1:-} == -* ]]; do
  case $1 in
    --hrmp-benchmarks) ((bench == 0)) || { usage >&2; exit 2; }; bench=1;;
    --check-2611-producer|--check-2612-producer) ((producer == 0)) || { usage >&2; exit 2; }; producer=${1:8:4};;
    *) usage >&2; exit 2;;
  esac
  shift
done
[[ $# == 2 && $2 != -* && -d $1 && ! -e $2 && ! -L $2 ]] || { usage >&2; exit 2; }
archives=$(realpath "$1"); work=$(realpath -m "$2")
profile=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
source "$profile/_profile.sh"
if ((producer)); then
  mkdir -- "$work"
  printf 'stage=%s\n' "$work"
  select_published_relay "$producer"
  stage_published_producer "$profile" "$archives" "$work" "$bench"
  printf 'PASS %s producer staged; locked offline metadata verified (hrmp-benchmarks=%s). No Wasm built.\n' "$producer" "$bench"
  exit 0
fi
cargo_home=$(realpath "${CARGO_HOME:-$HOME/.cargo}"); rustup_home=$(realpath "${RUSTUP_HOME:-$HOME/.rustup}")
# SDK splits WASM_BUILD_RUSTFLAGS on spaces.
[[ $work$cargo_home$rustup_home != *[[:space:]]* ]] || { echo 'Build and toolchain paths must have no whitespace' >&2; exit 2; }
rustup target list --installed --toolchain 1.94.1 | grep -Fx wasm32v1-none >/dev/null
mkdir -- "$work"; mkdir "$work/src"; cd "$work/src"
export CARGO_TARGET_DIR="$work/target" CARGO_NET_OFFLINE=true RUSTUP_TOOLCHAIN=1.94.1
stage_profile "$profile" "$archives" "$PWD"
selection=(-p rococo-runtime)
sources=(dmp.rs hrmp.rs dmp/inbound_downward_queue.rs)
if ((bench)); then
  stage_hrmp_benchmarks "$profile"
  # Features on an external dependency must be selected by the workspace member.
  # Build its existing test target without running it; the SDK build script emits the guest.
  cp "$profile/hrmp-benchmark-tests.rs" formation_checks.rs
  selection=(--test bounded_dmp --features rococo-runtime/runtime-benchmarks)
  sources+=(hrmp/benchmarking.rs hrmp/direct_notification.rs)
fi
unset SKIP_WASM_BUILD SKIP_ROCOCO_RUNTIME_WASM_BUILD CARGO_ENCODED_RUSTFLAGS WASM_BINARY_PATH WASM_TARGET_DIRECTORY WASM_BUILD_STD WASM_BUILD_CARGO_ARGS
export RUSTFLAGS='' WASM_BUILD_TOOLCHAIN=1.94.1 WASM_BUILD_WORKSPACE_HINT="$PWD" FORCE_WASM_BUILD="$PWD" WASM_BUILD_TYPE=production WASM_BUILD_NO_COLOR=1
export WASM_BUILD_RUSTFLAGS="--remap-path-prefix=$work=/deos/relay-build --remap-path-prefix=$cargo_home=/deos/cargo --remap-path-prefix=$rustup_home=/deos/rustup"
# The SDK clears RUSTFLAGS for its dummy crate. Target-specific flags take precedence over host-only Cargo build.rustflags there.
export CARGO_TARGET_WASM32V1_NONE_RUSTFLAGS="--remap-path-prefix=$work=/deos/relay-build" CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS="--remap-path-prefix=$work=/deos/relay-build"
printf 'work=%s\n' "$work"; rustc -Vv; cargo -V
cargo build --offline --locked --release "${selection[@]}" >"$work/build.log" 2>&1 || { tail -75 "$work/build.log" >&2; exit 1; }
guest="$CARGO_TARGET_DIR/release/wbuild/rococo-runtime"
regular="$guest/rococo_runtime.compact.compressed.wasm"; fast="$guest/fast_runtime_binary.rs.compact.compressed.wasm"
shopt -s nullglob
out=("$CARGO_TARGET_DIR"/release/build/rococo-runtime-*/out/wasm_binary.rs)
deps=("$guest"/target/wasm32v1-none/production/deps/polkadot_runtime_parachains-*.d)
[[ ${#out[@]} == 1 && ${#deps[@]} == 1 ]] || { echo 'Missing or ambiguous guest provenance' >&2; exit 1; }
grep -Fq "include_bytes!(\"$regular\")" "${out[0]}"; grep -Fq "include_bytes!(\"$fast\")" "${out[0]%/*}/fast_runtime_binary.rs"
for f in "${sources[@]}"; do grep -Fq "$PWD/polkadot/runtime/parachains/src/$f" "${deps[0]}"; done
sha256sum "$regular" "$fast"; test -s "$fast"; if cmp -s "$regular" "$fast"; then echo 'Ordinary and fast artifacts must be distinct' >&2; exit 1; fi
if ((bench)); then
  test -s "$regular"; test "$(sha256sum "$regular" | cut -d' ' -f1)" != "$profile_wasm_sha"
  sha256sum "$guest/Cargo.lock"
  printf 'PASS benchmark guest built (non-fast); this does not execute or price the four cases.\n'
  exit 0
fi
printf '%s  %s\n' "$profile_wasm_sha" "$regular" | sha256sum --check
printf 'PASS ordinary diagnostic Wasm reproduced; raw genesis and execution checks are separate.\n'
