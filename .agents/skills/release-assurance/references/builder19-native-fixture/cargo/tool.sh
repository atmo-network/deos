#!/usr/bin/env bash
# Explicit fixture-only tool dispatch; never place these shims on a normal PATH.
set -euo pipefail
tool=${0##*/}
case $tool in
    cc|link-driver) cmd=(/usr/bin/cc -B/out/tools/); [[ $tool != link-driver ]] || cmd+=(-fuse-ld=lld);;
    as|ar) cmd=("/usr/bin/$tool");;
    ld.lld) cmd=(/tc/lib/rustlib/x86_64-unknown-linux-gnu/bin/rust-lld -flavor gnu);;
    *) exit 2;;
esac
log=$(mktemp -d "/out/log/$tool.XXXXXX")
printf '%s\0' "$PWD" >"$log/cwd"
printf '%s\0' "${cmd[@]}" "$@" >"$log/argv"
sha256sum "${cmd[0]}" >"$log/tool.sha256"
i=0
for arg in "$@"; do
    ((i+=1))
    case $arg in @*) file=${arg#@};; -Wl,@*) file=${arg#-Wl,@};; *) continue;; esac
    cp -- "$file" "$log/$i.rsp"
done
exec "${cmd[@]}" "$@"
