#!/usr/bin/env bash

set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/_common.sh"

# Pin the published executable bundle independently of source/worker qualification.
POLKADOT_SDK_RELEASE="polkadot-stable2612"
LEGACY_2609=0
REPOSITORY="paritytech/polkadot-sdk"
BINARY_NAMES=(
    polkadot
    polkadot-omni-node
    polkadot-prepare-worker
    polkadot-execute-worker
    frame-omni-bencher
)
# Published Omni is not a corrected-node selection on either supported platform.
OMNI_LINUX_SHA256=fd10071732fd6209732837edfb9250ff701f487db7bfea1da42ece02049c0c7b
OMNI_MACOS_SHA256=a2b5c5050bd345759c6d398741fd62a591e24ff263a4710c7092f039c52c6136
PRIOR_OMNI_SHA256=(
    # stable2609-2, Linux and macOS
    2066854bdaf9a2cdfb4a331f9684953e4a8000a1aa96bb684e112f50fbc91c4e
    abb5b18beb1fdf148c117dcf7564336a3d80b3e83b19b9e6fe16060854ee4d41
    a30cc63c7794eec8c22d92bbb103c6757b8dcab6c6f550eb480bec0edd5716cb
    2cd1ddb414bc6bba46be19052ff8f4b95172761ff8b465d8c5a506e9c9b4f0ce
    # stable2611, Linux and macOS
    3dccb6d15953d932f130410912befaa149ae0ac82410ff6a7aa65ba4061c18f4
    5ad9ab1fe8263495b81ccb9290a1a3160d9887f64dd53dbc526865e50e8d0937
)
ASSET_SUFFIX=""
CHECKSUMS=()
CHECKSUM_COMMAND=()
CHECK_ONLY=0
SELECTED_INDICES=()
SELF_TEST=0
OMNI_NODE_PATH="${DEOS_OMNI_NODE_PATH:-}"
OMNI_NODE_SHA256="${DEOS_OMNI_NODE_SHA256:-}"
BINARY_STAGING_DIR=""
BUNDLE_ACTION="" BUNDLE_INPUT="" BUNDLE_OUTPUT=""

usage() {
    cat <<'EOF'
Usage: 01-download-binaries.sh [OPTIONS]

Downloads the pinned Polkadot SDK executable bundle required by DEOS operations.

Options:
  --export-reference-bundle NEW_PATH  Verify/copy explicit accepted operator inputs
  --check-reference-bundle PATH       Verify all bundle inputs without executing them
  --import-reference-bundle PATH --bundle-output NEW_PATH
                    Verify/stage a fresh owned operational root, no downloads/exec
  --legacy-2609-2   Select historical stock polkadot-stable2609-2 pins;
                    requires a separate explicit DEOS_BINARY_DIR outside ./bin
                    (an existing directory or a new leaf with an existing parent)
  --check           Verify the existing selection without downloading
  --only NAME       Select one pinned binary; repeat for a subset (default: all)
  --self-test       Test selection/publication/checksum contracts offline;
                    DEOS_REFERENCE_TEST_BUNDLE + DEOS_REFERENCE_TEST_ROOT optionally
                    test supplied exact bundle missing/mutation/nonregular boundaries
  -h, --help        Show this help message

Environment:
  DEOS_BINARY_DIR=<directory>  Bundle and selected-node output directory
  DEOS_OMNI_NODE_PATH=<path>   Optional source-built Omni identity selection
  DEOS_OMNI_NODE_SHA256=<sha>  Required expected digest when selecting that node
  DEOS_OMNI_NODE_BUILD_DIR=<work>  Required for the accepted Linux reference ELF;
    verifies actual source inventories, prepared proof and original build receipts
    before copying. Other selections remain identity-only, not reference-qualified.

Operator bundle (Linux x86_64 only):
  Export requires explicit DEOS_OMNI_NODE_PATH, DEOS_OMNI_NODE_BUILD_DIR,
  DEOS_REFERENCE_NODE_PATH, DEOS_REFERENCE_CLI_ROOT, DEOS_REFERENCE_GUEST_PATH,
  DEOS_REFERENCE_SPEC_PATH. All are canonical owned regular files/trees.
  NEW_PATH must be absent beneath an existing canonical owned directory.
  Layout: acceptance.json, bin/{node,polkadot-omni-node-deos}, cli/ (entire exact
  reviewed tree), guest.wasm, chain_spec.json, proofs/{prepared.json,attempts/0001/*},
  bin/notices/*, bundle-provenance.json. Import adds verified selection receipts
  and bin/zombienet. Relay/workers remain separately acquired through --only;
  no unneeded published binary bulk is included. No ELF/CLI is run by these modes.
  Hash authority is the project record, never a caller-supplied bundle manifest.
  Original accepted receipts are required; future builds need new independent
  artifact acceptance, not regenerated historical receipts or automatic approval.

Inputs:
  Network access to the pinned paritytech/polkadot-sdk release when the local
  bundle is absent or checksum-mismatched, plus a supported host platform.

Authority:
  GitHub release: paritytech/polkadot-sdk polkadot-stable2612
  DEOS runtime package line: Polkadot SDK 2612; local corrections remain separate
  Worker/node qualification is separate from download/checksum verification.
  Full and partial downloads check installed Omni SDK bindings before writing.
  Legacy reference acceptance stays bound to its original SDK and cannot be
  selected against the stock 2612 bundle.
  Supported hosts: Linux x86_64 and macOS arm64 (checksum-pinned release assets)

Outputs:
  ./bin/polkadot
  ./bin/polkadot-omni-node
  ./bin/polkadot-prepare-worker
  ./bin/polkadot-execute-worker
  ./bin/frame-omni-bencher
  ./bin/.polkadot-sdk-release only when the complete bundle is published
  ./bin/polkadot-omni-node-deos and ./bin/.deos-omni-node.json when selected

Side effects:
  Downloads only missing or checksum-mismatched assets, verifies every pinned
  SHA-256 digest before publication, and replaces only the selected files.
  Retains resumable, non-executable downloads under
  ./bin/.downloads/<release>/<asset>.<expected-sha256>.part (or DEOS_BINARY_DIR).
  An interrupted invocation can resume with the same command; cached bytes never
  qualify a binary until the complete expected checksum matches. Corrupt or
  oversized cache files fail closed and remain for diagnosis; remove only the
  reported cache file to restart that asset, since resumption cannot repair an
  already-corrupt prefix.
  Partial writes refuse incompatible unselected binaries. If a full marker is
  present, partial operations require the entire marked bundle to agree with it.
  Partial selection never writes a full marker; full --check requires one.
  A different release marker requires a separate directory or operator cleanup.
  Names: polkadot, polkadot-omni-node, polkadot-prepare-worker,
  polkadot-execute-worker, frame-omni-bencher. Corrected-node environment
  selection requires a complete bundle; it is rejected in partial mode.
  Optional node selection atomically copies an operator-supplied artifact and
  records its digest/SDK line; it rejects the known unpatched release Omni.
  Other artifact identities do not establish source correction, caller qualification
  or published-build-profile equivalence. The exact accepted Linux reference ELF
  additionally requires its original source/build proofs and installs schema-2
  bounded-role acceptance plus package-associated Unicode notices. This is not
  general CLI/ETH/BIP32, published-producer, portable-platform or release clearance.
EOF
}

parse_args() {
    local argument_count=$# index found
    while [[ $# -gt 0 ]]; do
        case "$1" in
            --export-reference-bundle|--check-reference-bundle|--import-reference-bundle)
                [[ $# -ge 2 && -n "$2" && -z "$BUNDLE_ACTION" ]] || { log_error 'Bundle action requires one path'; exit 2; }
                BUNDLE_ACTION="${1#--}" BUNDLE_INPUT="$2"; shift 2; continue ;;
            --bundle-output)
                [[ $# -ge 2 && -n "$2" && -z "$BUNDLE_OUTPUT" ]] || { log_error 'Bundle output requires one path'; exit 2; }
                BUNDLE_OUTPUT="$2"; shift 2; continue ;;
            --legacy-2609-2)
                LEGACY_2609=1
                ;;
            --check)
                CHECK_ONLY=1
                ;;
            --only)
                [[ $# -ge 2 ]] || { log_error "--only requires a pinned binary name"; exit 2; }
                found=0
                for index in "${!BINARY_NAMES[@]}"; do
                    if [[ "$2" == "${BINARY_NAMES[$index]}" ]]; then
                        case " ${SELECTED_INDICES[*]} " in
                            *" $index "*) ;;
                            *) SELECTED_INDICES+=("$index") ;;
                        esac
                        found=1
                        break
                    fi
                done
                (( found == 1 )) || { log_error "Unknown pinned binary: $2"; exit 2; }
                shift 2
                continue
                ;;
            --self-test)
                SELF_TEST=1
                ;;
            -h|--help)
                usage
                exit 0
                ;;
            *)
                log_error "Unknown argument: $1"
                usage
                exit 1
                ;;
        esac
        shift
    done
    if [[ -n "$BUNDLE_ACTION" ]]; then
        (( SELF_TEST == 0 && CHECK_ONLY == 0 && ${#SELECTED_INDICES[@]} == 0 )) || { log_error 'Bundle modes are exclusive'; exit 2; }
        if [[ "$BUNDLE_ACTION" == import-reference-bundle ]]; then
            [[ -n "$BUNDLE_OUTPUT" && "$argument_count" == 4 ]] || { log_error 'Import requires --bundle-output'; exit 2; }
        else [[ -z "$BUNDLE_OUTPUT" && "$argument_count" == 2 ]] || { log_error 'Bundle action is exclusive'; exit 2; }; fi
        return
    fi
    [[ -z "$BUNDLE_OUTPUT" ]] || { log_error '--bundle-output requires import'; exit 2; }
    if (( SELF_TEST == 1 )); then
        (( argument_count == 1 )) || { log_error "--self-test must be used alone"; exit 2; }
        return
    fi
    if (( ${#SELECTED_INDICES[@]} == 0 )); then
        SELECTED_INDICES=("${!BINARY_NAMES[@]}")
    fi
    if ! complete_selection && [[ -n "$OMNI_NODE_PATH" || -n "$OMNI_NODE_SHA256" ]]; then
        log_error "Corrected Omni selection requires the complete pinned bundle"
        exit 2
    fi
}

complete_selection() {
    (( ${#SELECTED_INDICES[@]} == ${#BINARY_NAMES[@]} ))
}

physical_bundle_path() {
    local path="${1%/}" parent leaf
    if [[ -d "$path" || -d "$1" ]]; then
        (CDPATH= cd -P -- "$1" && pwd -P)
    else
        [[ ! -e "$path" && ! -L "$path" ]] || return 1
        leaf="${path##*/}"
        [[ -n "$leaf" ]] || return 1
        parent="$(CDPATH= cd -P -- "$(dirname -- "$path")" && pwd -P)" || return 1
        printf '%s/%s\n' "${parent%/}" "$leaf"
    fi
}

select_release() {
    if (( LEGACY_2609 )); then
        local default_dir
        if [[ -z "${DEOS_BINARY_DIR:-}" ]] ||
            ! default_dir="$(physical_bundle_path "$PROJECT_ROOT/bin")" ||
            ! BIN_DIR="$(physical_bundle_path "$DEOS_BINARY_DIR")" ||
            [[ "$BIN_DIR" == "$PROJECT_ROOT/bin" || "$BIN_DIR" == "$PROJECT_ROOT/bin/"* ||
               "$BIN_DIR" == "$default_dir" || "$BIN_DIR" == "${default_dir%/}/"* ]]; then
            log_error 'Legacy selection requires explicit DEOS_BINARY_DIR outside the default bin directory'
            return 1
        fi
        POLKADOT_SDK_RELEASE=polkadot-stable2609-2
    fi
}

resolve_platform() {
    # GitHub release 487685320: binary digests cross-checked against .sha256 assets.
    case "$(uname -s):$(uname -m)" in
        Linux:x86_64)
            require_commands sha256sum
            CHECKSUM_COMMAND=(sha256sum)
            CHECKSUMS=(
                19aa4fd22b407501d0f398de40c09c345646fc5f856a8fd85d08032659e283d4
                "$OMNI_LINUX_SHA256"
                bc057e5b11059f9f4cd154fa0b667ad69dcfa19e52c1e96c41b76402fa8e5a59
                4a1b0b6bd923ce95c987922426a707754380cb8209cc1ef2d010067b102a134d
                9b12cba88124b4d8eb27cde9c7fd93c6d7f0e74754ac10969cdaf87634a50f7d
            )
            if (( LEGACY_2609 )); then
                CHECKSUMS=(
                    7c21c5831eb0c093e3b91e23857cfaecf30ba15b4d14256c13f942a43542c21b
                    "${PRIOR_OMNI_SHA256[0]}"
                    b33b8a288b386ff5d1bbd28eb6a3ee70e0ada968e93c369888ee0cf67303e771
                    16ecbd306afa6562d911a8d533e976e194c6d5e3f404321ea83ec4171f7fe5f6
                    2c78e5105272a6e23f1def5dd4003080358df15845530736a65a82415aea7c28
                )
            fi
            ;;
        Darwin:arm64)
            require_commands shasum
            CHECKSUM_COMMAND=(shasum -a 256)
            ASSET_SUFFIX="-aarch64-apple-darwin"
            CHECKSUMS=(
                4021464632936a487e116f5156fff9222a8137b91bf75de68d836ea552b3cb7e
                "$OMNI_MACOS_SHA256"
                56e72b5be4a69bcce3a6692ce132f6a862731e1ac06376394f8ec519467eaf93
                7c7564a74f0fb3820f7a3f9ba50c4756e98b0dea65b923d74667757139ba8fdd
                d741aa0a09539ada1aae5a95205939df5296707a3582ab9363a8296b9143e604
            )
            if (( LEGACY_2609 )); then
                CHECKSUMS=(
                    2d556b07a703010ee139732763f6e367865c589928a1c91bb681a0b075c88fba
                    "${PRIOR_OMNI_SHA256[1]}"
                    29dd86a180e2eea20b4faff9626bf7153b8904caa9651a9658c63041b20c6167
                    76d21993ef47e942f25a1137dd6160f767634247de677d00691686e910ccb683
                    0b37b9835a9580c555489e787f8b4449d710118464d2433396181edb4a88a416
                )
            fi
            ;;
        *)
            log_error "Unsupported host: $(uname -s) $(uname -m)"
            exit 1
            ;;
    esac
}

check_prerequisites() {
    phase_banner "Step 1: Prerequisites"
    require_commands curl mktemp chmod cmp cp cut mkdir mv rm uname jq
    resolve_platform
    if [[ -n "$OMNI_NODE_PATH" || -n "$OMNI_NODE_SHA256" ]]; then
        [[ -n "$OMNI_NODE_PATH" && "$OMNI_NODE_SHA256" =~ ^[a-f0-9]{64}$ && -x "$OMNI_NODE_PATH" ]] || {
            log_error "DEOS_OMNI_NODE_PATH and its 64-character expected SHA-256 are required together"
            exit 1
        }
        checksum_matches "$OMNI_NODE_PATH" "$OMNI_NODE_SHA256" || { log_error "Supplied Omni checksum mismatch"; exit 1; }
        if [[ "$OMNI_NODE_SHA256" == "$(jq -er .subject.sha256 "$SCRIPT_DIR/inputs/canonical-linux-reference.json")" ]]; then
            local reference_release
            reference_release="$(jq -er .source.tag "$SCRIPT_DIR/inputs/canonical-linux-reference.json")" || return 1
            if [[ "$reference_release" != "$POLKADOT_SDK_RELEASE" ]]; then
                log_error "Accepted reference Omni is bound to $reference_release, not $POLKADOT_SDK_RELEASE"
                exit 1
            fi
            require_commands node
            verify_guarded_node_environment || return 1
            [[ -n "${DEOS_OMNI_NODE_BUILD_DIR:-}" ]] || { log_error 'Reference selection requires DEOS_OMNI_NODE_BUILD_DIR'; exit 1; }
            node "$SCRIPT_DIR/build-corrected-node.mjs" reference-artifact "$DEOS_OMNI_NODE_BUILD_DIR" "$OMNI_NODE_PATH"
        fi
        if is_unqualified_omni_checksum "$OMNI_NODE_SHA256"; then
            log_error "Published Omni artifacts are not qualified DEOS selections; select an independently qualified source build"
            exit 1
        fi
    fi
    log_success "Pinned binary prerequisites checked"
}

# Keep known prior-release Omni artifacts excluded when the current pin advances.
is_unqualified_omni_checksum() {
    local checksum
    for checksum in "${CHECKSUMS[1]}" "$OMNI_LINUX_SHA256" "$OMNI_MACOS_SHA256" "${PRIOR_OMNI_SHA256[@]}"; do
        [[ "$1" != "$checksum" ]] || return 0
    done
    return 1
}

checksum_matches() {
    local path="$1"
    local expected="$2"
    [[ -f "$path" ]] && [[ "$("${CHECKSUM_COMMAND[@]}" "$path" | cut -d ' ' -f 1)" == "$expected" ]]
}

cleanup_binary_staging() {
    [[ -z "$BINARY_STAGING_DIR" ]] || rm -rf -- "$BINARY_STAGING_DIR"
}

check_bundle_root() {
    local operation="$1" marker="$BIN_DIR/.polkadot-sdk-release" index path
    # An imported selection predates the full marker. Check both bindings before any write.
    if [[ "$operation" == write ]]; then
        local field
        for field in sdk_release source.tag; do
            path="$BIN_DIR/.deos-omni-node.json"
            if [[ "$field" == source.tag ]]; then path="$BIN_DIR/.deos-omni-node-acceptance.json"; fi
            [[ -e "$path" || -L "$path" ]] || continue
            if [[ ! -f "$path" || -L "$path" ]] ||
                ! jq -es --arg release "$POLKADOT_SDK_RELEASE" "length == 1 and .[0].$field == \$release" "$path" >/dev/null; then
                log_error "SDK binding in $path is inconsistent with $POLKADOT_SDK_RELEASE; use a separate directory"
                return 1
            fi
        done
    fi
    if [[ -e "$marker" || -L "$marker" ]]; then
        if [[ ! -f "$marker" || -L "$marker" ]] ||
            ! cmp -s "$marker" <(printf '%s\n' "$POLKADOT_SDK_RELEASE"); then
            log_error "Pinned bundle marker is inconsistent with $POLKADOT_SDK_RELEASE; use a separate directory"
            return 1
        fi
        if ! complete_selection; then
            for index in "${!BINARY_NAMES[@]}"; do
                path="$BIN_DIR/${BINARY_NAMES[$index]}"
                if [[ ! -x "$path" ]] || ! checksum_matches "$path" "${CHECKSUMS[$index]}"; then
                    log_error "Full bundle marker disagrees with $path; require a complete bundle"
                    return 1
                fi
            done
        fi
    elif [[ "$operation" == verify ]] && complete_selection; then
        log_error 'Pinned bundle release marker is missing'
        return 1
    elif [[ "$operation" == write ]] && ! complete_selection; then
        for index in "${!BINARY_NAMES[@]}"; do
            [[ " ${SELECTED_INDICES[*]} " != *" $index "* ]] || continue
            path="$BIN_DIR/${BINARY_NAMES[$index]}"
            if [[ -e "$path" || -L "$path" ]] && ! checksum_matches "$path" "${CHECKSUMS[$index]}"; then
                log_error "Partial write would leave incompatible binary $path; use a clean directory or a complete selection"
                return 1
            fi
        done
    fi
}

download_bundle() {
    check_bundle_root write || return 1
    phase_banner "Step 2: Download and verify bundle"
    local staging_dir
    staging_dir="$(mktemp -d "${TMPDIR:-/tmp}/deos-polkadot-binaries.XXXXXX")"
    BINARY_STAGING_DIR="$staging_dir"
    trap cleanup_binary_staging EXIT

    local index name asset destination expected cached
    local cache_dir="$BIN_DIR/.downloads/$POLKADOT_SDK_RELEASE"
    local base_url="https://github.com/$REPOSITORY/releases/download/$POLKADOT_SDK_RELEASE"
    mkdir -p "$cache_dir"
    for index in "${SELECTED_INDICES[@]}"; do
        name="${BINARY_NAMES[$index]}"
        asset="$name$ASSET_SUFFIX"
        destination="$staging_dir/$name"
        expected="${CHECKSUMS[$index]}"
        if checksum_matches "$BIN_DIR/$name" "$expected"; then
            log_info "Reusing verified $name"
            cp "$BIN_DIR/$name" "$destination"
        else
            cached="$cache_dir/$asset.$expected.part"
            if ! checksum_matches "$cached" "$expected"; then
                log_info "Downloading/resuming $asset from $POLKADOT_SDK_RELEASE"
                curl --fail --location --silent --show-error --retry 3 --retry-all-errors \
                    --continue-at - --output "$cached" "$base_url/$asset"
            fi
            if ! checksum_matches "$cached" "$expected"; then
                log_error "SHA-256 mismatch for cached $asset; retained untrusted bytes: $cached"
                exit 1
            fi
            cp "$cached" "$destination"
        fi
        if ! checksum_matches "$destination" "$expected"; then
            log_error "SHA-256 mismatch for $asset"
            exit 1
        fi
        chmod 0755 "$destination"
    done

    mkdir -p "$BIN_DIR"
    for index in "${SELECTED_INDICES[@]}"; do
        name="${BINARY_NAMES[$index]}"
        mv "$staging_dir/$name" "$BIN_DIR/$name"
    done
    if complete_selection; then
        printf '%s\n' "$POLKADOT_SDK_RELEASE" >"$BIN_DIR/.polkadot-sdk-release"
    fi
    trap - EXIT
    rm -rf -- "$staging_dir"
    BINARY_STAGING_DIR=""
    log_success "Pinned selection published to $BIN_DIR (${#SELECTED_INDICES[@]} binaries)"
}

install_omni_selection() {
    [[ -n "$OMNI_NODE_PATH" ]] || return 0
    phase_banner "Step 3: Select Omni artifact identity and applicable role"
    BINARY_STAGING_DIR="$(mktemp -d "$BIN_DIR/.omni-selection.XXXXXX")"
    trap cleanup_binary_staging EXIT
    cp -- "$OMNI_NODE_PATH" "$BINARY_STAGING_DIR/polkadot-omni-node-deos"
    checksum_matches "$BINARY_STAGING_DIR/polkadot-omni-node-deos" "$OMNI_NODE_SHA256" || { log_error "Selected Omni copy checksum mismatch"; exit 1; }
    chmod 0755 "$BINARY_STAGING_DIR/polkadot-omni-node-deos"
    jq -n --arg release "$POLKADOT_SDK_RELEASE" --arg selected "$OMNI_NODE_SHA256" --arg upstream "${CHECKSUMS[1]}" \
        '{schema_version: 1, sdk_release: $release, selected_sha256: $selected, upstream_omni_sha256: $upstream}' \
        >"$BINARY_STAGING_DIR/.deos-omni-node.json"
    if [[ "$OMNI_NODE_SHA256" == "$(jq -er .subject.sha256 "$SCRIPT_DIR/inputs/canonical-linux-reference.json")" ]]; then
        verify_guarded_node_environment || return 1
        node "$SCRIPT_DIR/build-corrected-node.mjs" reference-artifact "$DEOS_OMNI_NODE_BUILD_DIR" "$BINARY_STAGING_DIR/polkadot-omni-node-deos"
        verify_reference_notices "$PROJECT_ROOT/notices" || exit 1
        mkdir -p "$BIN_DIR/notices"
        local notice
        while IFS= read -r notice; do cp "$PROJECT_ROOT/notices/$notice" "$BIN_DIR/notices/$notice"; done < <(jq -er '.notices | unique_by(.file)[].file' "$SCRIPT_DIR/inputs/canonical-linux-reference.json")
        verify_reference_notices "$BIN_DIR/notices" || exit 1
        cp "$SCRIPT_DIR/inputs/canonical-linux-reference.json" "$BINARY_STAGING_DIR/.deos-omni-node-acceptance.json"
        jq --arg acceptance "$(deos_sha256_file "$BINARY_STAGING_DIR/.deos-omni-node-acceptance.json")" \
            '.schema_version = 2 | .role = "canonical-local-linux-reference" | .acceptance_sha256 = $acceptance' \
            "$BINARY_STAGING_DIR/.deos-omni-node.json" >"$BINARY_STAGING_DIR/reference-receipt.json"
        mv "$BINARY_STAGING_DIR/reference-receipt.json" "$BINARY_STAGING_DIR/.deos-omni-node.json"
        mv "$BINARY_STAGING_DIR/.deos-omni-node-acceptance.json" "$BIN_DIR/.deos-omni-node-acceptance.json"
    fi
    mv "$BINARY_STAGING_DIR/polkadot-omni-node-deos" "$BIN_DIR/polkadot-omni-node-deos"
    mv "$BINARY_STAGING_DIR/.deos-omni-node.json" "$BIN_DIR/.deos-omni-node.json"
    cleanup_binary_staging
    BINARY_STAGING_DIR=""
    trap - EXIT
}

verify_bundle() {
    phase_banner "Step 3: Verify executables"
    check_bundle_root verify || return 1
    local index name
    for index in "${SELECTED_INDICES[@]}"; do
        name="${BINARY_NAMES[$index]}"
        checksum_matches "$BIN_DIR/$name" "${CHECKSUMS[$index]}" || {
            log_error "Published checksum mismatch for $name"
            exit 1
        }
        [[ -x "$BIN_DIR/$name" ]] || { log_error "$name is not executable"; exit 1; }
    done
    for index in "${SELECTED_INDICES[@]}"; do
        name="${BINARY_NAMES[$index]}"
        case "$name" in
            polkadot|polkadot-omni-node|frame-omni-bencher) "$BIN_DIR/$name" --version ;;
        esac
    done
    if ! complete_selection; then
        log_success "Verified selected binaries only; complete bundle and corrected Omni not qualified"
        return
    fi
    if [[ -e "$BIN_DIR/polkadot-omni-node-deos" || -e "$BIN_DIR/.deos-omni-node.json" ]]; then
        verify_deos_omni_node
        "$BIN_DIR/polkadot-omni-node-deos" --version
    else
        log_info "No qualified Omni selected. Network launch through script 05 requires a separate source-built artifact."
    fi
    log_success "Pinned Polkadot SDK executable bundle verified"
}

self_test() (
    local fixture name index bad_asset="" interrupted_asset=""
    fixture="$(mktemp -d "${TMPDIR:-/tmp}/deos-binary-self-test.XXXXXX")"
    trap 'rm -rf -- "$fixture"' EXIT
    BIN_DIR="$fixture/published"
    CHECKSUM_COMMAND=(sha256sum)
    CHECKSUMS=()
    OMNI_NODE_PATH=""
    OMNI_NODE_SHA256=""
    mkdir -p "$fixture/source"
    for name in "${BINARY_NAMES[@]}"; do
        printf '#!/usr/bin/env bash\nprintf "fixture %s\\n"\n' "$name" >"$fixture/source/$name"
        CHECKSUMS+=("$(sha256sum "$fixture/source/$name" | cut -d ' ' -f 1)")
    done
    local checksum
    for checksum in "${CHECKSUMS[1]}" "$OMNI_LINUX_SHA256" "$OMNI_MACOS_SHA256" "${PRIOR_OMNI_SHA256[@]}"; do
        if ! is_unqualified_omni_checksum "$checksum"; then
            log_error "Published Omni checksum escaped corrected-node refusal"
            exit 1
        fi
    done
    if is_unqualified_omni_checksum "${CHECKSUMS[0]}"; then
        log_error "Omni refusal incorrectly classified a distinct artifact"
        exit 1
    fi
    curl() {
        local destination="" asset="" resume=0
        while [[ $# -gt 0 ]]; do
            if [[ "$1" == "--continue-at" ]]; then
                [[ "$2" == "-" ]]
                resume=1
                shift 2
            elif [[ "$1" == "--output" ]]; then
                destination="$2"
                shift 2
            else
                asset="${1##*/}"
                shift
            fi
        done
        [[ "$resume" == "1" ]]
        printf '%s\n' "$asset" >>"$fixture/calls"
        if [[ "$asset" == "$interrupted_asset" ]]; then
            printf '#!/usr' >"$destination"
            return 18
        fi
        local offset=0 size
        [[ ! -f "$destination" ]] || offset="$(wc -c <"$destination")"
        size="$(wc -c <"$fixture/source/$asset")"
        (( offset <= size )) || return 33
        tail -c "+$((offset + 1))" "$fixture/source/$asset" >>"$destination"
        [[ "$asset" != "$bad_asset" ]] || printf 'corrupt\n' >>"$destination"
    }
    select_args() {
        SELECTED_INDICES=()
        CHECK_ONLY=0
        SELF_TEST=0
        LEGACY_2609=0
        parse_args "$@"
    }
    expect_refusal() {
        if (select_args "$@") >/dev/null 2>&1; then
            log_error "Expected argument refusal: $*"
            exit 1
        fi
    }
    select_args
    complete_selection
    expect_refusal --only
    expect_refusal --only unknown
    expect_refusal --only ""
    expect_refusal --only '../frame-omni-bencher'
    expect_refusal --self-test --check
    expect_refusal --self-test --legacy-2609-2
    expect_refusal --check-reference-bundle "$fixture" --legacy-2609-2
    # Import binds the SDK before any stock binaries or full marker exist.
    (
        BIN_DIR="$fixture/imported"
        mkdir "$BIN_DIR"
        local receipt="$BIN_DIR/.deos-omni-node.json" acceptance="$BIN_DIR/.deos-omni-node-acceptance.json"
        printf '{"sdk_release":"polkadot-stable2609-2"}\n' >"$receipt"
        cp "$SCRIPT_DIR/inputs/canonical-linux-reference.json" "$acceptance"
        local mode
        for mode in full partial; do
            if [[ "$mode" == partial ]]; then select_args --only polkadot-prepare-worker --only polkadot-execute-worker; fi
            if (download_bundle) >/dev/null 2>&1; then
                log_error "Imported legacy root accepted a $mode current download"
                exit 1
            fi
            [[ ! -e "$fixture/calls" && ! -e "$BIN_DIR/.downloads" && ! -e "$BIN_DIR/.polkadot-sdk-release" ]]
            (POLKADOT_SDK_RELEASE=polkadot-stable2609-2; check_bundle_root write)
        done
        printf '{"sdk_release":"polkadot-stable2612"}\n' >"$receipt"
        if check_bundle_root write >/dev/null 2>&1; then exit 1; fi
        rm "$acceptance"
        check_bundle_root write
        printf 'invalid\n' >"$receipt"
        if check_bundle_root write >/dev/null 2>&1; then exit 1; fi
    )
    # Model the default directory inside the fixture, never touch the real bin.
    (
        PROJECT_ROOT="$fixture/project"
        mkdir -p "$PROJECT_ROOT/bin"
        ln -s "$PROJECT_ROOT/bin" "$fixture/default-alias"
        select_args --legacy-2609-2 --check
        for DEOS_BINARY_DIR in '' "$PROJECT_ROOT/bin" "$PROJECT_ROOT/bin/../bin" \
            "$fixture/default-alias/" "$fixture/default-alias/new"; do
            if select_release >/dev/null 2>&1; then
                log_error "Legacy selector accepted an absent or aliased default directory: $DEOS_BINARY_DIR"
                exit 1
            fi
        done
        DEOS_BINARY_DIR="$fixture/legacy"
        select_release
        [[ "$POLKADOT_SDK_RELEASE" == polkadot-stable2609-2 && "$BIN_DIR" == "$fixture/legacy" && ! -e "$BIN_DIR" ]]
    )
    [[ "$POLKADOT_SDK_RELEASE" == polkadot-stable2612 ]]
    if (OMNI_NODE_PATH="fixture"; select_args --only frame-omni-bencher) >/dev/null 2>&1; then
        log_error "Partial selection accepted corrected-node environment"
        exit 1
    fi
    select_args --only frame-omni-bencher --only frame-omni-bencher --check
    [[ "${SELECTED_INDICES[*]}" == "4" && "$CHECK_ONLY" == "1" ]]
    (download_bundle)
    [[ "$(<"$fixture/calls")" == "frame-omni-bencher" && ! -e "$BIN_DIR/.polkadot-sdk-release" ]]
    [[ ! -e "$BIN_DIR/polkadot" && ! -e "$BIN_DIR/polkadot-prepare-worker" ]]
    verify_bundle
    if (select_args --check; verify_bundle) >/dev/null 2>&1; then
        log_error "Partial publication qualified a full bundle"
        exit 1
    fi
    select_args --only frame-omni-bencher --only polkadot-prepare-worker
    # An unmarked foreign binary outside the selection must block all writes.
    printf 'foreign bundle\n' >"$BIN_DIR/polkadot"
    if (download_bundle) >/dev/null 2>&1; then
        log_error 'Partial write accepted an incompatible unselected binary'
        exit 1
    fi
    [[ "$(<"$fixture/calls")" == frame-omni-bencher && "$(<"$BIN_DIR/polkadot")" == 'foreign bundle' ]]
    rm -- "$BIN_DIR/polkadot"
    bad_asset="polkadot-prepare-worker"
    if (download_bundle) >/dev/null 2>&1; then
        log_error "Checksum corruption was accepted"
        exit 1
    fi
    cmp "$fixture/source/frame-omni-bencher" "$BIN_DIR/frame-omni-bencher"
    [[ ! -e "$BIN_DIR/polkadot-prepare-worker" && ! -e "$BIN_DIR/.polkadot-sdk-release" ]]
    bad_asset=""
    if (download_bundle) >/dev/null 2>&1; then
        log_error "An oversized corrupt cache recovered without explicit removal"
        exit 1
    fi
    [[ ! -e "$BIN_DIR/polkadot-prepare-worker" ]]
    rm -- "$BIN_DIR/.downloads/$POLKADOT_SDK_RELEASE/polkadot-prepare-worker.${CHECKSUMS[2]}.part"
    select_args --only polkadot-prepare-worker --only polkadot-execute-worker
    (download_bundle)
    select_args --check --only polkadot-prepare-worker --only polkadot-execute-worker
    verify_bundle
    [[ ! -e "$BIN_DIR/.polkadot-sdk-release" && ! -e "$BIN_DIR/polkadot" ]]
    select_args --only polkadot
    interrupted_asset="polkadot"
    if (download_bundle) >/dev/null 2>&1; then
        log_error "Interrupted download was accepted"
        exit 1
    fi
    local partial="$BIN_DIR/.downloads/$POLKADOT_SDK_RELEASE/polkadot.${CHECKSUMS[0]}.part"
    [[ "$(<"$partial")" == '#!/usr' && ! -x "$partial" ]]
    [[ ! -e "$BIN_DIR/polkadot" && ! -e "$BIN_DIR/.polkadot-sdk-release" ]]
    interrupted_asset=""
    (download_bundle)
    cmp "$fixture/source/polkadot" "$BIN_DIR/polkadot"
    [[ ! -e "$BIN_DIR/.polkadot-sdk-release" ]]
    select_args --only polkadot-omni-node
    local corrupt_prefix="$BIN_DIR/.downloads/$POLKADOT_SDK_RELEASE/polkadot-omni-node.${CHECKSUMS[1]}.part"
    printf '#!/bad' >"$corrupt_prefix"
    if (download_bundle) >/dev/null 2>&1; then
        log_error "A corrupt prefix was overwritten or accepted during continuation"
        exit 1
    fi
    [[ ! -e "$BIN_DIR/polkadot-omni-node" && ! -e "$BIN_DIR/.polkadot-sdk-release" ]]
    rm -- "$corrupt_prefix"
    select_args --only frame-omni-bencher --only polkadot-execute-worker \
        --only polkadot-prepare-worker --only polkadot-omni-node --only polkadot
    complete_selection
    select_args
    (download_bundle)
    verify_bundle
    for index in "${!BINARY_NAMES[@]}"; do
        checksum_matches "$BIN_DIR/${BINARY_NAMES[$index]}" "${CHECKSUMS[$index]}"
    done
    [[ "$(<"$BIN_DIR/.polkadot-sdk-release")" == "$POLKADOT_SDK_RELEASE" ]]
    printf 'polkadot-stable2609-2\n' >"$BIN_DIR/.polkadot-sdk-release"
    (
        select_args --only polkadot
        if check_bundle_root write >/dev/null 2>&1 || verify_bundle >/dev/null 2>&1; then
            log_error 'Partial operation accepted a foreign full marker'
            exit 1
        fi
    )
    if (verify_bundle) >/dev/null 2>&1; then
        log_error "A stale release marker qualified the current bundle"
        exit 1
    fi
    printf '%s\n' "$POLKADOT_SDK_RELEASE" >"$BIN_DIR/.polkadot-sdk-release"
    printf 'corrupt\n' >>"$BIN_DIR/frame-omni-bencher"
    (
        select_args --only polkadot
        if check_bundle_root write >/dev/null 2>&1 || verify_bundle >/dev/null 2>&1; then
            log_error 'Partial operation accepted a full marker over inconsistent unselected bytes'
            exit 1
        fi
        rm -- "$BIN_DIR/.polkadot-sdk-release"
        select_args --check --only frame-omni-bencher
        if (verify_bundle) >/dev/null 2>&1; then
            log_error 'Partial verification accepted corrupted published bytes in an unmarked directory'
            exit 1
        fi
    )
    mkdir "$fixture/notices"
    local notice
    while IFS= read -r notice; do cp "$PROJECT_ROOT/notices/$notice" "$fixture/notices/$notice"; done < <(jq -er '.notices | unique_by(.file)[].file' "$SCRIPT_DIR/inputs/canonical-linux-reference.json")
    verify_reference_notices "$fixture/notices"
    for notice in "$fixture"/notices/*; do
        cp "$notice" "$fixture/notice-original"
        printf 'mutated\n' >>"$notice"
        if verify_reference_notices "$fixture/notices" >/dev/null 2>&1; then log_error 'Mutated notice accepted'; exit 1; fi
        rm "$notice"
        if verify_reference_notices "$fixture/notices" >/dev/null 2>&1; then log_error 'Missing notice accepted'; exit 1; fi
        cp "$fixture/notice-original" "$notice"
    done
    if [[ -n "${DEOS_REFERENCE_TEST_BUNDLE:-}" ]]; then
        verify_guarded_node_environment || return 1
        node "$SCRIPT_DIR/build-corrected-node.mjs" reference-bundle-self-test "$DEOS_REFERENCE_TEST_BUNDLE" "${DEOS_REFERENCE_TEST_ROOT:?Existing owned evidence root required}"
    fi
    log_success "Pinned binary selection/publication/checksum and Unicode notice self-test passed (offline fixtures only)"
)

main() {
    parse_args "$@"
    if (( SELF_TEST == 1 )); then
        self_test
        return
    fi
    if [[ -n "$BUNDLE_ACTION" ]]; then
        require_commands node sha256sum realpath
        verify_guarded_node_environment || return 1
        node "$SCRIPT_DIR/build-corrected-node.mjs" "$BUNDLE_ACTION" "$BUNDLE_INPUT" "$BUNDLE_OUTPUT"
        return
    fi
    select_release || return 1
    phase_banner "DEOS executable bundle download"
    check_prerequisites
    if [[ "$CHECK_ONLY" == "0" ]]; then
        download_bundle
        install_omni_selection
    fi
    verify_bundle
}

if [[ "${BASH_SOURCE[0]}" == "${0}" ]]; then
    main "$@"
fi
