#!/usr/bin/env bash

set -euo pipefail
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
SKILL_DIR="$(cd "$SCRIPT_DIR/.." && pwd -P)"
PROJECT_ROOT="$(cd "$SKILL_DIR/../../.." && pwd -P)"
export DEOS_PROJECT_ROOT="$PROJECT_ROOT"
export DEOS_BINARY_DIR="$PROJECT_ROOT/bin"
source "$PROJECT_ROOT/scripts/_common.sh"

MODE="generate"

usage() {
    cat <<'EOF'
Usage: weight-delta-ledger.sh [--check | --self-test]

Generates or verifies the candidate production Weight delta ledger against the previous release.

Options:
  --check           Fail when the committed ledger differs from current weights
  --self-test       Check release selection, inventory and formula comparisons offline
  -h, --help        Show this help message

Inputs:
  Workspace version, preceding release in CHANGELOG.md, its local Git tag and
  all Rust sources in template/runtime/src/weights.

Outputs:
  .agents/skills/release-assurance/evidence/runtime-weight-delta-ledger.md

Side effects:
  Generate mode replaces only the ledger. Both checks are read-only.
EOF
}

parse_args() {
    if [[ $# -gt 1 ]]; then
        usage
        exit 1
    fi
    case "${1:-}" in
        "") ;;
        --check) MODE="check" ;;
        --self-test) MODE="self-test" ;;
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
}

main() {
    parse_args "$@"
    require_commands git node
    local -a args=()
    [[ "$MODE" == "generate" ]] || args+=("--$MODE")
    node "$SCRIPT_DIR/generate-weight-delta-ledger.mjs" "${args[@]}"
}

main "$@"
