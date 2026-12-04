#!/usr/bin/env bash
# Run only on the synthetic fixture, in a fresh writable output directory.
set -euo pipefail
export LC_ALL=C
src=$(cd "$(dirname "$0")" && pwd)
: "${RUSTC:?Set RUSTC to the absolute path of the pinned rustc}"
[[ $RUSTC = /* && $# == 1 && -d $1 ]]
cd "$1"
[[ -z $(ls -A .) ]]
hash() { sha256sum "$1" | cut -d' ' -f1; }
commands=$PWD/commands.txt
run() { { printf 'cwd=%q ' "$PWD"; printf '%q ' "$@"; printf '\n'; } >>"$commands"; "$@"; }
for variant in first second; do
    args=(-O2 -fPIC "-DFIXTURE_NAME=${variant}_value")
    if [[ $variant == second ]]; then args+=(-DFIXTURE_VALUE=13); fi
    # Both invocations consume the same saved preprocessing options.
    printf '%s\n' "${args[@]}" >"$variant.rsp"
    run /usr/bin/cc "@$variant.rsp" -save-temps=obj -c "$src/input.c" -o "$variant.o"
    run /usr/bin/cc "@$variant.rsp" -E -dM "$src/input.c" -o "$variant.macros"
    expected=7; if [[ $variant == second ]]; then expected=13; fi
    grep -Fx "#define FIXTURE_VALUE $expected" "$variant.macros" >/dev/null
    grep -Fx "int ${variant}_value(void) { return $expected; }" "$variant.i" >/dev/null
done
run /usr/bin/ar crsD libinputs.a first.o second.o
for variant in first second; do
    /usr/bin/ar p libinputs.a "$variant.o" | cmp - "$variant.o"
done
for variant in first second; do
    mkdir "$variant"; pushd "$variant" >/dev/null
    args=(); other=second; expected=7
    if [[ $variant == second ]]; then args+=(--cfg second); other=first; expected=13; fi
    run "$RUSTC" --edition=2021 --crate-name bridge --crate-type=rlib -C opt-level=3 -A dead_code \
        "${args[@]}" -L native=.. "$src/bridge.rs" -o libbridge.rlib
    for member in first.o second.o; do
        /usr/bin/ar p libbridge.rlib "$member" | cmp - "../$member"
    done
    run "$RUSTC" --edition=2021 -C opt-level=3 --extern bridge=libbridge.rlib \
        -C link-arg=-Wl,--why-extract=extracted.tsv -C link-arg=-Wl,-Map=fixture.map \
        "$src/main.rs" -o fixture
    # Both objects exist in the rlib, but only the referenced one may be taken.
    awk -F '\t' -v member="$PWD/libbridge.rlib($variant.o)" -v sym="${variant}_value" \
        '$2 == member && $3 == sym {n++} END {exit n!=1}' extracted.tsv
    test -s fixture.map
    if grep -Fq "libbridge.rlib($other.o)" extracted.tsv; then exit 1; fi
    /usr/bin/nm --defined-only fixture >symbols.txt
    grep -Eq " [Tt] ${variant}_value$" symbols.txt
    if grep -Eq " [Tt] ${other}_value$" symbols.txt; then exit 1; fi
    [[ $(./fixture) == "$expected" ]]
    printf '%s: value=%s object=%s rlib=%s elf=%s\n' "$variant" "$expected" \
        "$(hash "../$variant.o")" "$(hash libbridge.rlib)" "$(hash fixture)"
    popd >/dev/null
done
printf 'archive=%s\n' "$(hash libinputs.a)"
