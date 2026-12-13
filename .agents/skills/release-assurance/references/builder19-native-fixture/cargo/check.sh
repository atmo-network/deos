#!/usr/bin/env bash
# Isolated fixture container only: /tc pinned toolchain, /fixture read-only, empty /out.
set -euo pipefail
[[ -d /out && -z $(ls -A /out) && -x /tc/bin/cargo ]]
mkdir /out/{project,log,tools,home,cargo}
cd /out/project
cp /fixture/{bridge.rs,main.rs,input.c} /fixture/cargo/build.rs .
cp /fixture/cargo/fixture.toml Cargo.toml
for tool in cc as ar link-driver ld.lld; do install -m755 /fixture/cargo/tool.sh "/out/tools/$tool"; done
export LC_ALL=C HOME=/out/home CARGO_HOME=/out/cargo PATH=/out/tools:/tc/bin:/usr/bin:/bin
export CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER=/out/tools/link-driver
cargo generate-lockfile --offline
for arm in first second; do
    export CARGO_TARGET_DIR=/out/$arm
    flags=(); expected=7; other=second
    if [[ $arm == second ]]; then flags+=(--features second); expected=13; other=first; fi
    cargo build --frozen --release --target x86_64-unknown-linux-gnu "${flags[@]}"
    release="$CARGO_TARGET_DIR/x86_64-unknown-linux-gnu/release"
    dirs=("$release"/build/native-fixture-*/out); [[ ${#dirs[@]} == 1 ]]; dir=${dirs[0]}
    libs=("$release"/deps/libbridge-*.rlib); [[ ${#libs[@]} == 1 ]]; lib=${libs[0]}
    for member in first second; do
        value=7; [[ $member == first ]] || value=13
        grep -Fx "#define FIXTURE_VALUE $value" "$dir/$member.macros"
        grep -Fx "int ${member}_value(void) { return $value; }" "$dir/$member.i"
        for a in "$dir/libinputs.a" "$lib"; do /usr/bin/ar p "$a" "$member.o" | cmp - "$dir/$member.o"; done
    done
    awk -F '\t' -v member="$lib($arm.o)" -v sym="${arm}_value" '$2 == member && $3 == sym {n++} END {exit n!=1}' "$dir/extracted.tsv"
    if grep -Fq "${lib##*/}($other.o)" "$dir/extracted.tsv"; then exit 1; fi
    nm --defined-only "$release/sample" >"$dir/symbols"
    grep -Eq " [Tt] ${arm}_value$" "$dir/symbols"
    if grep -Eq " [Tt] ${other}_value$" "$dir/symbols"; then exit 1; fi
    [[ $("$release/sample") == "$expected" && -s $dir/fixture.map && ! -e $dir/cc.rsp && ! -e $dir/ar.rsp ]]
    bash /fixture/cargo/check-trace.sh "$dir" "$lib" "$release/sample"
    sha256sum "$dir/libinputs.a" "$lib" "$release/sample"
done
