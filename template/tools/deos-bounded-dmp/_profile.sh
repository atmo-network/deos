# Shared inputs for the native and guest checks. Source from Bash with errexit and pipefail.
profile_wasm_sha=e891b57f255ea3643c24317bdf636deb34c91ebd4e4ee0c398de51eaf5639461
# The two published generations share all four pristine and patched files.
# Select all package, producer and lock inputs together before entering either path.
select_published_relay() {
  relay_generation=$1
  case $relay_generation in
    2611)
      parachains_version=31.0.0
      parachains_sha=9bdfeb431e5083c4e1c6f668be82985b39b65d6e40e9d6c4b8fca6d95933d00a
      rococo_version=41.0.0
      rococo_sha=f7763b6d812a4d9e4c1ef8bead8e93248bba2885990b4ca2efa6f08fa07d0ca8
      rococo_lock_sha=44521346fe0c1543e8574f4c66d97d112b5d8310db3ab82bd97d33a30a0a6a71
      preseed_lock_sha=ab1f8671c7fb549e3efc84f94fa6e8200b1119f42f031f18992567f3a0b34e70
      derived_lock_sha=422716ecc8b77b3a86ea5809a6663467c5e51ea6beda0e74f736a31e6cfd8541
      producer_lock_sha=1bffbf350ab791974bc9a23aaeb2620ada6f22bb471d67200729570ee9ad6709
      producer_manifest_sha=68aaa28aa8dd330e6fc6937606b1659bd744ff902c857e21ab7f26d7812223dc
      rococo_source_sha=d8e06d707f4694bce306140fce9f914edc3437906d659158f87f546cc1fd35c9
      lock_packages=559 recovery_version=51.0.0 ;;
    2612)
      parachains_version=32.0.0
      parachains_sha=3c5342fb583d06b3d2e27330ce3678f6eeb8d73ff648fccf6ec031bb154fe46a
      rococo_version=43.0.0
      rococo_sha=6d6ee838fc3f312de1c944cea92cc6d02c5937398b33a25f5f4be8aa4de4414f
      rococo_lock_sha=6e24d802a8fe5345eb5a7a40ff33e5627dd3bfc5c96a8fa99a0476124ed75787
      preseed_lock_sha=dd2a5b91996a1dc9f5cb8be18c4ccc3eabd86e623b4fb92728603abce9a404a4
      derived_lock_sha=2c15a8c94ae0f1d1cdc5956a103f0db0a4e53c947dabbf47c6fee05f9e2af476
      producer_lock_sha=317cb31c18d314a418800a6ab45a9bf14dfd6a5f2e20846a9e78621ce1d78484
      producer_manifest_sha=d737662e231802d5c12e511784a36bd9b165655e0187c00e4783d578e569e60d
      rococo_source_sha=572e9b0c735a2dd1b94a917da679f855aad969fdb7d244b61166bbefcaa7b032
      lock_packages=575 recovery_version=52.0.0 ;;
    *) echo 'Unknown published relay generation' >&2; return 2 ;;
  esac
  parachains_crate=polkadot-runtime-parachains-$parachains_version.crate
  rococo_crate=rococo-runtime-$rococo_version.crate
}

formation_sha=3afc644d3ba3edd53898a0975ce05440e2c42748c3cc0887199e3a29784c977b
hrmp_benchmark_pre_sha=4f0e4b4d5f8244e8cc92eba9bb353e36164a4842dea6b6d1d5b3da4dcabacdc6
hrmp_benchmark_patch_sha=6a90486cb9529180a0c15e324c9c8504174004187a0eec2fc525a1ffcf8400af
hrmp_benchmark_post_sha=e73a4476307365100d35df9756dfb5fdac9fce1ac74c1ae6bb1b3d8c92306b7c
hrmp_direct_notification_sha=a02dfdf0fc8b66f1063cc604acf4bbfca2c0a8415c7e8602913e51a25568e243
hrmp_benchmark_tests_sha=9d8f0c3b5e7a2614dc04337546eb92008230049ca36d59b4c7a261e1fc9f67c4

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
  printf '%s  %s\n' "$hrmp_benchmark_pre_sha" "$src/benchmarking.rs" | sha256sum --check
  git apply --unidiff-zero "$profile/hrmp-benchmark.patch"
  cp "$profile/hrmp-benchmark.rs" "$src/direct_notification.rs"
)

# Source-only published probe. Applies only to a fresh disposable extraction.
check_published_source() (
  local profile=$1 archives=$2 stage=$3
  printf '%s  %s\n' "$parachains_sha" "$archives/$parachains_crate" | sha256sum --check
  printf '%s  %s\n' "$formation_sha" "$profile/formation-2611.patch" | sha256sum --check
  cd "$stage"
  mkdir -p polkadot/runtime/parachains
  tar -xzf "$archives/$parachains_crate" --strip-components=1 -C polkadot/runtime/parachains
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

ordinary_2611_sha=4ed9c3b798889942cf158ced6e12f3d1b3830a26cc640c934cac88319e404ca8

# Consume only private copies of the pinned 2611 diagnostic inputs.
copy_2611_diagnostic_inputs() {
  local cli_input=$1 wasm_input=$2 work=$3 cli_sha
  [[ $(uname -s) == Linux && $(uname -m) == x86_64 ]] || { echo '2611 diagnostic requires Linux x86_64' >&2; return 2; }
  case ${4:-ordinary} in
    ordinary)
      bin=$work/polkadot
      cli_sha=5a37c2fd8f5183a1ce450dd972622d1eefe0d2424c86e2cfc42a84f5c7751df8
      sha=$ordinary_2611_sha ;;
    hrmp-benchmarks)
      bin=$work/frame-omni-bencher
      cli_sha=0603e5c3910aa8a7e901705cfa111ba367f5ba0464ca3df1bac9cd51ae6b9fae
      sha=b6b5fb4b388ea52d2489f0e729922e4d55d24f97160ec67593a43fb44c3d6491 ;;
    *) echo 'Unknown 2611 diagnostic role' >&2; return 2 ;;
  esac
  wasm=$work/guest.wasm
  cp -- "$cli_input" "$bin"
  cp -- "$wasm_input" "$wasm"
  if ! printf '%s  %s\n' "$cli_sha" "$bin" | sha256sum --check --status; then
    echo "2611 diagnostic ${bin##*/} SHA256 mismatch" >&2; return 2
  fi
  if ! printf '%s  %s\n' "$sha" "$wasm" | sha256sum --check --status; then
    echo "2611 diagnostic ${4:-ordinary} guest SHA256 mismatch" >&2; return 2
  fi
  chmod u+x -- "$bin"
}

# Both workspaces start from the same verified registry preseed.
preseed_published_lock() (
  local profile=$1 archives=$2 stage=$3
  check_published_source "$profile" "$archives" "$stage"
  printf '%s  %s\n' "$rococo_sha" "$archives/$rococo_crate" | sha256sum --check
  cd "$stage"
  tar -xOzf "$archives/$rococo_crate" "rococo-runtime-$rococo_version/Cargo.lock" > Cargo.lock
  printf '%s  Cargo.lock\n' "$rococo_lock_sha" | sha256sum --check
  local name_line version_line
  [[ $(grep -cxF 'name = "rococo-runtime"' Cargo.lock) == 1 ]]
  name_line=$(grep -nxF 'name = "rococo-runtime"' Cargo.lock | cut -d: -f1)
  version_line=$((name_line + 1))
  [[ $(sed -n "$((name_line - 1))p" Cargo.lock) == '[[package]]' ]]
  [[ $(sed -n "${version_line}p" Cargo.lock) == "version = \"$rococo_version\"" ]]
  [[ $(sed -n "$((version_line + 1))p" Cargo.lock) == 'dependencies = [' ]]
  awk -v at="$version_line" \
    -v src='source = "registry+https://github.com/rust-lang/crates.io-index"' \
    -v csum="checksum = \"$rococo_sha\"" '
    NR == at { print; print src; print csum; next }
    { print }
  ' Cargo.lock > Cargo.lock.preseed
  mv Cargo.lock.preseed Cargo.lock
  printf '%s  Cargo.lock\n' "$preseed_lock_sha" | sha256sum --check
)

derive_published_lock() (
  local expected=$1 log=update.log
  cargo +1.94.1 update --offline --workspace >"$log" 2>&1 || { tail -80 "$log" >&2; exit 1; }
  printf '%s  Cargo.lock\n' "$expected" | sha256sum --check
  [[ $(grep -c '^\[\[package\]\]$' Cargo.lock) == "$lock_packages" ]] || { echo 'unexpected derived relay lock package count' >&2; exit 1; }
  [[ $(awk '/^name = "pallet-recovery"$/{getline; print}' Cargo.lock) == "version = \"$recovery_version\"" ]] || { echo 'unexpected derived pallet-recovery version' >&2; exit 1; }
)

# Lock-only native derivation; no full metadata, compilation or tests.
check_published_lock() (
  local profile=$1 archives=$2 stage=$3
  preseed_published_lock "$profile" "$archives" "$stage"
  cd "$stage"
  cp "$profile/native-check-$relay_generation.toml" Cargo.toml
  cp "$profile/formation_checks.rs" .
  cp "$profile/tests/signed_sender.rs" .
  cp "$profile/../../runtime/src/tests/production_block_replay/parent_dmp/"{relay_wire,router_topic}.rs .
  derive_published_lock "$derived_lock_sha"
)

# Stage the production producer graph without invoking any build script.
stage_published_producer() (
  local profile=$1 archives=$2 stage=$3 bench=$4
  preseed_published_lock "$profile" "$archives" "$stage"
  cd "$stage"
  local runtime=rococo-runtime-$rococo_version
  tar -xzf "$archives/$rococo_crate" "$runtime"
  if [[ $relay_generation == 2611 ]]; then
    # Only the preceding publication differs from its tag's spec version.
    printf '%s  %s\n' af566f55e53751ee5acafb0b6c419f3fe9c7bc9d011cf9be6fb3325da1091345 "$runtime/src/lib.rs" | sha256sum --check
    sed -i 's/spec_version: 1_026_000,/spec_version: 1_026_001,/' "$runtime/src/lib.rs"
  fi
  printf '%s  %s\n' "$rococo_source_sha" "$runtime/src/lib.rs" | sha256sum --check
  cp "$profile/wasm-producer-$relay_generation.toml" Cargo.toml
  printf '%s  Cargo.toml\n' "$producer_manifest_sha" | sha256sum --check
  mkdir src
  printf '%s\n' '// Minimal workspace member target used only to host the rococo-runtime Wasm producer dependency.' > src/lib.rs
  derive_published_lock "$producer_lock_sha"
  local -a features=()
  if ((bench)); then
    stage_published_hrmp_overlay "$profile"
    features=(--features rococo-runtime/runtime-benchmarks)
  fi
  cargo +1.94.1 metadata --offline --locked --format-version 1 "${features[@]}" >/dev/null
  printf '%s  Cargo.lock\n' "$producer_lock_sha" | sha256sum --check
)

# Shared locked-offline test and Clippy flow for the staged relay profiles.
run_published_suite() (
  local stage=$1 target=$2 count=$3 features=$4
  shift 4
  local -a flags=()
  [[ -z $features ]] || flags=(--features "$features")
  local log="$stage/$target.log"
  local -a selection=()
  local filtered=0
  if [[ ${1:-} == --exact ]]; then
    filtered=$2
    shift 2
    selection=(--exact "$@")
  fi
  cargo +1.94.1 test --locked --offline "${flags[@]}" --test "$target" -- --test-threads=1 "${selection[@]}" >"$log" 2>&1 || { tail -80 "$log" >&2; exit 1; }
  grep -E 'test .*\.\.\.|test result:' "$log" || { tail -80 "$log" >&2; exit 1; }
  [[ $(grep -cE '^test result: ' "$log") == 1 ]] || { echo 'unexpected relay test result summaries' >&2; tail -80 "$log" >&2; exit 1; }
  grep -qE "^test result: ok\. $count passed; 0 failed; 0 ignored; [0-9]+ measured; $filtered filtered out; finished in [0-9.]+s$" "$log" || { echo 'unexpected relay test result count' >&2; tail -80 "$log" >&2; exit 1; }
  [[ $(grep -cE '^test .* \.\.\. ok$' "$log") == "$count" ]] || { echo 'unexpected relay passed test lines' >&2; tail -80 "$log" >&2; exit 1; }
  if (($#)); then
    local actual expected
    actual=$(grep -E '^test .* \.\.\. ok$' "$log" | sed -E 's/^test (.*) \.\.\. ok$/\1/' | LC_ALL=C sort)
    expected=$(printf '%s\n' "$@" | LC_ALL=C sort)
    [[ $actual == "$expected" ]] || { echo 'unexpected relay passed test names' >&2; tail -80 "$log" >&2; exit 1; }
  fi
  cargo +1.94.1 clippy --locked --offline "${flags[@]}" --all-targets -- -D warnings
)

# Diagnostic only. Apply after source and lock checks, never in the producer.
check_published_split_refusal() { check_split_overlay "$@" split-refusal; }
check_published_split_funded() { check_split_overlay "$@" split-funded; }

check_split_overlay() (
  local profile=$1 archives=$2 stage=$3 mode=$4
  check_published_lock "$profile" "$archives" "$stage"
  cd "$stage"
  # The staged packages have the same Cargo identities but different sources.
  # Never reuse the baseline's test executables or patched dependencies.
  if [[ -n ${CARGO_TARGET_DIR:-} ]]; then
    export CARGO_TARGET_DIR="$CARGO_TARGET_DIR/$mode"
  fi
  git apply --unidiff-zero --whitespace=error "$profile/split-refusal.patch"
  local detector=polkadot/runtime/parachains/src/dmp/split_refusal.rs
  cp "$profile/split_refusal.rs" "$detector"
  # Compile the destination's two pure predicates, not a second wire specification.
  sed -n '/^pub(super) fn parent_amount(/,/^}/p; /^pub(super) fn parent_split</,/^}/p' \
    "$profile/../../runtime/src/configs/xcm_config/queue.rs" >> "$detector"
  cp "$profile/tests/split_refusal.rs" .
  printf '\ninclude!("split_refusal.rs");\n' >> signed_sender.rs
  local -a cases=(split_refusal_at_final_append)
  if [[ $mode == split-funded ]]; then
    local runtime=rococo-runtime-$rococo_version
    tar -xzf "$archives/$rococo_crate" "$runtime"
    printf '%s  %s\n' "$rococo_source_sha" "$runtime/src/lib.rs" | sha256sum --check
    # Change only Rococo's source identity in the already verified lock.
    printf 'rococo-runtime = { path = "%s" }\n' "$runtime" >> Cargo.toml
    sed -i '/^name = "rococo-runtime"$/,+3 { /^source = /d; /^checksum = /d; }' Cargo.lock
    git apply --unidiff-zero --whitespace=error "$profile/split-funded.patch"
    cp "$profile/../../runtime/src/tests/production_block_replay/parent_dmp/credited_head.rs" .
    cp "$profile/split_funded.rs" polkadot/runtime/parachains/src/dmp/
    cp "$profile/tests/split_funded.rs" .
    printf '\ninclude!("split_funded.rs");\n' >> signed_sender.rs
    cases+=(signed_fixed_split one_grant_at_two_free_slots signed_split_distinguishes_routability_from_installation
      validation_code_change_closes_only_unused_permission offboarding_closes_before_dmp_cleanup
      outstanding_split_blocks_cleanup_even_after_transport_pruning)
  fi
  run_published_suite "$stage" bounded_dmp 12 ''
  run_published_suite "$stage" signed_sender "${#cases[@]}" '' --exact 2 "${cases[@]}"
)

# Native probe. Reuses source and lock verification, then runs the shipped
# 12 formation checks and two signed-sender checks with all-targets Clippy.
check_published_native() (
  local profile=$1 archives=$2 stage=$3
  check_published_lock "$profile" "$archives" "$stage"
  cd "$stage"
  printf '%s  Cargo.lock\n' "$derived_lock_sha" | sha256sum --check
  run_published_suite "$stage" bounded_dmp 12 ''
  run_published_suite "$stage" signed_sender 2 '' \
    funded_signed_extrinsic_admits_split_parent_transfer \
    signed_retry_descends_but_root_dmp_preserves_parent
)

stage_published_hrmp_overlay() (
  local profile=$1 src=polkadot/runtime/parachains/src/hrmp
  printf '%s  %s\n' "$hrmp_benchmark_pre_sha" "$src/benchmarking.rs" | sha256sum --check
  printf '%s  %s\n' "$hrmp_benchmark_patch_sha" "$profile/hrmp-benchmark.patch" | sha256sum --check
  git apply --check --unidiff-zero --whitespace=error "$profile/hrmp-benchmark.patch"
  git apply --unidiff-zero --whitespace=error "$profile/hrmp-benchmark.patch"
  printf '%s  %s\n' "$hrmp_benchmark_post_sha" "$src/benchmarking.rs" | sha256sum --check
  printf '%s  %s\n' "$hrmp_direct_notification_sha" "$profile/hrmp-benchmark.rs" | sha256sum --check
  cp "$profile/hrmp-benchmark.rs" "$src/direct_notification.rs"
  printf '%s  %s\n' "$hrmp_direct_notification_sha" "$src/direct_notification.rs" | sha256sum --check
)

# HRMP benchmark fixture probe; only the native harness needs the tests.
check_published_hrmp_benchmarks() (
  local profile=$1 archives=$2 stage=$3
  check_published_lock "$profile" "$archives" "$stage"
  cd "$stage"
  printf '%s  Cargo.lock\n' "$derived_lock_sha" | sha256sum --check
  stage_published_hrmp_overlay "$profile"
  printf '%s  %s\n' "$hrmp_benchmark_tests_sha" "$profile/hrmp-benchmark-tests.rs" | sha256sum --check
  cp "$profile/hrmp-benchmark-tests.rs" formation_checks.rs
  run_published_suite "$stage" bounded_dmp 5 rococo-runtime/runtime-benchmarks \
    non_system_reservation_and_rollback open_last_slot open_full accept_last_slot accept_full
)
