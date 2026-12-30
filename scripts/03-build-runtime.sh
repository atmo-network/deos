#!/usr/bin/env bash

set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/_common.sh"

CANONICAL_BUILD_ROOT="/tmp/deos-runtime-production-source"
BUILD_PROJECT_ROOT=""
BUILD_TEMPLATE_DIR=""
BUILD_STAGE_OWNED=0
OUTPUT_WASM_PATH="$TEMPLATE_DIR/target/release/wbuild/deos-runtime/deos_runtime.compact.compressed.wasm"
CANONICAL_OUTPUT_WASM_PATH="$OUTPUT_WASM_PATH"
OUTPUT_EXCLUSIVE=0
SELF_TEST=0

usage() {
    cat <<'EOF'
Usage: 03-build-runtime.sh [OPTIONS]

Builds the current DEOS reference runtime (`deos-runtime`) Wasm artifact with substrate-wasm-builder's production profile.

Options:
  --output FILE    Write a new artifact instead of replacing canonical output
  --self-test      Check staging and output contracts offline without Rust or a build
  -h, --help       Show this help message

Inputs:
  Locked template Cargo workspace and repository-pinned Rust toolchain.

Outputs:
  Default: target/release/wbuild/deos-runtime/deos_runtime.compact.compressed.wasm.
  --output selects a new file in an existing directory, relative to the caller.
  Existing files, directories and symlinks are refused, including publication races.
  The canonical destination and the host's generated SDK project directory
  are excluded from --output, even when the requested file is absent.

Side effects:
  Installs the pinned Wasm target when absent, builds in a fixed temporary
  source root, and atomically replaces canonical output after success by default.
  --output publishes exclusively without changing canonical output or identity pins.
  --self-test only creates/removes its own temporary fixtures; no build/install.

Notes:
  The production Wasm profile fixes fat LTO and one codegen unit. One physical
  build root stabilizes Cargo crate identity; canonical virtual source,
  Cargo-home, and Rustup-home prefixes remove machine paths from Wasm bytes.
  A concurrent or stale canonical build root fails closed rather than sharing
  mutable build state. CARGO_TARGET_DIR is honored for Cargo output discovery;
  relative values are resolved from the staged template working directory.
  Staged files get fresh modification times so older archives trigger local
  recompilation. Cargo builds for the compiler host in a target-specific
  directory separate from the canonical output. The SDK builds the Wasm
  guest. Ambient target, skip, extra argument and copy settings are cleared.
  The script owns WASM_BUILD_WORKSPACE_HINT and FORCE_WASM_BUILD to bind the
  staged lock even with an external target cache; inherited values are refused.
EOF
}

parse_args() {
    while [[ $# -gt 0 ]]; do
        case "$1" in
            --output)
                [[ $# -ge 2 && -n "$2" && "$2" != --* && "$OUTPUT_EXCLUSIVE" == 0 ]] || {
                    log_error "--output requires one new path and cannot be repeated"
                    exit 1
                }
                OUTPUT_WASM_PATH="$2"
                OUTPUT_EXCLUSIVE=1
                shift
                ;;
            --self-test)
                [[ "$SELF_TEST" == 0 ]] || { log_error "Duplicate --self-test"; exit 1; }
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
    if (( SELF_TEST == 1 && OUTPUT_EXCLUSIVE == 1 )); then
        log_error "--self-test must be used alone"
        exit 1
    fi
}

resolve_output() {
    if (( OUTPUT_EXCLUSIVE == 1 )); then
        local parent canonical_parent canonical
        parent="$(dirname -- "$OUTPUT_WASM_PATH")"
        require_directory "$parent" "New Wasm output parent"
        OUTPUT_WASM_PATH="$(cd -- "$parent" && pwd -P)/$(basename -- "$OUTPUT_WASM_PATH")"
        canonical_parent="$(dirname -- "$CANONICAL_OUTPUT_WASM_PATH")"
        if [[ -d "$canonical_parent" ]]; then
            canonical="$(cd -- "$canonical_parent" && pwd -P)/$(basename -- "$CANONICAL_OUTPUT_WASM_PATH")"
            [[ "$OUTPUT_WASM_PATH" != "$canonical" ]] || {
                log_error "--output cannot select the canonical Wasm destination"
                return 1
            }
        fi
        [[ ! -e "$OUTPUT_WASM_PATH" && ! -L "$OUTPUT_WASM_PATH" ]] || {
            log_error "New Wasm output already exists: $OUTPUT_WASM_PATH"
            return 1
        }
    fi
}

check_owned_wasm_controls() {
    if [[ -v WASM_BUILD_WORKSPACE_HINT || -v FORCE_WASM_BUILD ]]; then
        log_error "WASM_BUILD_WORKSPACE_HINT and FORCE_WASM_BUILD are owned by this build entrypoint"
        return 1
    fi
}

check_prerequisites() {
    phase_banner "Step 1: Prerequisites"
    check_owned_wasm_controls
    require_directory "$TEMPLATE_DIR" "Template directory"
    hydrate_local_tool_paths
    require_commands rustc cargo rustup du cut sha256sum tar mkdir rm cp mv link dirname basename mktemp
    resolve_output
    log_success "Runtime build prerequisites checked"
}

cleanup_build_stage() {
    if (( BUILD_STAGE_OWNED == 1 )); then
        rm -rf "$CANONICAL_BUILD_ROOT"
        BUILD_STAGE_OWNED=0
    fi
}

stage_runtime_source() {
    phase_banner "Step 2: Stage deterministic source"
    if ! mkdir "$CANONICAL_BUILD_ROOT"; then
        log_error "Canonical runtime build root is already present: $CANONICAL_BUILD_ROOT"
        echo "  Refusing to share or remove a build root not created by this process."
        exit 1
    fi
    BUILD_STAGE_OWNED=1
    trap cleanup_build_stage EXIT
    trap 'exit 129' HUP
    trap 'exit 130' INT
    trap 'exit 143' TERM

    # Vendor and tool packages can own independent Cargo targets. Exclude them
    # at every depth so a developer build never becomes a staging input.
    # Extract with -m. Archive mtimes may predate a different revision built
    # at this same path, leaving Cargo's local dependency checks falsely fresh.
    if ! (cd "$PROJECT_ROOT" && tar --exclude='*/target' --exclude='template/chain_spec.json' -cf - template) \
        | (cd "$CANONICAL_BUILD_ROOT" && tar -xmf -); then
        log_error "Unable to stage the template workspace at the canonical build root"
        exit 1
    fi
    BUILD_PROJECT_ROOT="$CANONICAL_BUILD_ROOT"
    BUILD_TEMPLATE_DIR="$CANONICAL_BUILD_ROOT/template"
    require_directory "$BUILD_TEMPLATE_DIR" "Staged template directory"
    log_success "Runtime source staged at the canonical physical build root"
}

setup_wasm_target() {
    phase_banner "Step 3: Configure Wasm target"
    log_info "Checking Wasm target..."
    if ! (cd "$BUILD_TEMPLATE_DIR" && rustup target list --installed) | grep -qx "wasm32-unknown-unknown"; then
        log_info "Installing wasm32-unknown-unknown target for the repository-pinned toolchain..."
        (cd "$BUILD_TEMPLATE_DIR" && rustup target add wasm32-unknown-unknown)
        log_success "Wasm target installed"
    else
        log_success "Wasm target already installed for the repository-pinned toolchain"
    fi
}

configure_reproducible_wasm_paths() {
    local cargo_home rustup_home path
    cargo_home="${CARGO_HOME:-$HOME/.cargo}"
    rustup_home="${RUSTUP_HOME:-$HOME/.rustup}"
    for path in "$BUILD_PROJECT_ROOT" "$cargo_home" "$rustup_home"; do
        [[ "$path" == /* ]] || { log_error "Reproducible Wasm path roots must be absolute: $path"; exit 1; }
        [[ ! "$path" =~ [[:space:]] ]] || { log_error "Reproducible Wasm path roots must not contain whitespace: $path"; exit 1; }
    done
    export WASM_BUILD_TYPE=production
    export WASM_BUILD_WORKSPACE_HINT="$BUILD_TEMPLATE_DIR"
    # The SDK watches FORCE_WASM_BUILD, not the hint; keep their workspace identities paired.
    export FORCE_WASM_BUILD="$WASM_BUILD_WORKSPACE_HINT"
    export WASM_BUILD_RUSTFLAGS="--remap-path-prefix=$BUILD_PROJECT_ROOT=/deos/source --remap-path-prefix=$cargo_home=/deos/cargo --remap-path-prefix=$rustup_home=/deos/rustup"
    export CARGO_INCREMENTAL=0
    log_success "Runtime Wasm uses the production profile and canonical build identity"
}

build_runtime() {
    phase_banner "Step 4: Build runtime"
    local built_wasm target_dir host build_dir
    target_dir="${CARGO_TARGET_DIR:-$BUILD_TEMPLATE_DIR/target}"
    [[ "$target_dir" == /* ]] || target_dir="$BUILD_TEMPLATE_DIR/$target_dir"
    host="$(cd "$BUILD_TEMPLATE_DIR" && rustc --print host-tuple)"
    [[ "$host" =~ ^[A-Za-z0-9_]+(-[A-Za-z0-9_]+)+$ ]] || {
        log_error "Cannot determine the runtime compiler host"
        return 1
    }
    built_wasm="$target_dir/$host/release/wbuild/deos-runtime/deos_runtime.compact.compressed.wasm"
    if (( OUTPUT_EXCLUSIVE == 1 )) && [[ -d "${built_wasm%/*}" ]]; then
        # Cargo can create the raw and compact siblings before publication.
        local generated_root
        generated_root="$(cd "${built_wasm%/*}" && pwd -P)" || return 1
        if [[ "$OUTPUT_WASM_PATH" == "$generated_root/"* ]]; then
            log_error "--output cannot select a path in the generated SDK project"
            return 1
        fi
    fi
    log_info "Building parachain runtime (this may take several minutes)..."

    # All three skip switches work by presence, including empty values.
    unset SKIP_WASM_BUILD SKIP_DEOS_RUNTIME_WASM_BUILD DOCS_RS
    unset CARGO_BUILD_TARGET CARGO_BUILD_BUILD_DIR CARGO_BUILD_TARGET_DIR
    unset WASM_TARGET_DIRECTORY WASM_BUILD_CARGO_ARGS
    export SUBSTRATE_RUNTIME_TARGET=wasm
    # The SDK derives wbuild from OUT_DIR. Bind Cargo's intermediate directory
    # for the outer build only, leaving the SDK's nested Cargo target independent.
    build_dir="${target_dir//\\/\\\\}"
    build_dir="${build_dir//\"/\\\"}"
    (
        cd "$BUILD_TEMPLATE_DIR" || exit 1
        run_command_step "Build parachain runtime" "" \
            cargo build --release -p deos-runtime --locked --target "$host" \
            --target-dir "$target_dir" --config "build.build-dir=\"$build_dir\"" "$@"
    ) || return $?
    [[ -f "$built_wasm" && -s "$built_wasm" ]] || { log_error "Built runtime Wasm is unavailable or empty: $built_wasm"; return 1; }

    publish_runtime_wasm "$built_wasm" || return 1
    log_success "Runtime Wasm atomically written to $OUTPUT_WASM_PATH"
}

publish_runtime_wasm() {
    local built_wasm="$1" output_dir temporary_output
    if [[ -d "$OUTPUT_WASM_PATH" ]]; then
        log_error "Wasm destination is a directory: $OUTPUT_WASM_PATH"
        return 1
    fi
    output_dir="$(dirname "$OUTPUT_WASM_PATH")"
    mkdir -p "$output_dir" || return 1
    temporary_output="$(mktemp "$output_dir/.deos_runtime.compact.compressed.wasm.XXXXXX")" || return 1
    if ! cp "$built_wasm" "$temporary_output"; then
        rm -f "$temporary_output"
        log_error "Unable to stage the successful runtime Wasm for publication"
        return 1
    fi
    if (( OUTPUT_EXCLUSIVE == 1 )); then
        # POSIX link targets the exact pathname: no overwrite or directory-following fallback.
        if ! link "$temporary_output" "$OUTPUT_WASM_PATH"; then
            rm -f "$temporary_output"
            log_error "Exclusive Wasm publication refused: $OUTPUT_WASM_PATH"
            return 1
        fi
        rm -f "$temporary_output"
        return
    fi
    mv "$temporary_output" "$OUTPUT_WASM_PATH"
}

verify_build() {
    phase_banner "Step 5: Verify output"
    local wasm_path="$OUTPUT_WASM_PATH"

    if [[ -f "$wasm_path" ]]; then
        local wasm_size
        local wasm_sha256
        wasm_size=$(du -h "$wasm_path" | cut -f1)
        wasm_sha256=$(sha256sum "$wasm_path" | cut -d' ' -f1)
        log_success "Runtime WASM artifact verified"
        echo "  Path:   $wasm_path"
        echo "  Size:   $wasm_size"
        echo "  SHA256: $wasm_sha256"
    else
        log_error "Runtime WASM not found at expected path: $wasm_path"
        exit 1
    fi
}

print_summary() {
    phase_banner "Summary"
    log_success "Runtime build process completed successfully"
}

run_self_test() (
    require_commands mktemp mkdir rmdir rm cp mv link dirname basename cmp ln tar touch
    local fixture
    fixture="$(mktemp -d)"
    trap 'rm -rf "$fixture"' EXIT
    CANONICAL_OUTPUT_WASM_PATH="$fixture/canonical.wasm"
    printf 'current candidate\n' >"$fixture/source.wasm"
    printf 'historical canonical\n' >"$fixture/canonical.wasm"
    cp "$fixture/canonical.wasm" "$fixture/canonical.before"
    expect_refusal() {
        if (SELF_TEST=0; OUTPUT_EXCLUSIVE=0; "$@") >/dev/null 2>&1; then
            log_error "Expected refusal: $*"
            exit 1
        fi
    }
    expect_refusal parse_args --output
    expect_refusal parse_args --output ''
    expect_refusal parse_args --output --self-test
    expect_refusal parse_args --output a --output b
    expect_refusal parse_args --self-test --output a
    expect_refusal parse_args --unknown
    (SELF_TEST=0; OUTPUT_EXCLUSIVE=0; parse_args; [[ "$OUTPUT_EXCLUSIVE" == 0 ]])
    (
        cd "$fixture"
        SELF_TEST=0
        OUTPUT_EXCLUSIVE=0
        parse_args --output relative.wasm
        resolve_output
        [[ "$OUTPUT_WASM_PATH" == "$(pwd -P)/relative.wasm" ]]
        publish_runtime_wasm "$fixture/source.wasm"
        cmp "$fixture/source.wasm" relative.wasm
    )
    if (OUTPUT_EXCLUSIVE=1; OUTPUT_WASM_PATH="$fixture/missing/child.wasm"; resolve_output) >/dev/null 2>&1; then exit 1; fi
    if (OUTPUT_EXCLUSIVE=1; CANONICAL_OUTPUT_WASM_PATH="$fixture/absent-canonical.wasm"; OUTPUT_WASM_PATH="$CANONICAL_OUTPUT_WASM_PATH"; resolve_output) >/dev/null 2>&1; then exit 1; fi
    SELF_TEST=0
    parse_args --output "$fixture/new candidate.wasm"
    resolve_output
    publish_runtime_wasm "$fixture/source.wasm"
    cmp "$fixture/source.wasm" "$OUTPUT_WASM_PATH"
    cmp "$fixture/canonical.before" "$fixture/canonical.wasm"
    if resolve_output >/dev/null 2>&1 || publish_runtime_wasm "$fixture/source.wasm" >/dev/null 2>&1; then
        log_error "Existing output accepted"
        exit 1
    fi
    cmp "$fixture/source.wasm" "$OUTPUT_WASM_PATH"
    OUTPUT_WASM_PATH="$fixture/raced.wasm"
    resolve_output
    printf 'race winner\n' >"$OUTPUT_WASM_PATH"
    cp "$OUTPUT_WASM_PATH" "$fixture/race.before"
    if publish_runtime_wasm "$fixture/source.wasm" >/dev/null 2>&1; then exit 1; fi
    cmp "$fixture/race.before" "$OUTPUT_WASM_PATH"
    OUTPUT_WASM_PATH="$fixture/directory.wasm"
    resolve_output
    mkdir "$OUTPUT_WASM_PATH"
    if publish_runtime_wasm "$fixture/source.wasm" >/dev/null 2>&1; then exit 1; fi
    rmdir "$OUTPUT_WASM_PATH"
    OUTPUT_WASM_PATH="$fixture/link.wasm"
    resolve_output
    ln -s "$fixture/absent.wasm" "$OUTPUT_WASM_PATH"
    if resolve_output >/dev/null 2>&1 || publish_runtime_wasm "$fixture/source.wasm" >/dev/null 2>&1; then exit 1; fi
    [[ -L "$OUTPUT_WASM_PATH" && ! -e "$fixture/absent.wasm" ]]
    OUTPUT_WASM_PATH="$fixture/missing-source.wasm"
    if publish_runtime_wasm "$fixture/missing.wasm" >/dev/null 2>&1; then exit 1; fi
    [[ ! -e "$OUTPUT_WASM_PATH" ]]
    OUTPUT_EXCLUSIVE=0
    OUTPUT_WASM_PATH="$fixture/canonical.wasm"
    publish_runtime_wasm "$fixture/source.wasm"
    cmp "$fixture/source.wasm" "$OUTPUT_WASM_PATH"
    shopt -s nullglob
    local leftovers=("$fixture"/.deos_runtime.compact.compressed.wasm.*)
    [[ ${#leftovers[@]} == 0 ]]
    (
        unset WASM_BUILD_WORKSPACE_HINT FORCE_WASM_BUILD
        check_owned_wasm_controls
        WASM_BUILD_WORKSPACE_HINT=''
        if check_owned_wasm_controls >/dev/null 2>&1; then exit 1; fi
        unset WASM_BUILD_WORKSPACE_HINT
        FORCE_WASM_BUILD=''
        if check_owned_wasm_controls >/dev/null 2>&1; then exit 1; fi
        unset FORCE_WASM_BUILD
        BUILD_PROJECT_ROOT="$fixture/locked-source"
        BUILD_TEMPLATE_DIR="$BUILD_PROJECT_ROOT/template"
        configure_reproducible_wasm_paths
        [[ "$WASM_BUILD_WORKSPACE_HINT" == "$BUILD_TEMPLATE_DIR" ]]
        [[ "$FORCE_WASM_BUILD" == "$WASM_BUILD_WORKSPACE_HINT" ]]
    )
    (
        PROJECT_ROOT="$fixture/source"
        CANONICAL_BUILD_ROOT="$fixture/build"
        mkdir -p "$PROJECT_ROOT/template/"{target,vendor/asset/target,tools/host/target}
        # A previous build can be newer than the commit selected for this run.
        local source_file="vendor/asset/lib.rs"
        printf 'pub const REV: u32 = 1;\n' >"$PROJECT_ROOT/template/$source_file"
        touch -t 200001010000 "$PROJECT_ROOT/template/$source_file"
        touch -t 200001020000 "$fixture/cached-output"
        printf 'locked\n' >"$PROJECT_ROOT/template/vendor/asset/Cargo.lock"
        printf 'local\n' >"$PROJECT_ROOT/template/chain_spec.json"
        stage_runtime_source
        cmp "$PROJECT_ROOT/template/$source_file" "$BUILD_TEMPLATE_DIR/$source_file"
        [[ "$PROJECT_ROOT/template/$source_file" -ot "$fixture/cached-output" ]]
        if [[ ! "$BUILD_TEMPLATE_DIR/$source_file" -nt "$fixture/cached-output" ]]; then
            log_error "Staged runtime source kept an archive timestamp older than cached output"
            exit 1
        fi
        cmp "$PROJECT_ROOT/template/vendor/asset/Cargo.lock" "$BUILD_TEMPLATE_DIR/vendor/asset/Cargo.lock"
        [[ ! -e "$BUILD_TEMPLATE_DIR/target" && ! -e "$BUILD_TEMPLATE_DIR/chain_spec.json" ]]
        [[ ! -e "$BUILD_TEMPLATE_DIR/vendor/asset/target" && ! -e "$BUILD_TEMPLATE_DIR/tools/host/target" ]]
    )
    [[ ! -e "$fixture/build" ]]
    local target_mode
    for target_mode in default absolute relative; do
        (
            BUILD_TEMPLATE_DIR="$fixture/$target_mode/staged/template"
            local expected_target
            case "$target_mode" in
                default) unset CARGO_TARGET_DIR; expected_target="$BUILD_TEMPLATE_DIR/target" ;;
                absolute) CARGO_TARGET_DIR="$fixture/$target_mode/cache"; expected_target="$CARGO_TARGET_DIR" ;;
                relative) CARGO_TARGET_DIR="relative cache"; expected_target="$BUILD_TEMPLATE_DIR/$CARGO_TARGET_DIR" ;;
            esac
            local wasm_suffix="release/wbuild/deos-runtime/deos_runtime.compact.compressed.wasm"
            local triple=x86_64-unknown-linux-gnu
            mkdir -p "$BUILD_TEMPLATE_DIR" "$expected_target/$(dirname "$wasm_suffix")"
            printf 'stale staged output\n' >"$expected_target/$wasm_suffix"
            export SKIP_WASM_BUILD=0 SKIP_DEOS_RUNTIME_WASM_BUILD='' DOCS_RS=1
            export CARGO_BUILD_TARGET=aarch64-apple-darwin SUBSTRATE_RUNTIME_TARGET=riscv
            export CARGO_BUILD_BUILD_DIR="$fixture/elsewhere" CARGO_BUILD_TARGET_DIR="$fixture/elsewhere"
            export WASM_BUILD_CARGO_ARGS=--help WASM_TARGET_DIRECTORY="$fixture/copy"
            rustc() {
                [[ "$PWD" == "$BUILD_TEMPLATE_DIR" && "$*" == "--print host-tuple" ]] || return 1
                printf '%s\n' "$triple"
            }
            run_command_step() {
                [[ "$PWD" == "$BUILD_TEMPLATE_DIR" && "$1" == "Build parachain runtime" && -z "$2" ]] || return 1
                [[ ! -v SKIP_WASM_BUILD && ! -v SKIP_DEOS_RUNTIME_WASM_BUILD && ! -v DOCS_RS ]] || return 1
                [[ ! -v CARGO_BUILD_TARGET && ! -v CARGO_BUILD_BUILD_DIR && ! -v CARGO_BUILD_TARGET_DIR ]] || return 1
                [[ ! -v WASM_TARGET_DIRECTORY && ! -v WASM_BUILD_CARGO_ARGS && "$SUBSTRATE_RUNTIME_TARGET" == wasm ]] || return 1
                shift 2
                cmp <(printf '%s\0' "$@") <(printf '%s\0' cargo build --release -p deos-runtime --locked \
                    --target "$triple" --target-dir "$expected_target" --config "build.build-dir=\"$expected_target\"") || return 1
                mkdir -p "$expected_target/$triple/$(dirname "$wasm_suffix")"
                cp "$fixture/source.wasm" "$expected_target/$triple/$wasm_suffix"
            }
            OUTPUT_EXCLUSIVE=1
            OUTPUT_WASM_PATH="$fixture/$target_mode/result.wasm"
            build_runtime
            cmp "$fixture/source.wasm" "$OUTPUT_WASM_PATH"
            cmp <(printf 'stale staged output\n') "$expected_target/$wasm_suffix"
            OUTPUT_WASM_PATH="$fixture/$target_mode/failed.wasm"
            if (run_command_step() { return 73; }; build_runtime) >/dev/null 2>&1 || [[ -e "$OUTPUT_WASM_PATH" ]]; then
                log_error "A failed Cargo build published a cached product"
                exit 1
            fi
            rm "$expected_target/$triple/$wasm_suffix"
            local project="$expected_target/$triple/$(dirname "$wasm_suffix")" product
            ln -s "$project" "$fixture/$target_mode/alias"
            for product in deos_runtime.wasm deos_runtime.compact.wasm deos_runtime.compact.compressed.wasm; do
                OUTPUT_WASM_PATH="$fixture/$target_mode/alias/$product"
                resolve_output
                if (build_runtime) >/dev/null 2>&1 || [[ -e "$OUTPUT_WASM_PATH" || -e "$expected_target/$triple/$wasm_suffix" ]]; then
                    log_error "Exclusive output collided with SDK product $product"
                    exit 1
                fi
            done
        )
    done
    log_success "Runtime output self-test passed for staging, exclusive creation, races, Cargo target and lock routing, replacement and cleanup"
)

main() {
    parse_args "$@"
    if (( SELF_TEST == 1 )); then run_self_test; return; fi
    phase_banner "DEOS reference runtime build"
    check_prerequisites
    stage_runtime_source
    setup_wasm_target
    configure_reproducible_wasm_paths
    build_runtime
    verify_build
    print_summary
}

if [[ "${BASH_SOURCE[0]}" == "${0}" ]]; then
    main "$@"
fi
