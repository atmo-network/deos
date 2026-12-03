#!/usr/bin/env bash
set -euo pipefail

usage() {
  printf '%s\n' 'Usage: check-wasm-genesis.sh CANDIDATE_WASM NEW_OUTPUT_DIRECTORY' \
    'Checks the pinned, ordinary controlled relay guest built from 34194142, not fast-runtime or stock.' \
    'Offline diagnostic: applies the same reference scheduler setting to the paired Rococo-local inputs,' \
    'exports both to raw storage with the verified relay CLI and checks exact :code, empty DMP and state parity.' \
    'Stores the candidate raw spec and diagnostic receipt only on success. No node is launched; no para is onboarded.'
}
case ${1:-} in -h|--help) usage; exit 0;; esac
[[ $# == 2 && -f $1 && ! -e $2 && ! -L $2 ]] || { usage >&2; exit 2; }
repo=$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)
wasm=$(realpath "$1"); output=$(realpath -m "$2")
[[ -d $(dirname "$output") ]] || { echo 'Missing output parent' >&2; exit 2; }
source "$repo/template/tools/deos-bounded-dmp/_profile.sh"
sha=$profile_wasm_sha
printf '%s  %s\n' "$sha" "$wasm" | sha256sum --check
bin=${DEOS_BINARY_DIR:-$repo/bin}/polkadot
"$repo/scripts/01-download-binaries.sh" --check --only polkadot >/dev/null
work=$(mktemp -d); trap 'rm -rf -- "$work"' EXIT
"$bin" export-chain-spec --chain rococo-local --output "$work/origin.json"
node --input-type=module - "$work" "$wasm" <<'JS'
import fs from 'node:fs'; import assert from 'node:assert/strict';
const [dir,file]=process.argv.slice(2), spec=JSON.parse(fs.readFileSync(`${dir}/origin.json`));
assert.equal(spec.id,'rococo_local_testnet');const genesis=spec.genesis.runtimeGenesis;
assert.deepEqual(Object.keys(genesis).sort(),['code','patch']);
assert.equal(genesis.patch.configuration.config.max_downward_message_size,1048576);
assert.equal(genesis.patch.configuration.config.scheduler_params.max_validators_per_core,1);
genesis.patch.configuration.config.scheduler_params.max_validators_per_core=2;
fs.writeFileSync(`${dir}/control.json`,JSON.stringify(spec));
spec.id='deos-bounded-dmp';spec.name='DEOS bounded DMP (diagnostic)';
const code='0x'+fs.readFileSync(file).toString('hex');assert.notEqual(code,genesis.code);genesis.code=code;
fs.writeFileSync(`${dir}/candidate.json`,JSON.stringify(spec));
JS
for name in control candidate; do
  "$bin" export-chain-spec --chain "$work/$name.json" --raw --output "$work/$name.raw.json"
done
node --input-type=module - "$work" "$wasm" "$bin" "$sha" <<'JS'
import assert from 'node:assert/strict'; import fs from 'node:fs'; import {createHash} from 'node:crypto';
const [dir,wasm,cli,expected]=process.argv.slice(2), read=f=>fs.readFileSync(f), load=f=>JSON.parse(read(`${dir}/${f}`)), sha=x=>createHash('sha256').update(x).digest('hex');
const control=load('control.raw.json'),candidate=load('candidate.raw.json');assert.equal(candidate.id,'deos-bounded-dmp');
const code='0x3a636f6465',prefix='0x63f78c98723ddc9073523ef3beefda0c';
const {top,childrenDefault}=candidate.genesis.raw;assert.deepEqual(childrenDefault,{});
const guest=read(wasm);assert.equal(sha(guest),expected);assert.equal(top[code],'0x'+guest.toString('hex'));
// Paras::Heads (Twox64Concat of SCALE u32); para 2000 is not onboarded in this control.
const paraHeads='0xcd710b30bd2eab0352ddcc26417aa1941b3c252fcb29d88eff4f3de5de4476c3';
assert(!Object.keys(top).some(k=>k.startsWith(paraHeads)&&k.endsWith('d0070000')));
assert.equal(control.genesis.raw.top[code],load('control.json').genesis.runtimeGenesis.code);
assert.deepEqual(Object.entries(top).filter(([k])=>k.startsWith(prefix)),[[prefix+'4e7b9012096b41c4eb3aaf947f6ea429','0x0100']]);
// Compare newly generated storage, not a raw spec with a substituted :code afterwards.
const entries=Object.keys(top).length;delete top[code];delete control.genesis.raw.top[code];assert.deepEqual(candidate.genesis.raw,control.genesis.raw);
const receipt={profile:candidate.id,scope:'diagnostic relay genesis; no parachain onboarding or block replay',relayCliSha256:sha(read(cli)),codeBytes:guest.length,codeSha256:sha(guest),rawFileSha256:sha(read(`${dir}/candidate.raw.json`)),topEntries:entries,nonCodeEntriesMatching:entries-1,pendingDmp:0};
fs.writeFileSync(`${dir}/receipt.json`,JSON.stringify(receipt,null,2)+'\n');console.log(JSON.stringify(receipt));
JS
mkdir -- "$output"
cp -- "$work/candidate.raw.json" "$output/relay.raw.json"; cp -- "$work/receipt.json" "$output/receipt.json"
