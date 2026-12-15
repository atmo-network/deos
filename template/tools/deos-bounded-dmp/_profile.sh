# Shared inputs for the native and guest checks. Source from Bash with errexit and pipefail.
profile_wasm_sha=e891b57f255ea3643c24317bdf636deb34c91ebd4e4ee0c398de51eaf5639461
parachains_2611_crate=polkadot-runtime-parachains-31.0.0.crate
parachains_2611_sha=9bdfeb431e5083c4e1c6f668be82985b39b65d6e40e9d6c4b8fca6d95933d00a
formation_2611_sha=3afc644d3ba3edd53898a0975ce05440e2c42748c3cc0887199e3a29784c977b
rococo_2611_crate=rococo-runtime-41.0.0.crate
rococo_2611_sha=f7763b6d812a4d9e4c1ef8bead8e93248bba2885990b4ca2efa6f08fa07d0ca8
rococo_2611_lock_sha=44521346fe0c1543e8574f4c66d97d112b5d8310db3ab82bd97d33a30a0a6a71
preseed_2611_lock_sha=ab1f8671c7fb549e3efc84f94fa6e8200b1119f42f031f18992567f3a0b34e70
derived_2611_lock_sha=81b6a71b5e4ecb2608dc8f1a9f79ebb47f937705bd10c67f0ef5f11709a21474

stage_profile() (
  local profile=$1 archives=$2 stage=$3
cd "$archives"
sha256sum --check <<'EOF'
fec6e8c20dad8f68008b959acd40d1dd9d79240e7b9dcf6ee620089da618d33c  rococo-runtime-40.0.0.crate
b4422be345c02db85fe6fb6d824757be3fb8460828674f7a058c6c0309d9fc98  polkadot-runtime-parachains-30.0.0.crate
EOF
cd "$stage"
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
  sha256sum --check <<'EOF'
cb1ee98cde6629ff9b6ef0ee7089c84369c2f040e9323ecb05cba10dbac75b7a  polkadot/runtime/parachains/src/dmp.rs
03cc60680878a2000af17001eee153212480d563606fd5e481a2b6d3fb353dc5  polkadot/runtime/parachains/src/hrmp.rs
7022ce9b38cfbd4ef7851749be75ddea0a40f525161833536a9adfc41ddc6f2f  polkadot/runtime/parachains/src/dmp/inbound_downward_queue.rs
EOF
)

# Apply only to a freshly staged profile, never to the ordinary guest.
stage_hrmp_benchmarks() (
  local profile=$1 src
  src=polkadot/runtime/parachains/src/hrmp
  printf '%s  %s\n' 4f0e4b4d5f8244e8cc92eba9bb353e36164a4842dea6b6d1d5b3da4dcabacdc6 "$src/benchmarking.rs" | sha256sum --check
  git apply --unidiff-zero "$profile/hrmp-benchmark.patch"
  cp "$profile/hrmp-benchmark.rs" "$src/direct_notification.rs"
)

# Source-only 2611 probe. Applies only to a fresh disposable extraction.
check_2611_source() (
  local profile=$1 archives=$2 stage=$3
  printf '%s  %s\n' "$parachains_2611_sha" "$archives/$parachains_2611_crate" | sha256sum --check
  printf '%s  %s\n' "$formation_2611_sha" "$profile/formation-2611.patch" | sha256sum --check
  cd "$stage"
  mkdir -p polkadot/runtime/parachains
  tar -xzf "$archives/$parachains_2611_crate" --strip-components=1 -C polkadot/runtime/parachains
  sha256sum --check <<'EOF'
678f535789344a3ee7497d574b4a8b1b08bff9b33fefd5cbcc97bc6560cd5b71  polkadot/runtime/parachains/src/dmp.rs
56ea7e269dc7df068fba56424049d9c7592361262b5ffcebf89470b68f41c92d  polkadot/runtime/parachains/src/hrmp.rs
1e1b77adeb784d76695f55b0748dfbd43418dbef3758ecd6c53a178d0938cf9e  polkadot/runtime/parachains/src/hrmp/deposits.rs
b91e831d36cfbf7cb98a2af6b5f6ecf1dcc5125224dbabaabf33b97691f4f456  polkadot/runtime/parachains/src/dmp/inbound_downward_queue.rs
EOF
  git apply --check --unidiff-zero --whitespace=error "$profile/formation-2611.patch"
  git apply --unidiff-zero --whitespace=error "$profile/formation-2611.patch"
  sha256sum --check <<'EOF'
cb1ee98cde6629ff9b6ef0ee7089c84369c2f040e9323ecb05cba10dbac75b7a  polkadot/runtime/parachains/src/dmp.rs
88a72dac19e17c5796ef44ce8d790b979e1c980a76f48f2e17147d82c76108a6  polkadot/runtime/parachains/src/hrmp.rs
48cd42c3ffdc94ed5ef9f06baf16f901040dcbc31028364abe46a271115f97d9  polkadot/runtime/parachains/src/hrmp/deposits.rs
7022ce9b38cfbd4ef7851749be75ddea0a40f525161833536a9adfc41ddc6f2f  polkadot/runtime/parachains/src/dmp/inbound_downward_queue.rs
EOF
)

# Lock-only 2611 derivation probe. Reuses the source verification and never runs
# full metadata, graph validation, compilation or tests.
check_2611_lock() (
  local profile=$1 archives=$2 stage=$3
  check_2611_source "$profile" "$archives" "$stage"
  printf '%s  %s\n' "$rococo_2611_sha" "$archives/$rococo_2611_crate" | sha256sum --check
  cd "$stage"
  tar -xOzf "$archives/$rococo_2611_crate" rococo-runtime-41.0.0/Cargo.lock > Cargo.lock
  printf '%s  Cargo.lock\n' "$rococo_2611_lock_sha" | sha256sum --check
  local name_line version_line
  [[ $(grep -cxF 'name = "rococo-runtime"' Cargo.lock) == 1 ]]
  name_line=$(grep -nxF 'name = "rococo-runtime"' Cargo.lock | cut -d: -f1)
  version_line=$((name_line + 1))
  [[ $(sed -n "$((name_line - 1))p" Cargo.lock) == '[[package]]' ]]
  [[ $(sed -n "${version_line}p" Cargo.lock) == 'version = "41.0.0"' ]]
  [[ $(sed -n "$((version_line + 1))p" Cargo.lock) == 'dependencies = [' ]]
  awk -v at="$version_line" \
    -v src='source = "registry+https://github.com/rust-lang/crates.io-index"' \
    -v csum="checksum = \"$rococo_2611_sha\"" '
    NR == at { print; print src; print csum; next }
    { print }
  ' Cargo.lock > Cargo.lock.preseed
  mv Cargo.lock.preseed Cargo.lock
  printf '%s  Cargo.lock\n' "$preseed_2611_lock_sha" | sha256sum --check
  cp "$profile/native-check-2611.toml" Cargo.toml
  cp "$profile/formation_checks.rs" .
  local log=$stage/update.log
  cargo +1.94.1 update --offline --workspace >"$log" 2>&1 || { tail -80 "$log" >&2; exit 1; }
  printf '%s  Cargo.lock\n' "$derived_2611_lock_sha" | sha256sum --check
  [[ $(grep -c '^\[\[package\]\]$' Cargo.lock) == 559 ]] || { echo 'unexpected derived 2611 lock package count' >&2; exit 1; }
  [[ $(awk '/^name = "pallet-recovery"$/{getline; print}' Cargo.lock) == 'version = "51.0.0"' ]] || { echo 'unexpected derived pallet-recovery version' >&2; exit 1; }
)

# 2611 native probe. Reuses source and lock verification, then runs the shipped
# 12-test suite and all-targets Clippy against the derived lock offline.
check_2611_native() (
  local profile=$1 archives=$2 stage=$3
  check_2611_lock "$profile" "$archives" "$stage"
  cd "$stage"
  printf '%s  Cargo.lock\n' "$derived_2611_lock_sha" | sha256sum --check
  local log=$stage/tests.log
  cargo +1.94.1 test --locked --offline --test bounded_dmp -- --test-threads=1 >"$log" 2>&1 || { tail -80 "$log" >&2; exit 1; }
  grep -E 'test .*\.\.\.|test result:' "$log" || { tail -80 "$log" >&2; exit 1; }
  [[ $(grep -cE '^test result: ' "$log") == 1 ]] || { echo 'unexpected 2611 test result summaries' >&2; tail -80 "$log" >&2; exit 1; }
  grep -qE '^test result: ok\. 12 passed; 0 failed; 0 ignored; [0-9]+ measured; 0 filtered out; finished in [0-9.]+s$' "$log" || { echo 'unexpected 2611 test result count' >&2; tail -80 "$log" >&2; exit 1; }
  [[ $(grep -cE '^test .* \.\.\. ok$' "$log") == 12 ]] || { echo 'unexpected 2611 passed test lines' >&2; tail -80 "$log" >&2; exit 1; }
  cargo +1.94.1 clippy --locked --offline --all-targets -- -D warnings
)
