#!/usr/bin/env bash
set -euo pipefail

usage() {
  printf '%s\n' 'Usage: bash check-source.sh [--native-close|--native-rollback|--native-inclusion|--native-releases|--native-sender-link] CARGO_REGISTRY_ARCHIVES' \
    'Verify the closed relay delta on a temporary 2611 formation tree, then remove it.' \
    'Default: source only, with Bash, git, tar and sha256sum. No Cargo.' \
    '--native-close: also require GNU sed, jq, Rust 1.94.1 with' \
    'Clippy and cached dependencies for the locked offline close/drain fixture.' \
    '--native-rollback: same requirements; add two full-queue close/retry tests without tracing.' \
    '--native-inclusion: same requirements; add six signed availability and UMP routing tests.' \
    '--native-releases: same requirements; add test-only release tracing and five session controls.' \
    '--native-sender-link: same requirements plus DEOS_SENDER_WORKTREE and optional' \
    'DEOS_SENDER_CARGO_TARGET_DIR; link sender upward, Suspend/Resume and multi-peer horizontal output to signed inclusion.' \
    'No guest, network or qualification. CARGO_TARGET_DIR may retain build output.'
}
native=''
case ${1:-} in
  -h|--help) usage; exit 0;;
  --native-close|--native-rollback|--native-inclusion|--native-releases|--native-sender-link) native=$1; shift;;
esac
[[ $# == 1 && -d $1 ]] || { usage >&2; exit 2; }
archives=$(cd "$1" && pwd -P)
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)
profile=$(cd "$here/../../template/tools/deos-bounded-dmp" && pwd -P)
source "$profile/_profile.sh"
select_published_relay 2611
work=$(mktemp -d); trap 'rm -rf -- "$work"' EXIT
work=$(cd "$work" && pwd -P)
if [[ -n $native ]]; then
  export CARGO_NET_OFFLINE=true SKIP_WASM_BUILD=1
  check_published_lock "$profile" "$archives" "$work"
else
  check_published_source "$profile" "$archives" "$work"
fi
cd "$work"
src=polkadot/runtime/parachains/src
patch=$here/closed-2611.patch
printf '%s  %s\n' 8cbbda66c4beb3859f797897bf163807a381a97fd1e16fe0c13ac2222975d8ac "$patch" | sha256sum --check
# Formation already checked the other four inputs, including hrmp/deposits.rs.
(cd "$src" && sha256sum --check <<'EOF'
9be21886f5dbfa8dc082b97e37b45eb2e9657a50ed8481c2095030a155d87656  configuration.rs
4f0e4b4d5f8244e8cc92eba9bb353e36164a4842dea6b6d1d5b3da4dcabacdc6  hrmp/benchmarking.rs
34cc2192e537777923293967ff19b980b66d033704a1168e1c6794181851b046  hrmp/tests.rs
941de9365dcf7b3f016af0ea42b5e2727fe4a665265809f7f8c7480b1643a0e7  inclusion/benchmarking.rs
075210324240950cb336dc191682382f8978c95cbaf1fe1b7a5250d2b276663e  inclusion/mod.rs
b5544387a5f41afe4dd5b889cf9ff4334a088b93c3c9ff07a9f911d3b6f27d6e  paras/mod.rs
EOF
)
git apply --check --unidiff-zero --whitespace=error "$patch"
git apply --unidiff-zero --whitespace=error "$patch"
(cd "$src" && sha256sum --check <<'EOF'
fe941e62dab659e1d8b1c1516c17683346975d4fc51f08a570304f7a04f69dda  configuration.rs
46c9bcd10405bf19a76436543773fde95cafde29ba5bcffc8014453e0800bd7b  dmp.rs
7022ce9b38cfbd4ef7851749be75ddea0a40f525161833536a9adfc41ddc6f2f  dmp/inbound_downward_queue.rs
c3b2027f93eb040638d4af29a454efc01325554efb0307b814e79fdb526bf878  hrmp.rs
d93ed58a796e45256d1a75879373c77cba346838b997846fe8240aecb1ddd227  hrmp/benchmarking.rs
48cd42c3ffdc94ed5ef9f06baf16f901040dcbc31028364abe46a271115f97d9  hrmp/deposits.rs
c9ad64c7edb2f3b9491353cab47443e4a664ea3d6d196c9f325898ac64cedc42  hrmp/tests.rs
61f4940f02c3142c4bdd356321afa9f5355ec5a4d07560501fe03b98c1d5c53a  inclusion/benchmarking.rs
e0047422bab4bbce20a883cb5220ceac3251ad3563f372999ca06b1523417ab9  inclusion/mod.rs
d0990ba282c383c003664d5a26a022dfa9d31270a4a74d995808f459acf42e56  paras/mod.rs
EOF
)
if [[ -z $native ]]; then
  printf '%s\n' 'PASS 2611 closed relay source only (10 postimages)'
  exit 0
fi

# Use the historical fixture verbatim, not its 2609 manifest, locks or receipts.
cp "$here/hrmp_close_drain_guard_audit.rs" formation_checks.rs
printf '%s  formation_checks.rs\n' fec4a2db737315808aa4b5938d5aa4393ddc60ad1ee8894d1c94e953ff5305a2 | sha256sum --check
# The closed fixture predates the signed-sender target and its five direct dependencies.
# Recover the reviewed manifest exactly before comparing the lock and graph.
sed -i -e '/^frame-system = /,/^sp-core = /d' \
  -e '/^path = "formation_checks.rs"$/,/^\[patch.crates-io\]$/{ /^path = "formation_checks.rs"$/b; /^\[patch.crates-io\]$/b; d; }' \
  -e '/^\[\[test\]\]$/i [dev-dependencies]\nsp-genesis-builder = "=0.26.0"\nserde_json = "=1.0.150"' Cargo.toml
printf '%s  Cargo.toml\n' 8e0641e44b180163ef70cee1d595a8c9d0b5b09bb7f55d89c50b0398edfbe3a2 | sha256sum --check
cargo +1.94.1 update --offline --workspace
printf '%s  Cargo.lock\n' a62fd3eeacf92bef968b132651700fd048a5c102549ad43fcf58cba9af2e622d | sha256sum --check
cargo +1.94.1 metadata --offline --locked --format-version 1 | jq -e --arg dir "$work" '
  .resolve.root as $root |
  [.packages[] | select(.source == null)] as $local |
  [$local[] | select(.manifest_path == ($dir + "/polkadot/runtime/parachains/Cargo.toml")) | .id] as $patch |
  [.packages[] | select(.name == "rococo-runtime") | .id] as $rococo |
  (.packages | length) == 559 and (.resolve.nodes | length) == 559 and
  ([.resolve.nodes[].dependencies[]] | length) == 2331 and
  ($local | length) == 2 and ($patch | length) == 1 and ($rococo | length) == 1 and
  ([.resolve.nodes[] | select(.id == $root) | .dependencies[]] | length) == 10 and
  ([.resolve.nodes[] | select(.id == $root or .id == $rococo[0]) |
      [.deps[] | select(.name == "polkadot_runtime_parachains") | .pkg]] == [$patch, $patch])
' >/dev/null || { echo 'Unexpected 2611 close/drain dependency graph' >&2; exit 1; }
control=real_rococo_bound_close_ack_rejects_unacked_inflight_and_reopen_replay
if [[ $native == --native-close ]]; then
  run_published_suite "$work" bounded_dmp 1 '' "$control"
  printf '%s\n' 'PASS 2611 native close/drain fixture only'
  exit 0
fi

if [[ $native == --native-rollback ]]; then
  cp "$here/close_rollback.rs" .
  printf '%s  close_rollback.rs\n' 35bb9bc7be34942b90c639ed4610b49f5f0a6c98d16dd21ac8a1eda9515ffe69 | sha256sum --check
  printf '\n#[cfg(test)]\nmod close_rollback;\n' >> formation_checks.rs
  run_published_suite "$work" bounded_dmp 3 '' "$control" \
    close_rollback::sender_second_notice_rolls_back_then_retries_once \
    close_rollback::recipient_single_notice_rolls_back_then_retries_once
  printf '%s\n' 'PASS 2611 native close rollback and retry only'
  exit 0
fi

if [[ $native == --native-inclusion ]]; then
  cp "$here/ack_inclusion.rs" .
  printf '%s  ack_inclusion.rs\n' 61928178802778c4665d796475a6bb1e7fbd0e7f4f268a0b64b614e08c8311b3 | sha256sum --check
  printf '\n#[cfg(test)]\nmod ack_inclusion;\n' >> formation_checks.rs
  run_published_suite "$work" bounded_dmp 7 '' "$control" \
    ack_inclusion::matching_ack_is_consumed_only_at_inclusion \
    ack_inclusion::ordinary_ump_is_enqueued_without_acknowledging \
    ack_inclusion::mixed_ump_preserves_both_neighbors \
    ack_inclusion::stale_and_wrong_recipient_envelopes_are_consumed_without_acknowledging \
    ack_inclusion::other_origin_cannot_acknowledge \
    ack_inclusion::wrong_prefix_and_length_are_not_reserved
  printf '%s\n' 'PASS 2611 native candidate inclusion and UMP routing only'
  exit 0
fi

if [[ $native == --native-sender-link ]]; then
  cp "$here/ack_link.rs" .
  printf '%s  ack_link.rs\n' 78871d91857a7dfe0cda4f88b44f10eb4cabc8d8f2bf9b9d586da170a15c0271 | sha256sum --check
  printf '\n#[cfg(test)]\nmod ack_link;\n' >> formation_checks.rs
  sender=${DEOS_SENDER_WORKTREE:-$(cd "$here/../.." && pwd -P)}
  [[ -f $sender/template/runtime/Cargo.toml ]] || { echo 'DEOS_SENDER_WORKTREE must name the sender worktree' >&2; exit 1; }
  witness=$work/relay-link-input.bin
  output=$work/relay-link-output.bin
  horizontal=$work/relay-link-horizontal.bin
  resume=$work/relay-link-resume.bin
  multi=$work/relay-link-multi.bin
  response_witness=$work/relay-link-response-input.bin
  response_output=$work/relay-link-response-output.bin
  response_horizontal=$work/relay-link-response-horizontal.bin
  response_resume=$work/relay-link-response-resume.bin
  response_multi=$work/relay-link-response-multi.bin
  response_four=$work/relay-link-response-four.bin
  log=$work/link-witness.log
  DEOS_RELAY_LINK_IN="$witness" cargo +1.94.1 test --locked --offline --test bounded_dmp ack_link::relay_link_close_witness -- --exact --nocapture >"$log" 2>&1 || { tail -80 "$log" >&2; exit 1; }
  grep -q '^test ack_link::relay_link_close_witness \.\.\. ok$' "$log" || { tail -80 "$log" >&2; exit 1; }
  log=$work/response-link-witness.log
  DEOS_RELAY_RESPONSE_LINK_IN="$response_witness" cargo +1.94.1 test --locked --offline --test bounded_dmp ack_link::response_link_close_witness -- --exact --nocapture >"$log" 2>&1 || { tail -80 "$log" >&2; exit 1; }
  grep -q '^test ack_link::response_link_close_witness \.\.\. ok$' "$log" || { tail -80 "$log" >&2; exit 1; }
  log=$work/link-sender.log
  (cd "$sender/template" && DEOS_RELAY_LINK_IN="$witness" DEOS_RELAY_LINK_OUT="$output" CARGO_TARGET_DIR="${DEOS_SENDER_CARGO_TARGET_DIR:-$work/sender-target}" cargo +1.94.1 test --locked -p deos-runtime --lib relay_sender_link_emits_collation_output -- --ignored --nocapture) >"$log" 2>&1 || { tail -80 "$log" >&2; exit 1; }
  grep -q '^test .*relay_sender_link_emits_collation_output \.\.\. ok$' "$log" || { tail -80 "$log" >&2; exit 1; }
  [[ -s $output ]] || { echo 'sender emitted no relay link output' >&2; exit 1; }
  log=$work/link-sender-horizontal.log
  (cd "$sender/template" && DEOS_RELAY_LINK_IN="$witness" DEOS_RELAY_LINK_HORIZONTAL_OUT="$horizontal" CARGO_TARGET_DIR="${DEOS_SENDER_CARGO_TARGET_DIR:-$work/sender-target}" cargo +1.94.1 test --locked -p deos-runtime --lib relay_sender_link_emits_horizontal_suspend -- --ignored --nocapture) >"$log" 2>&1 || { tail -80 "$log" >&2; exit 1; }
  grep -q '^test .*relay_sender_link_emits_horizontal_suspend \.\.\. ok$' "$log" || { tail -80 "$log" >&2; exit 1; }
  [[ -s $horizontal ]] || { echo 'sender emitted no horizontal link output' >&2; exit 1; }
  log=$work/link-sender-resume.log
  (cd "$sender/template" && DEOS_RELAY_LINK_IN="$witness" DEOS_RELAY_LINK_RESUME_OUT="$resume" CARGO_TARGET_DIR="${DEOS_SENDER_CARGO_TARGET_DIR:-$work/sender-target}" cargo +1.94.1 test --locked -p deos-runtime --lib relay_sender_link_emits_horizontal_resume -- --ignored --nocapture) >"$log" 2>&1 || { tail -80 "$log" >&2; exit 1; }
  grep -q '^test .*relay_sender_link_emits_horizontal_resume \.\.\. ok$' "$log" || { tail -80 "$log" >&2; exit 1; }
  [[ -s $resume ]] || { echo 'sender emitted no horizontal resume link output' >&2; exit 1; }
  log=$work/link-sender-multi.log
  (cd "$sender/template" && DEOS_RELAY_LINK_IN="$witness" DEOS_RELAY_LINK_MULTI_OUT="$multi" CARGO_TARGET_DIR="${DEOS_SENDER_CARGO_TARGET_DIR:-$work/sender-target}" cargo +1.94.1 test --locked -p deos-runtime --lib relay_sender_link_emits_horizontal_multi_peer -- --ignored --nocapture) >"$log" 2>&1 || { tail -80 "$log" >&2; exit 1; }
  grep -q '^test .*relay_sender_link_emits_horizontal_multi_peer \.\.\. ok$' "$log" || { tail -80 "$log" >&2; exit 1; }
  [[ -s $multi ]] || { echo 'sender emitted no horizontal multi-peer link output' >&2; exit 1; }
  log=$work/response-link-sender.log
  (cd "$sender/template" && DEOS_RELAY_RESPONSE_LINK_IN="$response_witness" DEOS_RELAY_RESPONSE_LINK_OUT="$response_output" CARGO_TARGET_DIR="${DEOS_SENDER_CARGO_TARGET_DIR:-$work/sender-target}" cargo +1.94.1 test --locked -p deos-runtime --lib relay_sender_link_emits_response_collation_output -- --ignored --nocapture) >"$log" 2>&1 || { tail -80 "$log" >&2; exit 1; }
  grep -q '^test .*relay_sender_link_emits_response_collation_output \.\.\. ok$' "$log" || { tail -80 "$log" >&2; exit 1; }
  [[ -s $response_output ]] || { echo 'sender emitted no response link output' >&2; exit 1; }
  log=$work/response-link-sender-horizontal.log
  (cd "$sender/template" && DEOS_RELAY_RESPONSE_LINK_IN="$response_witness" DEOS_RELAY_RESPONSE_LINK_HORIZONTAL_OUT="$response_horizontal" CARGO_TARGET_DIR="${DEOS_SENDER_CARGO_TARGET_DIR:-$work/sender-target}" cargo +1.94.1 test --locked -p deos-runtime --lib relay_sender_link_emits_response_horizontal_suspend -- --ignored --nocapture) >"$log" 2>&1 || { tail -80 "$log" >&2; exit 1; }
  grep -q '^test .*relay_sender_link_emits_response_horizontal_suspend \.\.\. ok$' "$log" || { tail -80 "$log" >&2; exit 1; }
  [[ -s $response_horizontal ]] || { echo 'sender emitted no response horizontal link output' >&2; exit 1; }
  log=$work/response-link-sender-resume.log
  (cd "$sender/template" && DEOS_RELAY_RESPONSE_LINK_IN="$response_witness" DEOS_RELAY_RESPONSE_LINK_RESUME_OUT="$response_resume" CARGO_TARGET_DIR="${DEOS_SENDER_CARGO_TARGET_DIR:-$work/sender-target}" cargo +1.94.1 test --locked -p deos-runtime --lib relay_sender_link_emits_response_horizontal_resume -- --ignored --nocapture) >"$log" 2>&1 || { tail -80 "$log" >&2; exit 1; }
  grep -q '^test .*relay_sender_link_emits_response_horizontal_resume \.\.\. ok$' "$log" || { tail -80 "$log" >&2; exit 1; }
  [[ -s $response_resume ]] || { echo 'sender emitted no response horizontal resume link output' >&2; exit 1; }
  log=$work/response-link-sender-multi.log
  (cd "$sender/template" && DEOS_RELAY_RESPONSE_LINK_IN="$response_witness" DEOS_RELAY_RESPONSE_LINK_MULTI_OUT="$response_multi" CARGO_TARGET_DIR="${DEOS_SENDER_CARGO_TARGET_DIR:-$work/sender-target}" cargo +1.94.1 test --locked -p deos-runtime --lib relay_sender_link_emits_response_horizontal_multi_peer -- --ignored --nocapture) >"$log" 2>&1 || { tail -80 "$log" >&2; exit 1; }
  grep -q '^test .*relay_sender_link_emits_response_horizontal_multi_peer \.\.\. ok$' "$log" || { tail -80 "$log" >&2; exit 1; }
  [[ -s $response_multi ]] || { echo 'sender emitted no response horizontal multi-peer link output' >&2; exit 1; }
  log=$work/response-link-sender-four.log
  (cd "$sender/template" && DEOS_RELAY_RESPONSE_LINK_IN="$response_witness" DEOS_RELAY_RESPONSE_LINK_FOUR_OUT="$response_four" CARGO_TARGET_DIR="${DEOS_SENDER_CARGO_TARGET_DIR:-$work/sender-target}" cargo +1.94.1 test --locked -p deos-runtime --lib relay_sender_link_emits_response_horizontal_four_peer -- --ignored --nocapture) >"$log" 2>&1 || { tail -80 "$log" >&2; exit 1; }
  grep -q '^test .*relay_sender_link_emits_response_horizontal_four_peer \.\.\. ok$' "$log" || { tail -80 "$log" >&2; exit 1; }
  [[ -s $response_four ]] || { echo 'sender emitted no response horizontal four-peer link output' >&2; exit 1; }
  log=$work/link-inclusion.log
  DEOS_RELAY_LINK_OUT="$output" cargo +1.94.1 test --locked --offline --test bounded_dmp ack_link::sender_emitted_ack_is_included -- --exact --nocapture >"$log" 2>&1 || { tail -80 "$log" >&2; exit 1; }
  grep -q '^test ack_link::sender_emitted_ack_is_included \.\.\. ok$' "$log" || { tail -80 "$log" >&2; exit 1; }
  log=$work/link-horizontal.log
  DEOS_RELAY_LINK_OUT="$output" DEOS_RELAY_LINK_HORIZONTAL_OUT="$horizontal" cargo +1.94.1 test --locked --offline --test bounded_dmp ack_link::sender_emitted_horizontal_suspend_is_delivered -- --exact --nocapture >"$log" 2>&1 || { tail -80 "$log" >&2; exit 1; }
  grep -q '^test ack_link::sender_emitted_horizontal_suspend_is_delivered \.\.\. ok$' "$log" || { tail -80 "$log" >&2; exit 1; }
  log=$work/link-resume.log
  DEOS_RELAY_LINK_OUT="$output" DEOS_RELAY_LINK_RESUME_OUT="$resume" cargo +1.94.1 test --locked --offline --test bounded_dmp ack_link::sender_emitted_horizontal_resume_is_delivered -- --exact --nocapture >"$log" 2>&1 || { tail -80 "$log" >&2; exit 1; }
  grep -q '^test ack_link::sender_emitted_horizontal_resume_is_delivered \.\.\. ok$' "$log" || { tail -80 "$log" >&2; exit 1; }
  log=$work/link-multi.log
  DEOS_RELAY_LINK_OUT="$output" DEOS_RELAY_LINK_MULTI_OUT="$multi" cargo +1.94.1 test --locked --offline --test bounded_dmp ack_link::sender_emitted_horizontal_multi_peer_is_delivered -- --exact --nocapture >"$log" 2>&1 || { tail -80 "$log" >&2; exit 1; }
  grep -q '^test ack_link::sender_emitted_horizontal_multi_peer_is_delivered \.\.\. ok$' "$log" || { tail -80 "$log" >&2; exit 1; }
  log=$work/response-link-inclusion.log
  DEOS_RELAY_RESPONSE_LINK_OUT="$response_output" cargo +1.94.1 test --locked --offline --test bounded_dmp ack_link::response_sender_emitted_ack_is_included -- --exact --nocapture >"$log" 2>&1 || { tail -80 "$log" >&2; exit 1; }
  grep -q '^test ack_link::response_sender_emitted_ack_is_included \.\.\. ok$' "$log" || { tail -80 "$log" >&2; exit 1; }
  log=$work/response-link-horizontal.log
  DEOS_RELAY_RESPONSE_LINK_OUT="$response_output" DEOS_RELAY_RESPONSE_LINK_HORIZONTAL_OUT="$response_horizontal" cargo +1.94.1 test --locked --offline --test bounded_dmp ack_link::response_sender_emitted_horizontal_suspend_is_delivered -- --exact --nocapture >"$log" 2>&1 || { tail -80 "$log" >&2; exit 1; }
  grep -q '^test ack_link::response_sender_emitted_horizontal_suspend_is_delivered \.\.\. ok$' "$log" || { tail -80 "$log" >&2; exit 1; }
  log=$work/response-link-resume.log
  DEOS_RELAY_RESPONSE_LINK_OUT="$response_output" DEOS_RELAY_RESPONSE_LINK_RESUME_OUT="$response_resume" cargo +1.94.1 test --locked --offline --test bounded_dmp ack_link::response_sender_emitted_horizontal_resume_is_delivered -- --exact --nocapture >"$log" 2>&1 || { tail -80 "$log" >&2; exit 1; }
  grep -q '^test ack_link::response_sender_emitted_horizontal_resume_is_delivered \.\.\. ok$' "$log" || { tail -80 "$log" >&2; exit 1; }
  log=$work/response-link-multi.log
  DEOS_RELAY_RESPONSE_LINK_OUT="$response_output" DEOS_RELAY_RESPONSE_LINK_MULTI_OUT="$response_multi" cargo +1.94.1 test --locked --offline --test bounded_dmp ack_link::response_sender_emitted_horizontal_multi_peer_is_delivered -- --exact --nocapture >"$log" 2>&1 || { tail -80 "$log" >&2; exit 1; }
  grep -q '^test ack_link::response_sender_emitted_horizontal_multi_peer_is_delivered \.\.\. ok$' "$log" || { tail -80 "$log" >&2; exit 1; }
  log=$work/response-link-four.log
  DEOS_RELAY_RESPONSE_LINK_OUT="$response_output" DEOS_RELAY_RESPONSE_LINK_FOUR_OUT="$response_four" cargo +1.94.1 test --locked --offline --test bounded_dmp ack_link::response_sender_emitted_horizontal_four_peer_is_delivered -- --exact --nocapture >"$log" 2>&1 || { tail -80 "$log" >&2; exit 1; }
  grep -q '^test ack_link::response_sender_emitted_horizontal_four_peer_is_delivered \.\.\. ok$' "$log" || { tail -80 "$log" >&2; exit 1; }
  cargo +1.94.1 clippy --locked --offline --all-targets -- -D warnings || exit 1
  printf '%s\n' 'PASS 2611 native sender collation to signed relay inclusion link'
  exit 0
fi

# Only the disposable observation run sees this patch. Cargo builds the SDK as
# a dependency, so cfg(test) in that crate would not observe the integration test.
trace=$here/release-trace.patch
printf '%s  %s\n' da10bf178f5dfc20916f7b4d9c9a649e12c9f2e5e94792253b0d0255bf407556 "$trace" | sha256sum --check
git apply --check --unidiff-zero --whitespace=error "$trace"
git apply --unidiff-zero --whitespace=error "$trace"
cp "$here/release_counts.rs" .
sha256sum --check <<'EOF'
bbf95903974a3c66553b3f4704f8cc1764d860e47e4aa08046de9b88011a2815  polkadot/runtime/parachains/src/hrmp.rs
e951e9dfdf366e47b0a31282f7e97b6f7b3374357bf3ba7fd470fb80a8df4e03  polkadot/runtime/parachains/src/hrmp/deposits.rs
dd0c46b776781f4d186170696f8087dd5be8497a19c7f2e1740675d3e3d01235  release_counts.rs
EOF
printf '\n#[cfg(test)]\nmod release_counts;\n' >> formation_checks.rs
run_published_suite "$work" bounded_dmp 6 '' "$control" \
  release_counts::deferred_until_ack_and_drain_then_released_once \
  release_counts::sender_offboards release_counts::recipient_offboards \
  release_counts::both_offboard release_counts::session_apply_owners_are_outside_initialize_weight
printf '%s\n' 'PASS 2611 native release observations only'
