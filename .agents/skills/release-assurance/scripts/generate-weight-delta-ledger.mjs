#!/usr/bin/env node

import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { readFile, readdir, writeFile } from 'node:fs/promises';
import path from 'node:path';

const skill = path.resolve(import.meta.dirname, '..');
const root = path.resolve(skill, '../../..');
const output = path.join(skill, 'evidence/runtime-weight-delta-ledger.md');
const directory = 'template/runtime/src/weights';
const manifest = 'template/Cargo.toml';
const read = file => readFile(path.join(root, file), 'utf8');
const git = (...args) => execFileSync('git', args, { cwd: root, encoding: 'utf8' });
const code = value => '`' + value + '`';
const union = (a, b) => [...new Set([...a.keys(), ...b.keys()])].sort();

function version(toml) {
  const section = toml.split(/^\[workspace\.package\]\s*$/m)[1]?.split(/^\[/m)[0];
  const value = section?.match(/^version\s*=\s*"(\d+\.\d+\.\d+)"\s*$/m)?.[1];
  assert(value, 'Missing workspace package version');
  return value;
}

function previousRelease(changelog, candidate) {
  // Support both Unreleased and an already prepared candidate heading.
  const releases = [...changelog.matchAll(/^## (\d+\.\d+\.\d+)(?=[:\s]|$)/gm)].map(m => m[1]);
  const previous = releases[0] === candidate ? releases[1] : releases[0];
  assert(previous && previous.localeCompare(candidate, 'en', { numeric: true }) < 0,
    'Expected a preceding release in CHANGELOG.md');
  return 'v' + previous;
}

// Only the generated additive grammar is supported. Never drop an unfamiliar
// operand or round a u64 through Number (some XCM constants approach u64::MAX).
function formula(body, parameters, owner) {
  const axes = Array.from({ length: 4 }, () => new Map());
  function add(axis, amount, variable = '') {
    assert(!variable || parameters.includes(variable), owner + ' unknown parameter ' + variable);
    const value = BigInt(amount.replaceAll('_', ''));
    if (value) axes[axis].set(variable, (axes[axis].get(variable) ?? 0n) + value);
  }
  const terms = body.replaceAll(/\s+/g, '').split('.saturating_add(');
  for (const [i, raw] of terms.entries()) {
    if (i) assert(raw.endsWith(')'), owner + ' malformed addition');
    const term = i ? raw.slice(0, -1) : raw;
    const weight = term.match(/^Weight::from_parts\(([\d_]+),([\d_]+)\)(?:\.saturating_mul\((\w+)\.into\(\)\))?$/);
    if (weight) {
      add(0, weight[1], weight[3]);
      add(1, weight[2], weight[3]);
      continue;
    }
    const db = term.match(/^T::DbWeight::get\(\)\.(reads|writes)\((?:([\d_]+)|\(([\d_]+)_u64\)\.saturating_mul\((\w+)\.into\(\)\))\)$/);
    assert(db && i, owner + ' unsupported Weight term ' + term);
    add(db[1] === 'reads' ? 2 : 3, db[2] ?? db[3], db[4]);
  }
  return axes.map(axis => [...axis.keys()].sort().map(key =>
    axis.get(key).toString() + (key ? '·' + key : '')).join(' + ') || '0');
}

const supportModules = new Set([
  'mod.rs', 'block_weights.rs', 'extrinsic_weights.rs', 'paritydb_weights.rs', 'rocksdb_weights.rs',
]);

function inventory(sources) {
  const files = new Map();
  const methods = new Map();
  for (const [file, source] of sources) {
    assert(/^\w+\.rs$/.test(file), 'Unexpected Weight source ' + file);
    files.set(file, createHash('sha256').update(source).digest('hex'));
    const rust = source.replaceAll(/\/\/[^\n]*/g, '');
    assert(!rust.includes('/*'), 'Unsupported block comment in ' + file);
    if (supportModules.has(file)) {
      // These modules contain constants, re-exports and optional sanity tests.
      assert(!/\bfn\b(?!\s+sane\s*\(\s*\)\s*\{)/.test(rust), 'Unexpected support function in ' + file);
      continue;
    }
    const definitions = rust.matchAll(/\bfn\s+(\w+)\s*\(([^()]*)\)\s*->\s*Weight\s*\{([^{}]*)\}/g);
    const before = methods.size;
    for (const [, name, args, body] of definitions) {
      const owner = file.slice(0, -3) + '::' + name;
      assert(!methods.has(owner), 'Duplicate Weight method ' + owner);
      const inputs = args.trim() ? args.trim().replace(/,$/, '').split(',') : [];
      const parameters = inputs.map(input => {
        const p = input.trim();
        const match = p.match(/^(\w+)\s*:\s*u32$/);
        assert(match, owner + ' unsupported parameter ' + p);
        return match[1];
      });
      assert.equal(new Set(parameters).size, parameters.length, owner + ' duplicate parameter');
      // Rust callers bind by position, even when the named formula is unchanged.
      methods.set(owner, ['(' + parameters.join(', ') + ')', ...formula(body, parameters, owner)]);
    }
    assert(methods.size > before && methods.size - before === rust.match(/\bfn\b/g)?.length,
      'Unparsed or missing Weight method in ' + file);
  }
  assert(files.has('mod.rs') && methods.size, 'Missing runtime Weight inventory');
  return { files, methods };
}

function ledger(baseline, commit, candidate, old, current) {
  const rows = [];
  for (const owner of union(old.methods, current.methods)) {
    const a = old.methods.get(owner);
    const b = current.methods.get(owner);
    if (JSON.stringify(a) === JSON.stringify(b)) continue;
    const cells = (a ?? b).map((_, i) => code((a?.[i] ?? '—') + ' → ' + (b?.[i] ?? '—')));
    rows.push('| ' + code(owner) + ' | ' + cells.join(' | ') + ' |');
  }
  const lines = [
    '# Runtime Weight Delta Ledger', '',
    '## Comparison', '',
    'The baseline is ' + code(baseline) + ' at ' + code(commit) + '. The candidate uses the ' +
      code(candidate) + ' workspace sources under ' + code(directory) + '.',
    '',
    'The comparison covers ' + old.methods.size + ' baseline and ' + current.methods.size +
      ' candidate pallet methods. RefTime excludes the database terms. ProofSize uses the generated estimate. ' +
      'Each formula retains the fixed term and the slopes of its named parameters.',
    '',
  ];
  if (rows.length) {
    lines.push('| Method | Parameters in call order | RefTime | ProofSize | Reads | Writes |', '| --- | --- | --- | --- | --- | --- |',
      ...rows, '', 'The left side is the baseline. A dash means the method is absent. ' +
      'Review every change and justify each increase against the owning benchmark before acceptance.', '');
  } else {
    lines.push('All compared pallet formulas match.', '');
  }
  lines.push('## Source identity', '',
    'Digests cover the complete Rust files, including support modules, signatures and annotations. ' +
    'Review every changed file even when its formulas match.', '',
    '| Source | Baseline SHA-256 | Candidate SHA-256 |', '| --- | --- | --- |');
  for (const file of union(old.files, current.files)) {
    const a = old.files.get(file);
    const b = current.files.get(file);
    lines.push('| ' + code(file) + ' | ' + code(a ?? '—') + ' | ' + (a === b ? 'Identical' : code(b ?? '—')) + ' |');
  }
  lines.push('', '## Reproduction', '',
    'Run `./.agents/skills/release-assurance/scripts/weight-delta-ledger.sh` to regenerate. ' +
    'Use `--self-test` for the comparison fixtures and `--check` for freshness.', '',
    'This source comparison establishes neither pricing coverage nor artifact identity. ' +
    'Verify the benchmark runtime and final production Wasm separately.', '');
  return lines.join('\n');
}

function selfTest() {
  assert.equal(version('[package]\nversion = "1.0.0"\n[workspace.package]\nversion = "0.8.10"'), '0.8.10');
  const log = '## 0.8.10: Prepared\n## 0.8.9: Previous\n';
  assert.equal(previousRelease(log, '0.8.10'), 'v0.8.9');
  assert.equal(previousRelease(log, '0.9.0'), 'v0.8.10');
  assert.throws(() => previousRelease(log, '0.7.30'));
  const method = `fn weight(n: u32, p: u32, ) -> Weight {
    // Weight::from_parts(11, 12)
    Weight::from_parts(18_446_744_073_709_551_000, 10)
      .saturating_add(Weight::from_parts(5, 6).saturating_mul(p.into()))
      .saturating_add(Weight::from_parts(2, 0).saturating_mul(n.into()))
      .saturating_add(T::DbWeight::get().reads(3))
      .saturating_add(T::DbWeight::get().reads((4_u64).saturating_mul(n.into())))
      .saturating_add(T::DbWeight::get().writes(1))
      .saturating_add(T::DbWeight::get().writes((7_u64).saturating_mul(p.into())))
  }`;
  const sample = (body, ...extra) => inventory([['mod.rs', ''], ['pallet_fixture.rs', body], ...extra]);
  const a = sample(method);
  const compare = b => ledger('base', 'commit', 'candidate', a, b);
  assert.deepEqual(a.methods.get('pallet_fixture::weight'),
    ['(n, p)', '18446744073709551000 + 2·n + 5·p', '10 + 6·p', '3 + 4·n', '1 + 7·p']);
  for (const [from, to] of [['_000', '_001'], ['5, 6', '5, 7'], ['reads(3)', 'reads(2)'],
    ['writes(1)', 'writes(0)'], ['4_u64', '8_u64'], ['7_u64', '2_u64']]) {
    assert.match(compare(sample(method.replace(from, to))), /pallet_fixture::weight/);
  }
  const rename = compare(sample(method.replace('fn weight', 'fn replacement')));
  assert.match(rename, /pallet_fixture::replacement.*— →/);
  assert.match(rename, /pallet_fixture::weight.*→ —/);
  const swapped = compare(sample(method.replace('n: u32, p: u32', 'p: u32, n: u32')));
  assert.match(swapped, /pallet_fixture::weight.*\(n, p\) → \(p, n\)/);
  const added = compare(sample(method, ['cumulus_pallet_xcmp_queue.rs', method]));
  assert.match(added, /cumulus_pallet_xcmp_queue::weight.*— → \(n, p\)/);
  const support = value => sample(method, ['rocksdb_weights.rs', 'const READ: u64 = ' + value + ';']);
  const drift = ledger('base', 'commit', 'candidate', support(1), support(2));
  assert.match(drift, /All compared pallet formulas match/);
  assert.match(drift, /rocksdb_weights\.rs.*[a-f0-9]{64}.*[a-f0-9]{64}/);
  assert.throws(() => sample(method, ['other.rs', 'const READ: u64 = 1;']), /missing Weight method/);
  assert.throws(() => sample(method, ['rocksdb_weights.rs', method]), /Unexpected support function/);
  assert.throws(() => sample(method, ['nested/weights.rs', method]), /Unexpected Weight source/);
  assert.throws(() => sample(method.replace('p: u32', 'n: u32')), /duplicate parameter/);
  assert.throws(() => sample(method.replace('n: u32,', 'n: u32,,')), /unsupported parameter/);
  assert.throws(() => sample('/* ' + method + ' */'), /block comment/);
  assert.throws(() => sample(method + method));
  assert.throws(() => sample(method.replace('reads', 'unknown')));
  assert.throws(() => sample(method.replace('Weight {', 'Other {')));
  console.log('[SUCCESS] Runtime Weight ledger self-test passed');
}

async function generate() {
  const candidate = version(await read(manifest));
  const baseline = previousRelease(await read('CHANGELOG.md'), candidate);
  const commit = git('rev-parse', '--verify', 'refs/tags/' + baseline + '^{commit}').trim();
  git('merge-base', '--is-ancestor', commit, 'HEAD');
  assert.equal('v' + version(git('show', commit + ':' + manifest)), baseline);
  const tree = commit + ':' + directory;
  const old = git('ls-tree', '-rz', '--name-only', tree).split('\0').filter(file => file.endsWith('.rs'))
    .map(file => [file, git('show', tree + '/' + file)]);
  const current = [];
  for (const entry of await readdir(path.join(root, directory), { withFileTypes: true })) {
    assert(entry.isFile(), 'Unexpected Weight directory entry ' + entry.name);
    if (entry.name.endsWith('.rs')) current.push([entry.name, await read(directory + '/' + entry.name)]);
  }
  return ledger(baseline, commit, candidate, inventory(old), inventory(current));
}

const [mode, ...rest] = process.argv.slice(2);
assert(!rest.length && [undefined, '--check', '--self-test'].includes(mode), 'Invalid arguments');
if (mode === '--self-test') {
  selfTest();
} else if (mode === '--check') {
  if (await readFile(output, 'utf8') !== await generate()) {
    console.error('[ERROR] Runtime Weight delta ledger is stale');
    process.exitCode = 1;
  } else console.log('[SUCCESS] Runtime Weight delta ledger is current');
} else {
  await writeFile(output, await generate());
  console.log('[SUCCESS] Wrote ' + path.relative(root, output));
}
