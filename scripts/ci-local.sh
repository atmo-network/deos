#!/usr/bin/env bash

set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/_common.sh"

ONLY_CHECK="all"
FIX_FORMAT=0
TARGET_PACKAGE=""
CHECK_MANIFEST=""
CHECK_TARGET=""
TEST_FILTER=""
TEST_TARGET=""
TEST_EXAMPLE=""
IGNORED_TEST=0
SELF_TEST=0
RELEASE_TESTS=0
FEATURE_MODE="auto"
CUSTOM_FEATURES=""
SKIP_WASM_BUILD="${SKIP_WASM_BUILD:-1}"
if [[ "$SKIP_WASM_BUILD" == "1" ]]; then
    export SKIP_WASM_BUILD
elif [[ "$SKIP_WASM_BUILD" == "0" ]]; then
    unset SKIP_WASM_BUILD
else
    echo "SKIP_WASM_BUILD must be 0 or 1" >&2
    exit 2
fi

usage() {
    cat <<'EOF'
Usage: ci-local.sh [OPTIONS]

Runs the local CI workflow: clippy, tests, docs, formatting check, and workspace check.

Options:
  --only CHECK       Run one compact check: clippy, tests, docs, format, or check
  --package NAME     Scope clippy, tests, docs, or check to one Cargo package
  --manifest-path PATH
                     Readable Cargo.toml, relative to caller; check/tests/clippy/docs
                     with --package (also supports independent tool workspaces)
  --target TRIPLE    Built-in Rust target triple; check + package only
  --test-filter NAME Scope --only tests to one name filter. At least one test must pass
                     across all selected test binaries.
  --test-target NAME Select one integration test; requires --only tests --package
  --example NAME     Test one example; requires --only tests --package; excludes --test-target
  --ignored          Run one exact ignored test; requires --only tests --package
                     and --test-filter with its complete test name; empty selection fails
  --self-test        Check argument/command and step lifecycle contracts without Cargo
  --release          Use optimized tests; requires --only tests
  --all-features     Enable all Cargo features (Clippy default)
  --default-features Use package default features, including for Clippy
  --no-default-features
                     Disable package defaults; requires --only check --package
  --features LIST    Enable a comma-separated NAME or PACKAGE/NAME list,
                     retaining Cargo defaults; names use ASCII letters, digits,
                     underscores and hyphens (not a leading hyphen)
                     Feature selectors are exclusive/nonrepeated; not for format
  --fix              Apply formatting; requires --only format
  -h, --help         Show this help message

Environment:
  DEOS_TEST_PROFILE=release  Run the workspace tests in the optimized profile
  DEOS_TEST_TIMEOUT_MINUTES=N  Test step deadline in minutes (default: 15)
  SKIP_WASM_BUILD=0|1
  DEOS_VERBOSE=0|1
  DEOS_FAILURE_TAIL_LINES=N
EOF
}

select_feature_mode() {
    if [[ "$FEATURE_MODE" != "auto" ]]; then
        log_error "Cargo feature selectors are mutually exclusive and cannot repeat"
        exit 2
    fi
    FEATURE_MODE="$1"
}

parse_args() {
    local argument_count=$#
    while [[ $# -gt 0 ]]; do
        case "$1" in
            --only)
                if [[ $# -lt 2 ]]; then
                    log_error "--only requires a check name"
                    exit 2
                fi
                ONLY_CHECK="$2"
                case "$ONLY_CHECK" in
                    clippy|tests|docs|format|check) ;;
                    *)
                        log_error "Unsupported check: $ONLY_CHECK"
                        exit 2
                        ;;
                esac
                shift 2
                continue
                ;;
            --package)
                if [[ $# -lt 2 ]]; then
                    log_error "--package requires a package name"
                    exit 2
                fi
                TARGET_PACKAGE="$2"
                shift 2
                continue
                ;;
            --manifest-path)
                if [[ $# -lt 2 || -z "$2" || -n "$CHECK_MANIFEST" ]]; then
                    log_error "--manifest-path requires one nonempty path and cannot repeat"
                    exit 2
                fi
                CHECK_MANIFEST="$2"
                shift 2
                continue
                ;;
            --target)
                if [[ $# -lt 2 || -z "$2" || -n "$CHECK_TARGET" ]]; then
                    log_error "--target requires one nonempty triple and cannot repeat"
                    exit 2
                fi
                CHECK_TARGET="$2"
                shift 2
                continue
                ;;
            --test-filter)
                if [[ $# -lt 2 ]]; then
                    log_error "--test-filter requires a test name"
                    exit 2
                fi
                TEST_FILTER="$2"
                shift 2
                continue
                ;;
            --test-target)
                if [[ $# -lt 2 || -z "$2" ]]; then
                    log_error "--test-target requires a Cargo integration test name"
                    exit 2
                fi
                TEST_TARGET="$2"
                shift 2
                continue
                ;;
            --example)
                if [[ $# -lt 2 || -z "$2" || -n "$TEST_EXAMPLE" ]]; then
                    log_error "--example requires one Cargo example name and cannot repeat"
                    exit 2
                fi
                TEST_EXAMPLE="$2"
                shift 2
                continue
                ;;
            --ignored)
                (( IGNORED_TEST == 0 )) || { log_error "Duplicate --ignored"; exit 2; }
                IGNORED_TEST=1
                ;;
            --self-test)
                SELF_TEST=1
                ;;
            --release)
                RELEASE_TESTS=1
                ;;
            --all-features)
                select_feature_mode all
                ;;
            --default-features)
                select_feature_mode default
                ;;
            --no-default-features)
                select_feature_mode no-default
                ;;
            --features)
                if [[ $# -lt 2 ]]; then
                    log_error "--features requires a comma-separated feature list"
                    exit 2
                fi
                local feature_pattern='[A-Za-z0-9_][A-Za-z0-9_-]*(/[A-Za-z0-9_][A-Za-z0-9_-]*)?'
                if [[ ! "$2" =~ ^${feature_pattern}(,${feature_pattern})*$ ]]; then
                    log_error "--features accepts comma-separated NAME or PACKAGE/NAME entries"
                    exit 2
                fi
                select_feature_mode custom
                CUSTOM_FEATURES="$2"
                shift 2
                continue
                ;;
            --fix)
                FIX_FORMAT=1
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
    if (( SELF_TEST == 1 && argument_count != 1 )); then
        log_error "--self-test must be used alone"
        exit 2
    fi
    if [[ -n "$TEST_TARGET" ]]; then
        if [[ "$ONLY_CHECK" != "tests" || -z "$TARGET_PACKAGE" ]]; then
            log_error "--test-target requires --only tests and --package"
            exit 2
        fi
        if [[ ! "$TEST_TARGET" =~ ^[A-Za-z0-9_][A-Za-z0-9_-]*$ ]]; then
            log_error "--test-target accepts a simple Cargo integration test name"
            exit 2
        fi
    fi
    if [[ -n "$TEST_EXAMPLE" ]]; then
        if [[ "$ONLY_CHECK" != "tests" || -z "$TARGET_PACKAGE" || -n "$TEST_TARGET" ]]; then
            log_error "--example requires --only tests and --package, without --test-target"
            exit 2
        fi
        if [[ ! "$TEST_EXAMPLE" =~ ^[A-Za-z0-9_][A-Za-z0-9_-]*$ ]]; then
            log_error "--example accepts a simple Cargo example name"
            exit 2
        fi
    fi
    if (( IGNORED_TEST == 1 )) && { [[ "$ONLY_CHECK" != "tests" || -z "$TARGET_PACKAGE" ]] || [[ ! "$TEST_FILTER" =~ ^[A-Za-z_][A-Za-z0-9_:]*$ ]]; }; then
        log_error "--ignored requires --only tests, --package and a complete --test-filter name"
        exit 2
    fi
    if (( FIX_FORMAT == 1 )) && [[ "$ONLY_CHECK" != "format" ]]; then
        log_error "--fix requires --only format"
        exit 2
    fi
    if [[ -n "$TARGET_PACKAGE" && ! "$TARGET_PACKAGE" =~ ^[A-Za-z0-9_-]+$ ]]; then
        log_error "--package accepts a Cargo package name"
        exit 2
    fi
    if [[ -n "$TARGET_PACKAGE" && "$ONLY_CHECK" == "format" ]]; then
        log_error "--package does not apply to formatting"
        exit 2
    fi
    if [[ "$FEATURE_MODE" != "auto" && "$ONLY_CHECK" == "format" ]]; then
        log_error "Cargo feature selectors do not apply to formatting"
        exit 2
    fi
    if [[ -n "$CHECK_MANIFEST" && ( ( "$ONLY_CHECK" != "check" && "$ONLY_CHECK" != "tests" && "$ONLY_CHECK" != "clippy" && "$ONLY_CHECK" != "docs" ) || -z "$TARGET_PACKAGE" ) ]]; then
        log_error "--manifest-path requires --only check/tests/clippy/docs and --package"
        exit 2
    fi
    if [[ -n "$CHECK_TARGET" && ( "$ONLY_CHECK" != "check" || -z "$TARGET_PACKAGE" ) ]]; then
        log_error "--target requires --only check and --package"
        exit 2
    fi
    if [[ -n "$CHECK_MANIFEST" ]]; then
        # Resolve relative to the caller before validation and the TEMPLATE_DIR switch.
        [[ "$CHECK_MANIFEST" == /* ]] || CHECK_MANIFEST="$PWD/$CHECK_MANIFEST"
        if [[ "$CHECK_MANIFEST" =~ [[:cntrl:]] || "${CHECK_MANIFEST##*/}" != Cargo.toml || ! -f "$CHECK_MANIFEST" || ! -r "$CHECK_MANIFEST" ]]; then
            log_error "--manifest-path requires a readable Cargo.toml path without control characters"
            exit 2
        fi
    fi
    if [[ -n "$CHECK_TARGET" && ! "$CHECK_TARGET" =~ ^[A-Za-z0-9_]+(-[A-Za-z0-9_]+)+$ ]]; then
        log_error "--target accepts a built-in Rust target triple, not a path or JSON specification"
        exit 2
    fi
    if [[ "$FEATURE_MODE" == "no-default" && ( "$ONLY_CHECK" != "check" || -z "$TARGET_PACKAGE" ) ]]; then
        log_error "--no-default-features requires --only check and --package"
        exit 2
    fi
    if (( RELEASE_TESTS == 1 )) && [[ "$ONLY_CHECK" != "tests" ]]; then
        log_error "--release requires --only tests"
        exit 2
    fi
    if [[ -n "$TEST_FILTER" && "$ONLY_CHECK" != "tests" ]]; then
        log_error "--test-filter requires --only tests"
        exit 2
    fi
    if [[ -n "$TEST_FILTER" && ! "$TEST_FILTER" =~ ^[A-Za-z0-9_:.-]+$ ]]; then
        log_error "--test-filter contains unsupported characters"
        exit 2
    fi
}

check_prerequisites() {
    phase_banner "Step 1: Prerequisites"
    require_directory "$TEMPLATE_DIR" "Template directory"
    hydrate_local_tool_paths
    require_commands cargo rustup timeout grep
    if [[ -n "$TEST_FILTER" && "$IGNORED_TEST" == 0 ]]; then
        require_commands awk
    fi
    log_info "Working from: $TEMPLATE_DIR"
    cd "$TEMPLATE_DIR"

    if ! cargo clippy --version &>/dev/null; then
        log_info "Installing clippy"
        rustup component add clippy
    fi

    log_success "Prerequisites checked"
}

selected() {
    [[ "$ONLY_CHECK" == "all" || "$ONLY_CHECK" == "$1" ]]
}

cargo_scope_args() {
    if [[ -n "$TARGET_PACKAGE" ]]; then
        printf '%s' "--package '$TARGET_PACKAGE'"
    else
        printf '%s' "--workspace"
    fi
}

cargo_feature_args() {
    local check="$1"
    if [[ "$FEATURE_MODE" == "all" || ( "$FEATURE_MODE" == "auto" && "$check" == "clippy" ) ]]; then
        printf '%s' "--all-features"
    elif [[ "$FEATURE_MODE" == "no-default" ]]; then
        printf '%s' "--no-default-features"
    elif [[ "$FEATURE_MODE" == "custom" ]]; then
        # The restricted grammar excludes quotes; preserve the list as one Cargo argument.
        printf '%s' "--features '$CUSTOM_FEATURES'"
    fi
}

run_primary_checks() {
    phase_banner "Step 2: Primary checks"
    local scope_args test_filter manifest_args=""
    scope_args="$(cargo_scope_args)"
    test_filter="${TEST_FILTER:+ '$TEST_FILTER'}"
    if [[ -n "$CHECK_MANIFEST" ]]; then
        printf -v manifest_args ' --manifest-path %q' "$CHECK_MANIFEST"
    fi

    if selected clippy; then
        local feature_args
        feature_args="$(cargo_feature_args clippy)"
        run_shell_step "Clippy (Linting)" \
            "30" \
            "cargo clippy --all-targets $feature_args --locked $scope_args$manifest_args --quiet -- -D warnings"
    fi

    if selected tests; then
        local feature_args profile_args="" target_args=""
        feature_args="$(cargo_feature_args tests)"
        if [[ -n "$CHECK_MANIFEST" ]]; then
            printf -v target_args ' --manifest-path %q' "$CHECK_MANIFEST"
        fi
        if [[ -n "$TEST_TARGET" ]]; then
            target_args+=" --test '$TEST_TARGET'"
        elif [[ -n "$TEST_EXAMPLE" ]]; then
            target_args+=" --example '$TEST_EXAMPLE'"
        fi
        # `DEOS_TEST_PROFILE=release` lets the composed validation profiles run the workspace tests
        # in the optimized profile without the scoped-only `--release` flag; every assertion is
        # identical and the default stays the debug profile.
        if (( RELEASE_TESTS == 1 )) || [[ "${DEOS_TEST_PROFILE:-}" == "release" ]]; then
            profile_args="--release"
        fi
        local command="cargo test --locked $profile_args $feature_args $scope_args$target_args$test_filter"
        if (( IGNORED_TEST == 1 )); then
            # Use the same profile/features/target for discovery and execution; zero tests is not acceptance.
            command="listing=\$($command -- --ignored --exact --list) || exit \$?
if [[ \$(printf '%s\\n' \"\$listing\" | grep -Fxc -- '$TEST_FILTER: test' || true) != 1 ]]; then
    printf '%s\\n' 'Expected exactly one ignored test: $TEST_FILTER' >&2
    exit 1
fi
$command -- --ignored --exact --nocapture"
        elif [[ -n "$TEST_FILTER" ]]; then
            # One filter can match a library but no integration tests, or the reverse.
            # Stream every harness and preserve a Cargo failure even after a passing one.
            command+=" | awk '/^test result: ok[.] [1-9][0-9]* passed;/ { passed = 1 }
{ print; fflush() }
END { if (!passed) exit 1 }'
status=(\"\${PIPESTATUS[@]}\")
(( status[0] == 0 )) || exit \"\${status[0]}\"
if (( status[1] != 0 )); then
    echo 'No passing test for filter $TEST_FILTER' >&2
    exit 1
fi"
        fi
        run_shell_step "Tests" \
            "${DEOS_TEST_TIMEOUT_MINUTES:-15}" \
            "$command"
    fi

    if selected docs; then
        local feature_args
        feature_args="$(cargo_feature_args docs)"
        run_shell_step "Documentation Build" \
            "15" \
            "cargo doc --locked $feature_args $scope_args$manifest_args --no-deps"
    fi
}

run_additional_checks() {
    phase_banner "Step 3: Additional checks"

    if selected format; then
        if (( FIX_FORMAT == 1 )); then
            run_shell_step \
                "Apply code formatting" \
                "" \
                "cd '$TEMPLATE_DIR' && cargo fmt"
        else
            run_shell_step \
                "Code formatting" \
                "" \
                "cd '$TEMPLATE_DIR' && cargo fmt -- --check"
        fi
    fi

    if selected check; then
        local scope_args feature_args check_args=""
        scope_args="$(cargo_scope_args)"
        feature_args="$(cargo_feature_args check)"
        if [[ -n "$CHECK_MANIFEST" ]]; then
            printf -v check_args ' --manifest-path %q' "$CHECK_MANIFEST"
        fi
        if [[ -n "$CHECK_TARGET" ]]; then
            check_args+=" --target '$CHECK_TARGET'"
        fi
        run_shell_step \
            "Basic workspace consistency" \
            "" \
            "cd '$TEMPLATE_DIR' && cargo check --locked $feature_args $scope_args$check_args --quiet"
    fi
}

print_summary() {
    phase_banner "Summary"
    log_success "Local CI workflow completed successfully (selection: $ONLY_CHECK)"
}

self_test() (
    (
        local fixture ONLY_CHECK=all DEOS_VERBOSE=0
        fixture="$(mktemp -d "${TMPDIR:-/tmp}/deos-ci-summary.XXXXXX")"
        trap 'rm -rf -- "$fixture"' EXIT
        cd "$fixture"
        unset CARGO_TARGET_DIR
        print_summary > default-summary.log
        CARGO_TARGET_DIR="$fixture/external target" print_summary > external-summary.log
        grep -Fq 'Local CI workflow completed successfully (selection: all)' default-summary.log
        cmp default-summary.log external-summary.log
        [[ ! -e target && ! -e 'external target' ]]
    )
    (
        local fixture runner limit outcome output status expected child_status force_timeout
        local DEOS_VERBOSE DEOS_FAILURE_TAIL_LINES=80
        local RED='' GREEN='' YELLOW='' BLUE='' CYAN='' NC=''
        fixture="$(mktemp -d "${TMPDIR:-/tmp}/deos-step-lifecycle.XXXXXX")"
        trap 'rm -rf -- "$fixture"' EXIT
        # Fixed clocks and a local timeout stub make lifecycle assertions deterministic.
        date() { printf '0\n'; }
        step_log_path() { printf '%s/child.log\n' "$fixture"; }
        timeout() {
            printf '%s\n' "$1" >"$fixture/timeout"
            shift
            [[ "$force_timeout" == 0 ]] || return 124
            "$@"
        }
        local payload='printf "payload-out:<%s><%s><%s>" "$1" "$2" "$3"; echo; echo payload-err >&2; exit "$4"'
        local shell_command
        for DEOS_VERBOSE in 0 1; do
            for runner in run_shell_step run_command_step; do
                for limit in '' 1; do
                    for outcome in success failure timeout; do
                        [[ "$outcome" != timeout || -n "$limit" ]] || continue
                        child_status=0 force_timeout=0
                        [[ "$outcome" != failure ]] || child_status=7
                        [[ "$outcome" != timeout ]] || force_timeout=1
                        shell_command="bash -c '$payload' _ 'two words' '' '\$literal' $child_status"
                        rm -f "$fixture/child.log" "$fixture/timeout"
                        status=0
                        if [[ "$runner" == run_shell_step ]]; then
                            output="$(run_shell_step fixture "$limit" "$shell_command" 2>&1)" || status=$?
                        else
                            output="$(run_command_step fixture "$limit" bash -c "$payload" _ 'two words' '' '$literal' "$child_status" 2>&1)" || status=$?
                        fi
                        expected='[INFO] Running: fixture'
                        if [[ "$DEOS_VERBOSE" == 1 ]]; then
                            [[ "$runner" != run_shell_step ]] || expected+=$'\n'"[INFO] Command: $shell_command"
                            [[ "$outcome" == timeout ]] || expected+=$'\npayload-out:<two words><><$literal>\npayload-err'
                        fi
                        if [[ "$outcome" == success ]]; then
                            [[ "$status" == 0 && ! -e "$fixture/child.log" ]] || exit 1
                            expected+=$'\n[SUCCESS] fixture completed in 0s'
                        else
                            child_status=7
                            [[ "$outcome" != timeout ]] || child_status=124
                            [[ "$status" == "$child_status" ]] || exit 1
                            expected+=$'\n'"[ERROR] fixture failed with status $child_status after 0s"
                            if [[ "$DEOS_VERBOSE" == 0 ]]; then
                                [[ -f "$fixture/child.log" ]] || exit 1
                                expected+=$'\n[ERROR] Last 80 output lines:'
                                [[ "$outcome" == timeout ]] || expected+=$'\npayload-out:<two words><><$literal>\npayload-err'
                                expected+=$'\n'"[ERROR] Full output retained at: $fixture/child.log"
                            fi
                        fi
                        [[ "$output" == "$expected" ]] || { log_error "Step lifecycle drift: $runner/$DEOS_VERBOSE/$limit/$outcome"; exit 1; }
                        if [[ -n "$limit" ]]; then
                            [[ "$(<"$fixture/timeout")" == 1m ]] || exit 1
                        else
                            [[ ! -e "$fixture/timeout" ]] || exit 1
                        fi
                    done
                done
            done
        done
    )
    local captured_command=""
    run_shell_step() {
        case "$1" in
            Tests) [[ "$2" =~ ^[0-9]+$ ]] || exit 1 ;;
            'Clippy (Linting)') [[ "$2" == 30 ]] || exit 1 ;;
            'Documentation Build') [[ "$2" == 15 ]] || exit 1 ;;
            'Basic workspace consistency') [[ -z "$2" ]] || exit 1 ;;
            *) exit 1 ;;
        esac
        captured_command="$3"
    }
    reset_test_args() {
        ONLY_CHECK="all"
        FIX_FORMAT=0
        TARGET_PACKAGE=""
        CHECK_MANIFEST=""
        CHECK_TARGET=""
        TEST_FILTER=""
        TEST_TARGET=""
        TEST_EXAMPLE=""
        IGNORED_TEST=0
        SELF_TEST=0
        RELEASE_TESTS=0
        FEATURE_MODE="auto"
        CUSTOM_FEATURES=""
        captured_command=""
    }
    expect_command() {
        local expected="$1"
        shift
        reset_test_args
        parse_args "$@"
        run_primary_checks
        run_additional_checks
        local actual_command="$captured_command"
        if [[ -n "$TEST_FILTER" && "$IGNORED_TEST" == 0 ]]; then
            [[ "$actual_command" == *' | awk '* ]] || exit 1
            actual_command="${actual_command%% | awk *}"
        fi
        [[ "$actual_command" == "$expected" ]] || {
            log_error "Unexpected test command: $captured_command"
            exit 1
        }
    }
    expect_refusal() {
        reset_test_args
        if (parse_args "$@") >/dev/null 2>&1; then
            log_error "Expected argument refusal: $*"
            exit 1
        fi
    }
    # The default expectations assert the debug-profile shape, so the profile knob is cleared
    # here and exercised explicitly below.
    unset DEOS_TEST_PROFILE
    expect_command "cargo test --locked   --workspace" --only tests
    DEOS_TEST_PROFILE=release expect_command "cargo test --locked --release  --workspace" --only tests
    expect_command "cargo test --locked   --package 'pallet-deos-actors' 'behavior_runtime'" \
        --only tests --package pallet-deos-actors --test-filter behavior_runtime
    expect_command "cargo test --locked   --package 'pallet-deos-actors' --test 'current_state_semantic_oracle'" \
        --only tests --package pallet-deos-actors --test-target current_state_semantic_oracle --default-features
    expect_command "cargo test --locked --release --all-features --package 'pallet-deos-actors' --test 'current_state_semantic_oracle' 'q1'" \
        --only tests --package pallet-deos-actors --test-target current_state_semantic_oracle --test-filter q1 --release --all-features
    expect_command "cargo test --locked --release --features 'runtime-benchmarks,deos-runtime/try-runtime' --package 'deos-runtime' --test 'signed_wide_close' 'profile'" \
        --only tests --package deos-runtime --test-target signed_wide_close --test-filter profile --release \
        --features runtime-benchmarks,deos-runtime/try-runtime
    expect_command "cargo test --locked   --package 'deos-runtime' --example 'actor_wide_close' 'native_fixture'" \
        --only tests --package deos-runtime --example actor_wide_close --test-filter native_fixture --default-features
    expect_command "cargo test --locked --release --features 'runtime-benchmarks,benchmark-authority-scaffolding' --package 'deos-runtime' --example 'actor_wide_close' 'native_fixture'" \
        --only tests --package deos-runtime --example actor_wide_close --test-filter native_fixture --release \
        --features runtime-benchmarks,benchmark-authority-scaffolding
    expect_command "cargo clippy --all-targets --all-features --locked --workspace --quiet -- -D warnings" --only clippy
    expect_command "cargo clippy --all-targets  --locked --workspace --quiet -- -D warnings" --only clippy --default-features
    expect_command "cargo clippy --all-targets --features 'runtime-benchmarks' --locked --package 'deos-runtime' --quiet -- -D warnings" \
        --only clippy --package deos-runtime --features runtime-benchmarks
    expect_command "cargo doc --locked --features 'runtime-benchmarks' --package 'deos-runtime' --no-deps" \
        --only docs --package deos-runtime --features runtime-benchmarks
    expect_command "cd '$TEMPLATE_DIR' && cargo check --locked --features 'runtime-benchmarks' --package 'deos-runtime' --quiet" \
        --only check --package deos-runtime --features runtime-benchmarks
    local option features check
    expect_command "cd '$TEMPLATE_DIR' && cargo check --locked  --workspace --quiet" --only check
    expect_command "cd '$TEMPLATE_DIR' && cargo check --locked  --package 'pallet-deos-oracle' --quiet" \
        --only check --package pallet-deos-oracle --default-features
    expect_command "cd '$TEMPLATE_DIR' && cargo check --locked --all-features --package 'pallet-deos-oracle' --quiet" \
        --only check --package pallet-deos-oracle --all-features
    expect_command "cd '$TEMPLATE_DIR' && cargo check --locked --no-default-features --package 'pallet-deos-oracle' --quiet" \
        --only check --package pallet-deos-oracle --no-default-features
    expect_command "cd '$TEMPLATE_DIR' && cargo check --locked --no-default-features --package 'pallet-oracle-embedding-fixture' --quiet" \
        --no-default-features --package pallet-oracle-embedding-fixture --only check
    DEOS_TEST_PROFILE=release expect_command "cd '$TEMPLATE_DIR' && cargo check --locked --no-default-features --package 'pallet-deos-oracle' --quiet" \
        --package pallet-deos-oracle --no-default-features --only check
    expect_refusal --only check --package pallet-deos-oracle --no-default-features --no-default-features
    for option in --all-features --default-features; do
        expect_refusal --only check --package pallet-deos-oracle --no-default-features "$option"
        expect_refusal --only check --package pallet-deos-oracle "$option" --no-default-features
    done
    expect_refusal --only check --package pallet-deos-oracle --no-default-features --features runtime-benchmarks
    expect_refusal --only check --package pallet-deos-oracle --features runtime-benchmarks --no-default-features
    for check in tests clippy docs format; do
        expect_refusal --only "$check" --package pallet-deos-oracle --no-default-features
        expect_refusal --no-default-features --package pallet-deos-oracle --only "$check"
    done
    expect_refusal --only check --no-default-features
    expect_refusal --no-default-features --only check
    expect_refusal --only check --package '' --no-default-features
    expect_refusal --package pallet-deos-oracle --no-default-features
    expect_refusal --no-default-features --package pallet-deos-oracle
    expect_refusal --only check --package pallet-deos-oracle --no-default-features --release
    for option in --all-features --default-features; do
        expect_refusal --only tests "$option" "$option"
        expect_refusal --only tests "$option" --features runtime-benchmarks
        expect_refusal --only tests --features runtime-benchmarks "$option"
        expect_refusal --only format "$option"
    done
    expect_refusal --only tests --all-features --default-features
    expect_refusal --only tests --default-features --all-features
    expect_refusal --only tests --features runtime-benchmarks --features runtime-benchmarks
    expect_refusal --only format --features runtime-benchmarks
    expect_refusal --features runtime-benchmarks --only format
    expect_refusal --only tests --features
    expect_refusal --only tests --features --all-features
    for features in '' '-flag' ',a' 'a,' 'a,,b' '/a' 'a/' 'a/b/c' 'a b' 'a;false' "a'b" 'a$(false)' $'a\nb'; do
        expect_refusal --only tests --features "$features"
    done
    expect_refusal --only tests --package pallet-deos-actors --test-target
    expect_refusal --only tests --package pallet-deos-actors --test-target ""
    expect_refusal --only tests --package pallet-deos-actors --test-target --release
    expect_refusal --only tests --test-target current_state_semantic_oracle
    expect_refusal --package pallet-deos-actors --test-target current_state_semantic_oracle
    expect_refusal --only check --package pallet-deos-actors --test-target current_state_semantic_oracle
    expect_refusal --only tests --package pallet-deos-actors --test-target '../oracle'
    expect_refusal --only tests --package pallet-deos-actors --test-target "oracle'; touch unsafe"
    expect_refusal --only tests --package deos-runtime --example
    expect_refusal --only tests --example actor_wide_close
    expect_refusal --package deos-runtime --example actor_wide_close
    for check in check clippy docs format; do
        expect_refusal --only "$check" --package deos-runtime --example actor_wide_close
    done
    for value in '' '-flag' '../example' 'example;true' "example'" $'example\n'; do
        expect_refusal --only tests --package deos-runtime --example "$value"
    done
    expect_refusal --only tests --package deos-runtime --example actor_wide_close --example actor_wide_close
    expect_refusal --only tests --package deos-runtime --test-target signed_wide_close --example actor_wide_close
    expect_refusal --only tests --package deos-runtime --example actor_wide_close --test-target signed_wide_close
    expect_refusal --self-test --only tests
    expect_refusal --ignored
    expect_refusal --only tests --ignored --test-filter exact_test
    expect_refusal --only tests --package deos-runtime --ignored
    expect_refusal --only check --package deos-runtime --test-filter exact_test --ignored
    expect_refusal --only tests --package deos-runtime --test-filter exact_test --ignored --ignored
    expect_refusal --only tests --package deos-runtime --test-filter '-flag' --ignored
    expect_refusal --only tests --package deos-runtime --test-filter exact_test --ignored=true

    # Execute only a private stub to falsify empty/duplicate/list-failure acceptance and argv drift.
    local fixture profile='tests::bridge::exact_ignored'
    fixture="$(mktemp -d)"
    trap 'rm -rf -- "$fixture"' EXIT
    cat >"$fixture/cargo" <<'STUB'
#!/usr/bin/env bash
set -euo pipefail
if [[ "${*: -1}" == --list ]]; then
    printf '%s\n' "$@" >"$DEOS_CI_STUB_DISCOVERY"
    [[ "$*" == *' -- --ignored --exact --list' ]] || exit 41
    case "$DEOS_CI_STUB_SELECTION" in
        one) printf '%s: test\n' "$DEOS_CI_STUB_NAME" ;;
        missing) printf 'other::%s: test\n' "$DEOS_CI_STUB_NAME" ;;
        duplicate) printf '%s: test\n%s: test\n' "$DEOS_CI_STUB_NAME" "$DEOS_CI_STUB_NAME" ;;
        failed) exit 42 ;;
        *) exit 43 ;;
    esac
else
    printf '%s\n' "$@" >"$DEOS_CI_STUB_EXECUTION"
    if [[ "$1" == test ]]; then
        case "${DEOS_CI_STUB_SELECTION:-}" in
            empty) printf 'test result: ok. 0 passed; 0 failed; 0 ignored\n' ;;
            skipped) printf 'test result: ok. 0 passed; 0 failed; 1 ignored\n' ;;
            mixed|later-failure)
                printf 'test result: ok. 0 passed; 0 failed; 0 ignored\ntest result: ok. 2 passed; 0 failed; 0 ignored\ntest result: ok. 0 passed; 0 failed; 0 ignored\n'
                [[ "$DEOS_CI_STUB_SELECTION" != later-failure ]] || exit 42 ;;
            failed) exit 41 ;;
            *) printf 'test result: ok. 1 passed; 0 failed; 0 ignored\n' ;;
        esac
    fi
fi
STUB
    chmod +x "$fixture/cargo"
    local command selection
    local -a feature_args=() actual=() expected=() discovery=()
    # A filter may span several harnesses. Preserve Cargo failures even after a passing one.
    reset_test_args
    parse_args --only tests --test-filter matched
    run_primary_checks
    local status output
    for selection in empty skipped failed later-failure mixed; do
        status=0
        output="$(PATH="$fixture:$PATH" DEOS_CI_STUB_SELECTION="$selection" \
            DEOS_CI_STUB_EXECUTION="$fixture/filtered" bash -c "$captured_command" 2>&1)" || status=$?
        case "$selection" in
            empty|skipped) [[ "$status" == 1 && "$output" == *'No passing test for filter'* ]] || exit 1 ;;
            failed) [[ "$status" == 41 ]] || exit 1 ;;
            later-failure) [[ "$status" == 42 ]] || exit 1 ;;
            mixed) [[ "$status" == 0 && "$(grep -c '^test result:' <<<"$output")" == 3 ]] || exit 1 ;;
        esac
    done
    for features in '' 'runtime-benchmarks,deos-runtime/try-runtime'; do
        reset_test_args
        feature_args=(--default-features)
        expected=(test --locked)
        if [[ -n "$features" ]]; then
            feature_args=(--features "$features")
            expected+=(--features "$features")
        fi
        parse_args --only tests --package deos-runtime --test-filter "$profile" --ignored "${feature_args[@]}"
        run_primary_checks
        command="$captured_command"
        expected+=(--package deos-runtime "$profile" -- --ignored --exact)
        for selection in missing duplicate failed one; do
            rm -f "$fixture/executed" "$fixture/discovered"
            if PATH="$fixture:$PATH" DEOS_CI_STUB_SELECTION="$selection" DEOS_CI_STUB_NAME="$profile" \
                DEOS_CI_STUB_DISCOVERY="$fixture/discovered" DEOS_CI_STUB_EXECUTION="$fixture/executed" \
                bash -c "$command" >/dev/null 2>&1; then
                [[ "$selection" == one ]] || { log_error "Ignored selection accepted $selection"; exit 1; }
            else
                [[ "$selection" != one ]] || { log_error 'Valid ignored selection refused'; exit 1; }
            fi
            mapfile -t discovery <"$fixture/discovered"
            [[ "${discovery[*]}" == "${expected[*]} --list" && "${#discovery[@]}" == "$((${#expected[@]} + 1))" ]] || exit 1
            if [[ "$selection" == one ]]; then
                mapfile -t actual <"$fixture/executed"
                [[ "${actual[*]}" == "${expected[*]} --nocapture" && "${#actual[@]}" == "$((${#expected[@]} + 1))" ]] || exit 1
            else
                [[ ! -e "$fixture/executed" ]] || { log_error 'Refused discovery dispatched a test'; exit 1; }
            fi
        done
    done
    reset_test_args
    parse_args --only check --package pallet-deos-oracle --no-default-features
    run_additional_checks
    PATH="$fixture:$PATH" DEOS_CI_STUB_EXECUTION="$fixture/no-default-checked" \
        bash -c "$captured_command" >/dev/null 2>&1
    mapfile -t actual <"$fixture/no-default-checked"
    expected=(check --locked --no-default-features --package pallet-deos-oracle --quiet)
    [[ "${actual[*]}" == "${expected[*]}" && "${#actual[@]}" == "${#expected[@]}" ]] || exit 1
    local manifest="$fixture/source with 'quotes' \$(printf unsafe)/Cargo.toml" quoted_manifest
    mkdir -p -- "${manifest%/*}"
    printf '[package]\nname = "fixture"\nversion = "0.0.0"\n' >"$manifest"
    printf -v quoted_manifest '%q' "$manifest"
    local check_prefix="cd '$TEMPLATE_DIR' && cargo check --locked --no-default-features --package 'pallet-deos-actors'"
    expect_command "$check_prefix --manifest-path $quoted_manifest --target 'wasm32v1-none' --quiet" \
        --manifest-path "$manifest" --target wasm32v1-none --no-default-features --package pallet-deos-actors --only check
    local archived_command="$captured_command"
    (
        cd "$fixture"
        expect_command "$check_prefix --manifest-path $quoted_manifest --target 'wasm32v1-none' --quiet" \
            --only check --package pallet-deos-actors --target wasm32v1-none --no-default-features --manifest-path "${manifest#"$fixture/"}"
    )
    expect_command "$check_prefix --manifest-path $quoted_manifest --quiet" \
        --only check --package pallet-deos-actors --manifest-path "$manifest" --no-default-features
    expect_command "cd '$TEMPLATE_DIR' && cargo check --locked  --package 'pallet-deos-actors' --target 'wasm32v1-none' --quiet" \
        --target wasm32v1-none --only check --package pallet-deos-actors --default-features
    expect_command "cargo test --locked   --package 'fixture' --manifest-path $quoted_manifest 'admission_'" \
        --only tests --package fixture --manifest-path "$manifest" --test-filter admission_
    local archived_test_command="$captured_command"
    expect_command "cargo clippy --all-targets --all-features --locked --package 'fixture' --manifest-path $quoted_manifest --quiet -- -D warnings" \
        --only clippy --package fixture --manifest-path "$manifest"
    local archived_clippy_command="$captured_command"
    expect_command "cargo doc --locked  --package 'fixture' --manifest-path $quoted_manifest --no-deps" \
        --only docs --package fixture --manifest-path "$manifest"
    local archived_docs_command="$captured_command"
    (
        cd "$fixture"
        expect_command "cargo test --locked --release  --package 'fixture' --manifest-path $quoted_manifest --test 'admission'" \
            --only tests --package fixture --release --manifest-path "${manifest#"$fixture/"}" --test-target admission
    )
    local value
    for option in --manifest-path --target; do
        value=wasm32v1-none
        [[ "$option" != --manifest-path ]] || value="$manifest"
        expect_refusal --only check --package pallet-deos-actors "$option"
        expect_refusal --only check --package pallet-deos-actors "$option" ''
        expect_refusal --only check --package pallet-deos-actors "$option" "$value" "$option" "$value"
        expect_refusal --only check "$option" "$value"
        expect_refusal "$option" "$value" --only check
        expect_refusal --package pallet-deos-actors "$option" "$value"
        for check in tests clippy docs format; do
            [[ "$option" != --manifest-path || "$check" == format ]] || continue
            expect_refusal --only "$check" --package pallet-deos-actors "$option" "$value"
            expect_refusal "$option" "$value" --package pallet-deos-actors --only "$check"
        done
    done
    local control_manifest="$fixture/"$'control\npath'"/Cargo.toml"
    mkdir -p -- "${control_manifest%/*}"
    printf '[package]\n' >"$control_manifest"
    (
        cd "${control_manifest%/*}"
        expect_refusal --only check --package pallet-deos-actors --manifest-path Cargo.toml
    )
    for value in "$fixture/missing/Cargo.toml" "$fixture" "$fixture/cargo" "$control_manifest"; do
        expect_refusal --only check --package pallet-deos-actors --manifest-path "$value"
    done
    for value in '-flag' '../target.json' 'wasm32v1-none.json' 'wasm32v1-none x' 'wasm32v1-none;true' $'wasm32v1-none\n'; do
        expect_refusal --only check --package pallet-deos-actors --target "$value"
    done
    PATH="$fixture:$PATH" DEOS_CI_STUB_EXECUTION="$fixture/archived-target-checked" \
        bash -c "$archived_command" >/dev/null 2>&1
    mapfile -t actual <"$fixture/archived-target-checked"
    expected=(check --locked --no-default-features --package pallet-deos-actors --manifest-path "$manifest" --target wasm32v1-none --quiet)
    [[ "${actual[*]}" == "${expected[*]}" && "${#actual[@]}" == "${#expected[@]}" ]] || exit 1
    PATH="$fixture:$PATH" DEOS_CI_STUB_EXECUTION="$fixture/archived-manifest-test" \
        bash -c "$archived_test_command" >/dev/null 2>&1
    mapfile -t actual <"$fixture/archived-manifest-test"
    expected=(test --locked --package fixture --manifest-path "$manifest" admission_)
    [[ "${actual[*]}" == "${expected[*]}" && "${#actual[@]}" == "${#expected[@]}" ]] || exit 1
    PATH="$fixture:$PATH" DEOS_CI_STUB_EXECUTION="$fixture/independent-clippy" \
        bash -c "$archived_clippy_command" >/dev/null 2>&1
    mapfile -t actual <"$fixture/independent-clippy"
    expected=(clippy --all-targets --all-features --locked --package fixture --manifest-path "$manifest" --quiet -- -D warnings)
    [[ "${actual[*]}" == "${expected[*]}" && "${#actual[@]}" == "${#expected[@]}" ]] || exit 1
    PATH="$fixture:$PATH" DEOS_CI_STUB_EXECUTION="$fixture/independent-docs" \
        bash -c "$archived_docs_command" >/dev/null 2>&1
    mapfile -t actual <"$fixture/independent-docs"
    expected=(doc --locked --package fixture --manifest-path "$manifest" --no-deps)
    [[ "${actual[*]}" == "${expected[*]}" && "${#actual[@]}" == "${#expected[@]}" ]] || exit 1
    log_success "Local CI self-test passed (build-output-independent summary, step lifecycle, feature/manifest/target/example modes, private check/test/clippy/docs argv, exact ignored discovery/execution and refusals; no real Cargo)"
)

main() {
    parse_args "$@"
    if (( SELF_TEST == 1 )); then
        self_test
        return
    fi
    phase_banner "DEOS local CI workflow"
    check_prerequisites
    run_primary_checks
    run_additional_checks
    print_summary
}

run_entrypoint() {
    if [[ "${1:-}" == "--internal" ]]; then
        shift
        main "$@"
        return
    fi
    local arg
    for arg in "$@"; do
        if [[ "$arg" == "-h" || "$arg" == "--help" ]]; then
            main "$@"
            return
        fi
    done
    local script_path
    script_path="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/$(basename "${BASH_SOURCE[0]}")"
    run_command_step "DEOS local CI" "" "$script_path" --internal "$@"
}

if [[ "${BASH_SOURCE[0]}" == "${0}" ]]; then
    run_entrypoint "$@"
fi
