#!/usr/bin/env bash

set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/_common.sh"

usage() {
    cat <<'EOF'
Usage: audit-script-entrypoints.sh [OPTIONS]

Checks repository shell/Node entrypoints for syntax validity, --help availability,
independent human-callable atomic-script contracts, executable inventory
coverage, shared shell-step status propagation, GitHub-to-root automation
placement, skill ownership/DAG boundaries, and compact metadata shape. Root
audit commands must be public Framework inputs. Private audits belong to alignment.

Options:
  -h, --help        Show this help message

Scope:
  root scripts/*.sh except _common.sh
  web-client/scripts/*.mjs
  .agents/skills/*/scripts/*.sh except _common.sh
  .agents/skills/*/SKILL.md frontmatter description lines
EOF
}

parse_args() {
    while [[ $# -gt 0 ]]; do
        case "$1" in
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
}

check_prerequisites() {
    phase_banner "Step 1: Prerequisites"
    require_directory "$ROOT_SCRIPT_DIR" "Root scripts directory"
    require_directory "$SCRIPT_DIR" "Alignment skill scripts directory"
    require_commands bash find sort basename node awk grep cut
    log_success "Prerequisites checked"
}

audit_shell_entrypoints() {
    local script
    while IFS= read -r script; do
        if [[ "$(basename "$script")" == "_common.sh" ]]; then
            continue
        fi

        if [[ "$DEOS_VERBOSE" == "1" ]]; then
            log_info "Checking ${script#$PROJECT_ROOT/}"
        fi
        if ! bash -n "$script"; then
            log_error "Syntax check failed: $script"
            AUDIT_FAILURES=$((AUDIT_FAILURES + 1))
            continue
        fi

        if ! bash "$script" --help >/dev/null; then
            log_error "--help failed: $script"
            AUDIT_FAILURES=$((AUDIT_FAILURES + 1))
        fi
    done < <(
        {
            find "$ROOT_SCRIPT_DIR" -maxdepth 1 -type f -name '*.sh'
            if [[ -d "$PROJECT_ROOT/.agents/skills" ]]; then
                find "$PROJECT_ROOT/.agents/skills" -path '*/scripts/*.sh' -type f
            fi
        } | sort -u
    )
}

audit_node_entrypoints() {
    local script
    if [[ ! -d "$PROJECT_ROOT/web-client/scripts" ]]; then
        return
    fi
    while IFS= read -r script; do
        if [[ "$DEOS_VERBOSE" == "1" ]]; then
            log_info "Checking ${script#$PROJECT_ROOT/}"
        fi
        if ! node --check "$script" >/dev/null; then
            log_error "Syntax check failed: $script"
            AUDIT_FAILURES=$((AUDIT_FAILURES + 1))
            continue
        fi

        if ! node "$script" --help >/dev/null; then
            log_error "--help failed: $script"
            AUDIT_FAILURES=$((AUDIT_FAILURES + 1))
        fi
    done < <(find "$PROJECT_ROOT/web-client/scripts" -maxdepth 1 -type f -name '*.mjs' | sort)
}

audit_required_local_script_entrypoints() {
    local name script
    while IFS= read -r name; do
        script="$ROOT_SCRIPT_DIR/$name"
        if [[ ! -x "$script" ]]; then
            log_error "require_local_script target is missing or not executable: $name"
            AUDIT_FAILURES=$((AUDIT_FAILURES + 1))
            continue
        fi
        if [[ "$name" == *.mjs ]]; then
            if ! node --check "$script" >/dev/null || ! node "$script" --help >/dev/null; then
                log_error "Required Node entrypoint syntax/help failed: $name"
                AUDIT_FAILURES=$((AUDIT_FAILURES + 1))
            fi
        fi
    done < <(grep -hEo 'require_local_script "[A-Za-z0-9._-]+"' "$ROOT_SCRIPT_DIR"/*.sh | cut -d'"' -f2 | sort -u)
}

audit_atomic_script_independence() {
    local atom other heading help_output
    local atoms=("$ROOT_SCRIPT_DIR"/[0-9][0-9]-*.sh)
    for atom in "${atoms[@]}"; do
        if ! help_output="$(cd /tmp && bash "$atom" --help)"; then
            log_error "Atomic script help must work outside the repository cwd: ${atom#$PROJECT_ROOT/}"
            AUDIT_FAILURES=$((AUDIT_FAILURES + 1))
            continue
        fi
        for heading in Inputs Outputs "Side effects"; do
            if ! grep -q "^${heading}:" <<<"$help_output"; then
                log_error "Atomic script help lacks '${heading}': ${atom#$PROJECT_ROOT/}"
                AUDIT_FAILURES=$((AUDIT_FAILURES + 1))
            fi
        done
        for other in "${atoms[@]}"; do
            [[ "$atom" == "$other" ]] && continue
            if grep -Fq "$(basename "$other")" "$atom"; then
                log_error "Atomic script references another numbered script: ${atom#$PROJECT_ROOT/} -> $(basename "$other")"
                AUDIT_FAILURES=$((AUDIT_FAILURES + 1))
            fi
        done
    done
}

audit_shell_step_status_propagation() {
    local output
    local status
    if output="$(run_shell_step "Expected failure probe" "" "exit 23" 2>&1)"; then
        log_error "run_shell_step converted a failing command into success"
        AUDIT_FAILURES=$((AUDIT_FAILURES + 1))
        return
    else
        status=$?
    fi
    if [[ "$status" -ne 23 ]]; then
        log_error "run_shell_step returned status $status instead of the command status 23"
        printf '%s\n' "$output"
        AUDIT_FAILURES=$((AUDIT_FAILURES + 1))
    fi
    if ! run_shell_step "Expected success probe" "" "exit 0" >/dev/null; then
        log_error "run_shell_step rejected a successful command"
        AUDIT_FAILURES=$((AUDIT_FAILURES + 1))
    fi
}

audit_shared_script_placement() {
    local matches=""
    if [[ -d "$PROJECT_ROOT/.github/workflows" ]]; then
        matches="$(grep -R -n -E '\.agents/skills/[^/]+/scripts/' "$PROJECT_ROOT/.github/workflows" || true)"
    fi
    if [[ -n "$matches" ]]; then
        log_error "GitHub workflows must invoke shared implementations from root scripts/, not skill-local scripts"
        printf '%s\n' "$matches"
        AUDIT_FAILURES=$((AUDIT_FAILURES + 1))
    fi
}

audit_root_script_inventory() {
    local readme="$ROOT_SCRIPT_DIR/README.md"
    local required script basename entry
    if ! required="$(node "$ROOT_SCRIPT_DIR/framework-contents.mjs" --script-inputs)"; then
        log_error "Cannot read the Framework script inventory"
        AUDIT_FAILURES=$((AUDIT_FAILURES + 1))
        return
    fi
    while IFS= read -r script; do
        basename="$(basename "$script")"
        if grep -Fxq "scripts/$basename" <<< "$required"; then
            entry="[$basename](./$basename)"
        elif [[ "$basename" == audit-* ]]; then
            log_error "Private audit belongs under alignment: $basename"
            AUDIT_FAILURES=$((AUDIT_FAILURES + 1))
            continue
        else
            entry="\`$basename\` (full checkout)"
        fi
        if ! grep -Fq "$entry" "$readme"; then
            log_error "Missing or misclassified scripts/README.md entry: $entry"
            AUDIT_FAILURES=$((AUDIT_FAILURES + 1))
        fi
    done < <(find "$ROOT_SCRIPT_DIR" -maxdepth 1 -type f -name '*.sh' | sort)
}

audit_skill_script_ownership() {
    local script skill_dir skill_name skill_file
    while IFS= read -r script; do
        skill_dir="${script%%/scripts/*}"
        skill_name="$(basename "$skill_dir")"
        skill_file="$skill_dir/SKILL.md"
        if [[ ! -f "$skill_file" ]]; then
            log_error "Skill-local executable has no owning SKILL.md: ${script#$PROJECT_ROOT/}"
            AUDIT_FAILURES=$((AUDIT_FAILURES + 1))
            continue
        fi
        if ! grep -Fq "| \`$skill_name\` |" "$PROJECT_ROOT/.agents/skills/README.md"; then
            log_error "Skill-local executable owner is absent from the project skill graph: $skill_name"
            AUDIT_FAILURES=$((AUDIT_FAILURES + 1))
        fi
    done < <(find "$PROJECT_ROOT/.agents/skills" -path '*/scripts/*' -type f \( -name '*.sh' -o -name '*.mjs' \) | sort)

    local owner reference referenced_owner file
    while IFS= read -r file; do
        if [[ "$file" == */SKILL.md ]]; then
            owner="$(basename "$(dirname "$file")")"
        else
            owner="$(basename "$(dirname "$(dirname "$file")")")"
        fi
        while IFS= read -r reference; do
            referenced_owner="$(cut -d/ -f3 <<<"$reference")"
            if [[ "$referenced_owner" != "$owner" ]]; then
                log_error "Skill must not reference sibling script internals: ${file#$PROJECT_ROOT/} -> $reference"
                AUDIT_FAILURES=$((AUDIT_FAILURES + 1))
            fi
        done < <(grep -Eo '\.agents/skills/[A-Za-z0-9_-]+/scripts/' "$file" | sort -u || true)
    done < <(find "$PROJECT_ROOT/.agents/skills" -type f \( -name 'SKILL.md' -o -path '*/scripts/*.sh' -o -path '*/scripts/*.mjs' \) | sort)
}

audit_skill_metadata_descriptions() {
    local skill_file
    local matches=""
    if [[ ! -d "$PROJECT_ROOT/.agents/skills" ]]; then
        return
    fi
    while IFS= read -r skill_file; do
        local file_matches declared_name directory_name
        declared_name="$(awk -F': *' '/^name:/ { print $2; exit }' "$skill_file")"
        directory_name="$(basename "$(dirname "$skill_file")")"
        if [[ "$declared_name" != "$directory_name" ]]; then
            log_error "Skill name must match its owning directory: ${skill_file#$PROJECT_ROOT/} declares '$declared_name'"
            AUDIT_FAILURES=$((AUDIT_FAILURES + 1))
        fi
        file_matches="$(awk -v file="$skill_file" '
            NR == 1 && $0 == "---" { in_frontmatter = 1; next }
            in_frontmatter && $0 == "---" { exit }
            in_frontmatter && /^description:[^:]*:/ {
                print file ":" NR ":" $0
            }
        ' "$skill_file")"
        if [[ -n "$file_matches" ]]; then
            matches+="$file_matches"$'\n'
        fi
    done < <(find "$PROJECT_ROOT/.agents/skills" -name SKILL.md -type f | sort)
    if [[ -n "$matches" ]]; then
        log_error "Skill description metadata must not contain extra value-side colons"
        printf '%s' "$matches"
        AUDIT_FAILURES=$((AUDIT_FAILURES + 1))
    fi
}

audit_entrypoints() {
    phase_banner "Step 2: Script entrypoints"

    AUDIT_FAILURES=0
    audit_shell_entrypoints
    audit_node_entrypoints
    audit_required_local_script_entrypoints
    audit_atomic_script_independence
    audit_shell_step_status_propagation
    audit_shared_script_placement
    audit_root_script_inventory
    audit_skill_script_ownership
    audit_skill_metadata_descriptions

    if [[ "$AUDIT_FAILURES" -gt 0 ]]; then
        log_error "Script entrypoint audit failed with $AUDIT_FAILURES failure(s)"
        exit 1
    fi

    log_success "All script entrypoints passed"
}

main() {
    parse_args "$@"
    phase_banner "DEOS script entrypoint audit"
    check_prerequisites
    audit_entrypoints
}

if [[ "${BASH_SOURCE[0]}" == "${0}" ]]; then
    main "$@"
fi
