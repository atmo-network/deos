#!/usr/bin/env bash
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/_common.sh"

LEAF="$SCRIPT_DIR/inputs/builder23-candidate.mjs"
ARCHIVE=""
OUTPUT=""
SELF_TEST=0

usage() {
    cat <<'EOF'
Usage: materialize-builder23-candidate.sh --crate ARCHIVE --output NEW_DIRECTORY
       materialize-builder23-candidate.sh --self-test

Materialize the pinned published Builder23 crate archive into a new exclusive
directory. The archive digest, extracted inventory and derived provider-only
manifest/lock plus Wasmtime/Hickory lock are bound by the candidate leaf.

Options:
  --crate ARCHIVE    Existing canonical absolute published crate archive
  --output NEW_DIR   Canonical absolute absent destination with existing parent
  --self-test        Check CLI parsing and delegate leaf self-test, without writes
  -h, --help         Show this help message

Inputs: canonical regular local archive, existing canonical destination parent,
  pinned Node from .node-version, git, tar and inputs/wasmtime-36.0.24.toml.
Outputs: new directory named by --output, materialized by the candidate leaf.
Side effects: writes only the new destination directory; never overwrites.
  Source-only: no compilation, approval, network, staging, ref or delegation.
EOF
}

fail() { log_error "$*" >&2; exit 1; }

parse_args() {
    while [[ $# -gt 0 ]]; do
        case "$1" in
            --crate)
                [[ $# -ge 2 && -n "$2" && "$2" != --* && -z "$ARCHIVE" ]] || fail '--crate requires one unique path'
                ARCHIVE="$2"
                shift 2
                ;;
            --output)
                [[ $# -ge 2 && -n "$2" && "$2" != --* && -z "$OUTPUT" ]] || fail '--output requires one unique path'
                OUTPUT="$2"
                shift 2
                ;;
            --self-test)
                [[ "$SELF_TEST" == 0 ]] || fail '--self-test accepts one occurrence'
                SELF_TEST=1
                shift
                ;;
            -h|--help)
                [[ $# -eq 1 && -z "$ARCHIVE$OUTPUT" && "$SELF_TEST" == 0 ]] || fail '--help is exclusive'
                usage
                exit 0
                ;;
            *)
                fail "Unknown argument: $1"
                ;;
        esac
    done
    if [[ "$SELF_TEST" == 1 ]]; then
        [[ -z "$ARCHIVE$OUTPUT" ]] || fail '--self-test is exclusive with --crate and --output'
        return
    fi
    [[ -n "$ARCHIVE" && -n "$OUTPUT" ]] || fail 'Both --crate and --output are required'
}

require_pinned_node() {
    local pin actual
    [[ -f "$PROJECT_ROOT/.node-version" ]] || { log_error "Node version authority not found: $PROJECT_ROOT/.node-version"; return 1; }
    pin="$(<"$PROJECT_ROOT/.node-version")"
    [[ "$pin" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { log_error "Invalid Node pin: $PROJECT_ROOT/.node-version"; return 1; }
    actual="$(node --version 2>/dev/null || true)"
    [[ "$actual" == "v$pin" ]] || { log_error "Pinned Node v$pin is required, found ${actual:-unavailable}"; return 1; }
}

check_prerequisites() {
    hydrate_local_tool_paths
    require_commands node git tar realpath dirname
    require_pinned_node || return 1
    [[ -f "$LEAF" && ! -L "$LEAF" ]] || { log_error "Builder23 candidate leaf is unavailable: $LEAF"; return 1; }
    [[ "$ARCHIVE" == /* && "$ARCHIVE" != *$'\n'* && -f "$ARCHIVE" && ! -L "$ARCHIVE" \
        && "$(realpath -- "$ARCHIVE")" == "$ARCHIVE" ]] || {
        log_error "Builder23 crate archive must be a canonical regular local file: $ARCHIVE"
        return 1
    }
    local parent
    [[ "$OUTPUT" == /* && "$OUTPUT" != *$'\n'* ]] || {
        log_error "Builder23 output destination must be an absolute path: $OUTPUT"
        return 1
    }
    parent="$(dirname -- "$OUTPUT")"
    [[ -d "$parent" && "$(realpath -- "$parent")" == "$parent" ]] || {
        log_error "Builder23 output destination requires an existing canonical parent: $parent"
        return 1
    }
    [[ "$OUTPUT" == "$(realpath -m -- "$OUTPUT")" ]] || {
        log_error "Builder23 output destination must be canonical, without symlink or dot components: $OUTPUT"
        return 1
    }
    [[ ! -e "$OUTPUT" && ! -L "$OUTPUT" ]] || {
        log_error "Refusing existing Builder23 output destination: $OUTPUT"
        return 1
    }
}

self_test() {
    local self
    self="$(realpath -- "${BASH_SOURCE[0]}")"
    hydrate_local_tool_paths
    require_commands node
    require_pinned_node || return 1
    [[ -f "$LEAF" && ! -L "$LEAF" ]] || { log_error "Builder23 candidate leaf is unavailable: $LEAF"; return 1; }

    expect_refused() {
        local label="$1"
        shift
        if bash "$self" "$@" >/dev/null 2>&1; then
            log_error "Self-test: expected refusal: $label"
            return 1
        fi
    }

    bash "$self" --help >/dev/null || { log_error 'Self-test: --help must succeed'; return 1; }
    expect_refused 'no arguments'
    expect_refused 'missing output' --crate /nonexistent/archive.tar.gz
    expect_refused 'missing crate' --output /nonexistent/destination
    expect_refused 'duplicate crate' --crate /a --crate /b --output /c
    expect_refused 'duplicate output' --crate /a --output /b --output /c
    expect_refused 'duplicate self-test' --self-test --self-test
    expect_refused 'mixed self-test crate' --self-test --crate /a
    expect_refused 'mixed crate self-test' --crate /a --self-test
    expect_refused 'mixed self-test output' --self-test --output /b
    expect_refused 'mixed output self-test' --output /b --self-test
    expect_refused 'mixed help' --help --self-test
    expect_refused 'missing crate value' --crate
    expect_refused 'missing output value' --output
    expect_refused 'option consumed as crate' --crate --output /b
    expect_refused 'unknown option' --bogus

    local output status=0 line found=0
    output="$(node "$LEAF" self-test 2>&1)" || status=$?
    [[ -z "$output" ]] || printf '%s\n' "$output"
    if [[ "$status" -ne 0 ]]; then
        log_error "Builder23 candidate leaf self-test failed with exit status $status"
        return "$status"
    fi
    while IFS= read -r line; do
        if [[ "$line" == 'Builder23 candidate self-test passed' ]]; then
            found=1
        fi
    done <<< "$output"
    if [[ "$found" != 1 ]]; then
        log_error "Builder23 candidate leaf self-test did not emit exact standalone 'Builder23 candidate self-test passed' line"
        return 1
    fi
    log_success "Builder23 candidate wrapper self-test passed"
}

verify_materialized_destination() {
    [[ ! -L "$OUTPUT" && -d "$OUTPUT" && "$(realpath -- "$OUTPUT")" == "$OUTPUT" ]] || {
        log_error "Builder23 materialization did not produce a real canonical destination directory: $OUTPUT"
        return 1
    }
    local file path
    for file in Cargo.toml Cargo.lock; do
        path="$OUTPUT/$file"
        [[ -f "$path" && ! -L "$path" && "$(realpath -- "$path")" == "$path" ]] || {
            log_error "Builder23 materialization did not produce a regular non-symlink $file: $path"
            return 1
        }
    done
}

main() {
    parse_args "$@"
    if [[ "$SELF_TEST" == 1 ]]; then
        self_test
        return
    fi
    check_prerequisites
    local status=0
    node "$LEAF" materialize "$ARCHIVE" "$OUTPUT" || status=$?
    if [[ "$status" -ne 0 ]]; then
        log_error "Builder23 candidate leaf materialize failed with exit status $status"
        return "$status"
    fi
    verify_materialized_destination
}

main "$@"
