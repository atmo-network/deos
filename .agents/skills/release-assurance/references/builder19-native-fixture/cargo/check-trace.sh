#!/usr/bin/env bash
# Check one Cargo arm's captured tool calls; fixture names/argv are fixed, not a generic rsp parser.
set -euo pipefail
dir=$1; lib=$2; elf=$3
has() { grep -zFxq -- "$2" "$1/argv"; }
hits=0
for member in first second; do
    c=0; a=0
    for log in /out/log/cc.*; do
        grep -zFxq "$dir" "$log/cwd" && has "$log" "$member.o" || continue
        has "$log" '@cc.rsp' && has "$log" -c && has "$log" -save-temps=obj || exit 1
        { printf '%s\n' -O2 -fPIC "-DFIXTURE_NAME=${member}_value"; [[ $member == first ]] || echo -DFIXTURE_VALUE=13; } | cmp - "$log/1.rsp"
        ((c+=1))
    done
    for log in /out/log/as.*; do
        grep -zFxq "$dir" "$log/cwd" && has "$log" "$member.s" && has "$log" "$member.o" || continue
        ((a+=1))
    done
    [[ $c == 1 && $a == 1 ]]
done
for log in /out/log/ar.*; do
    grep -zFxq "$dir" "$log/cwd" || continue
    has "$log" @ar.rsp
    printf '%s\n' crsD libinputs.a first.o second.o | cmp - "$log/1.rsp"
    ((hits+=1))
done
[[ $hits == 1 ]]; hits=0
for log in /out/log/link-driver.*; do
    has "$log" "-Wl,@$dir/link.rsp" || continue
    files=("$log"/*.rsp); [[ ${#files[@]} == 1 ]]; cmp "$dir/link.rsp" "${files[0]}"; ((hits+=1))
done
[[ $hits == 1 ]]; hits=0
for file in /out/log/ld.lld.*/*.rsp; do
    grep -Fxq -- "--why-extract=$dir/extracted.tsv" "$file" || continue
    grep -Fxq -- "$lib" "$file"
    # The driver-generated response file included the link output later exposed by Cargo.
    output=$(awk '$0=="-o" {getline; print}' "$file"); cmp "$output" "$elf"
    [[ $output != "$elf" && $output == "${elf%/*}"/deps/sample-* ]]
    ((hits+=1))
done
[[ $hits == 1 ]]
