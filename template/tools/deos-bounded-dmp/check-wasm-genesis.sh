#!/usr/bin/env bash
set -euo pipefail

usage() {
  printf '%s\n' 'Usage: check-wasm-genesis.sh --legacy-2609-2 CANDIDATE_WASM NEW_OUTPUT_DIRECTORY' \
    '       check-wasm-genesis.sh --diagnostic-2611 RELAY_CLI CANDIDATE_WASM NEW_OUTPUT_DIRECTORY' \
    'Legacy: checks the pinned, ordinary controlled 2609 relay guest built from 34194142.' \
    'Legacy mode requires an explicit DEOS_BINARY_DIR containing the pinned 2609-2 stock executable(s).' \
    'Opt-in 2611: requires explicit regular files matching the pinned Linux x86_64 CLI and ordinary guest.' \
    'Offline diagnostic: applies the same reference scheduler setting to the paired Rococo-local inputs,' \
    'exports both to raw storage with the verified relay CLI and checks exact :code, empty DMP and state parity.' \
    'Stores the candidate raw spec and diagnostic receipt only on success. No node is launched; no para is onboarded.'
}
case ${1:-} in -h|--help) usage; exit 0;; esac
diagnostic=
if [[ ${1:-} == --diagnostic-2611 ]]; then
  [[ $# == 4 && -f $2 ]] || { usage >&2; exit 2; }
  diagnostic=2611
  cli_input=$2
  shift 2
elif [[ ${1:-} == --legacy-2609-2 ]]; then
  shift
else
  usage >&2
  exit 2
fi
[[ $# == 2 && -f $1 && ! -e $2 && ! -L $2 ]] || { usage >&2; exit 2; }
wasm=$(realpath -- "$1"); output=$(realpath -m -- "$2")
[[ -d $(dirname -- "$output") ]] || { echo 'Missing output parent' >&2; exit 2; }
work=$(mktemp -d); trap 'rm -rf -- "$work"' EXIT
repo=$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)
source "$repo/template/tools/deos-bounded-dmp/_profile.sh"
if [[ $diagnostic ]]; then
  copy_2611_diagnostic_inputs "$cli_input" "$wasm" "$work"
else
  sha=$profile_wasm_sha
  printf '%s  %s\n' "$sha" "$wasm" | sha256sum --check
  "$repo/scripts/01-download-binaries.sh" --legacy-2609-2 --check --only polkadot >/dev/null
  bin=$(CDPATH= cd -P -- "$DEOS_BINARY_DIR" && pwd -P)/polkadot
fi
origin_preset=rococo-local
"$bin" export-chain-spec --chain "$origin_preset" --output "$work/origin.json"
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
node --input-type=module - "$work" "$wasm" "$bin" "$sha" "$diagnostic" "$origin_preset" <<'JS'
import assert from 'node:assert/strict'; import fs from 'node:fs'; import {createHash} from 'node:crypto'; import {isDeepStrictEqual} from 'node:util';
const [dir,wasm,cli,expected,diagnostic,originPreset]=process.argv.slice(2), read=f=>fs.readFileSync(f), load=f=>JSON.parse(read(`${dir}/${f}`)), sha=x=>createHash('sha256').update(x).digest('hex');
const control=load('control.raw.json'),candidate=load('candidate.raw.json');assert.equal(candidate.id,'deos-bounded-dmp');
const code='0x3a636f6465',prefix='0x63f78c98723ddc9073523ef3beefda0c';
const {top,childrenDefault}=candidate.genesis.raw;
const guest=read(wasm);assert.equal(sha(guest),expected);assert.equal(top[code],'0x'+guest.toString('hex'));
// Paras::Heads (Twox64Concat of SCALE u32); para 2000 is not onboarded in this control.
const paraHeads='0xcd710b30bd2eab0352ddcc26417aa1941b3c252fcb29d88eff4f3de5de4476c3';
assert(!Object.keys(top).some(k=>k.startsWith(paraHeads)&&k.endsWith('d0070000')));
assert.equal(control.genesis.raw.top[code],load('control.json').genesis.runtimeGenesis.code);
assert.deepEqual(Object.entries(top).filter(([k])=>k.startsWith(prefix)),[[prefix+'4e7b9012096b41c4eb3aaf947f6ea429','0x0100']]);
// Compare newly generated storage, not a raw spec with a substituted :code afterwards.
const controlTop=control.genesis.raw.top;
const entries=Object.keys(top).length;delete top[code];delete controlTop[code];
if (!isDeepStrictEqual(candidate.genesis.raw,control.genesis.raw)) {
  const controlKeys=Object.keys(controlTop), candidateKeys=Object.keys(top);
  const missing=controlKeys.filter(k=>!Object.hasOwn(top,k));
  const added=candidateKeys.filter(k=>!Object.hasOwn(controlTop,k));
  const changed=controlKeys.filter(k=>Object.hasOwn(top,k)&&!isDeepStrictEqual(controlTop[k],top[k]));
  const controlChildren=control.genesis.raw.childrenDefault;
  const preview=value=>typeof value==='string'?JSON.stringify(value.slice(0,82))+(value.length>82?'…':''):'<non-string>';
  console.error(`Raw genesis state mismatch (excluding verified :code): top control=${controlKeys.length}, candidate=${candidateKeys.length}, missing=${missing.length}, added=${added.length}, changed=${changed.length}`);
  console.error(`  childrenDefault: ${isDeepStrictEqual(controlChildren,childrenDefault)?'equal':'different'} (control=${Object.keys(controlChildren??{}).length}, candidate=${Object.keys(childrenDefault??{}).length})`);
  for (const [kind,keys] of [['missing',missing],['added',added],['changed',changed]]) {
    for (const k of keys.slice(0,3)) {
      const before=Object.hasOwn(controlTop,k)?preview(controlTop[k]):'<absent>';
      const after=Object.hasOwn(top,k)?preview(top[k]):'<absent>';
      console.error(`  ${kind} ${preview(k)}: control=${before}, candidate=${after}`);
    }
  }
  process.exit(1);
}
assert.ok(isDeepStrictEqual(childrenDefault,{}),'Expected empty childrenDefault in raw genesis');
const receipt={profile:candidate.id,scope:'diagnostic relay genesis; no parachain onboarding or block replay',relayCliSha256:sha(read(cli)),codeBytes:guest.length,codeSha256:sha(guest),rawFileSha256:sha(read(`${dir}/candidate.raw.json`)),topEntries:entries,nonCodeEntriesMatching:entries-1,pendingDmp:0};
if (diagnostic) Object.assign(receipt,{diagnosticSdkLine:diagnostic,originPreset});
fs.writeFileSync(`${dir}/receipt.json`,JSON.stringify(receipt,null,2)+'\n');console.log(JSON.stringify(receipt));
JS
mkdir -- "$output"
cp -- "$work/candidate.raw.json" "$output/relay.raw.json"; cp -- "$work/receipt.json" "$output/receipt.json"
