#!/usr/bin/env bash
set -euo pipefail
export HOME=/work/home CARGO_HOME=/work/cargo PATH=/tc/bin:/usr/bin:/bin LC_ALL=C TZ=UTC
grep '^Cap' /proc/self/status >/work/caps
[[ $(grep -Ec '^Cap(Inh|Prm|Eff|Bnd|Amb):[[:space:]]+0+$' /work/caps) == 5 ]]
mkdir /work/{home,cargo,project,tools,log}
cd /work/project
cp /fixture/{Cargo.toml,Cargo.lock,build.rs,main.rs,bridge.rs,sample.c,unused.c,bonus.S} .
for role in cc cc1 as ar link-driver collect2 ld.lld; do
    printf '#!/bin/sh\nexec /node /fixture/observe.mjs %s "$@"\n' "$role" >/work/tools/"$role"
    chmod 755 /work/tools/"$role"
done
export CC_x86_64_unknown_linux_gnu=/work/tools/cc AR_x86_64_unknown_linux_gnu=/work/tools/ar
export CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER=/work/tools/link-driver CARGO_BUILD_JOBS=4
export CARGO_TARGET_DIR=/work/target
cargo build --config 'source.crates-io.replace-with="fixture"' --config 'source.fixture.directory="/vendor"' \
    --target x86_64-unknown-linux-gnu --frozen --release --message-format=json >/work/cargo.jsonl 2>/work/cargo.stderr
/work/target/x86_64-unknown-linux-gnu/release/sample >/work/value
