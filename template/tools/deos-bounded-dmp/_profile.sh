# Shared inputs for the native and guest checks. Source from Bash with errexit and pipefail.
profile_wasm_sha=e891b57f255ea3643c24317bdf636deb34c91ebd4e4ee0c398de51eaf5639461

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
