import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { lstatSync, readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';

function modifiedFiles(crate, record, modules) {
  const files = ['Cargo.toml', 'Cargo.lock', ...modules.map(name => `src/${name}.rs`)];
  return files.map(file => [
    `template/vendor/${crate}/${file}`,
    file.endsWith('.rs') ? `// Modified by DEOS. See ../${record}.` : `# Modified by DEOS. See ${record}.`,
  ]);
}

const changeNotices = new Map([
  ...modifiedFiles('pallet-assets', 'DEOS-BACKPORT.md', ['functions', 'impl_fungibles', 'lib', 'mock', 'tests']),
  ...modifiedFiles('cumulus-pallet-xcmp-queue', 'DEOS-CORRECTION.md', ['benchmarking', 'lib', 'tests']),
]);

function verifyChangeNotice(path, bytes) {
  const notice = changeNotices.get(path);
  if (!notice) return;
  const header = bytes.subarray(0, 1024).toString('utf8').split(/\r?\n/, 20);
  assert.ok(header.includes(notice), `Missing DEOS change notice: ${path}`);
}

const REQUIRED_INPUTS = [
  { path: 'LICENSE' },
  { path: 'README.md' },
  { path: 'CHANGELOG.md' },
  { path: 'docs/deos/framework-distribution.en.md' },
  { path: '.node-version' },
  { path: 'template/Cargo.toml' },
  { path: 'template/Cargo.lock' },
  { path: 'template/rust-toolchain.toml' },
  ...Array.from(changeNotices.keys(), path => ({ path })),
  {
    path: 'template/vendor/pallet-assets/.cargo_vcs_info.json',
    sha256: '1b203e6f6ba7b4694ede4409629a5b263f4381e4ef11794d2cca685d58fb7000',
  },
  {
    path: 'template/vendor/cumulus-pallet-xcmp-queue/.cargo_vcs_info.json',
    sha256: '86d611d1411cc50876e8a4574b428efcb7eac2e346784859484ad490078d3fe0',
  },
  {
    path: 'template/vendor/pallet-assets/LICENSE-APACHE',
    sha256: 'a60eea817514531668d7e00765731449fe14d059d3249e0bc93b36de45f759f2',
  },
  { path: 'template/vendor/pallet-assets/DEOS-BACKPORT.md' },
  { path: 'template/vendor/cumulus-pallet-xcmp-queue/DEOS-CORRECTION.md' },
  { path: 'template/vendor/str0m-openssl/LICENSE-MIT.txt' },
  { path: 'template/vendor/str0m-openssl-0.7.0/LICENSE-MIT.txt' },
  { path: 'notices/README.md' },
  { path: 'notices/SHA256SUMS' },
  { path: 'notices/mit-23f18e03dc49.txt' },
  { path: 'notices/unicode-68f5b9f5ea36.txt' },
  { path: 'notices/unicode-f367c1b8e1aa.txt' },
  { path: 'template/tools/README.md' },
  { path: 'scripts/README.md' },
  { path: 'scripts/_common.sh' },
  { path: 'scripts/inputs/canonical-linux-reference.json' },
  { path: 'scripts/inputs/canonical-linux-reference.patch' },
  { path: 'scripts/inputs/chain-spec-builder/README.md' },
  { path: 'scripts/inputs/chain-spec-builder/accepted.json' },
  { path: 'scripts/inputs/chain-spec-builder/maintenance.json' },
  { path: 'scripts/inputs/chain-spec-builder/maintenance.lock' },
  { path: 'scripts/inputs/chain-spec-builder/provenance.mjs' },
  { path: 'scripts/inputs/chain-spec-builder/source.json' },
  { path: 'scripts/inputs/omni-2612-shared-vendor.patch' },
  { path: 'scripts/inputs/wasmtime-36.0.24.toml' },
  { path: 'scripts/inputs/builder23-candidate.mjs' },
  { path: 'scripts/inputs/builder23-hickory.patch' },
  { path: 'scripts/01-download-binaries.sh', mode: '100755' },
  { path: 'scripts/02-install-tools.sh', mode: '100755' },
  { path: 'scripts/03-build-runtime.sh', mode: '100755' },
  { path: 'scripts/04-generate-chain-spec.sh', mode: '100755' },
  { path: 'scripts/audit-asset-conversion-boundaries.sh', mode: '100755' },
  { path: 'scripts/build-corrected-node.mjs' },
  { path: 'scripts/build-corrected-node.sh', mode: '100755' },
  { path: 'scripts/ci-local.sh', mode: '100755' },
  { path: 'scripts/export-papi-metadata.sh', mode: '100755' },
  { path: 'scripts/framework-contents.mjs' },
  { path: 'scripts/framework-links.mjs' },
  { path: 'scripts/materialize-builder23-candidate.sh', mode: '100755' },
  { path: 'scripts/package-framework.sh', mode: '100755' },
  { path: 'scripts/setup-environment.sh', mode: '100755' },
  { path: 'scripts/validate-local.sh', mode: '100755' },
  { path: 'simulators/tmctol/tests.js' },
];

// New operator routes must not enter through a broader package path or input directory.
const requiredPaths = new Set(REQUIRED_INPUTS.map(input => input.path));

function digest(bytes) {
  return createHash('sha256').update(bytes).digest('hex');
}

function verifyRequiredInputs(files) {
  const byPath = new Map(files.map(file => [file.path, file]));
  for (const path of byPath.keys()) {
    if (path.startsWith('scripts/') || path.startsWith('template/tools/')) {
      assert.ok(requiredPaths.has(path), `Operational input outside framework-source: ${path}`);
    }
  }
  for (const { path, mode, sha256 } of REQUIRED_INPUTS) {
    const file = byPath.get(path);
    assert.ok(file, `Missing release input: ${path}`);
    assert.ok(file.mode === '100644' || file.mode === '100755',
      `Invalid recorded mode for ${path}: ${file.mode}`);
    if (mode) {
      assert.ok(file.mode === mode,
        `Release input ${path} must be recorded as ${mode}, found ${file.mode}`);
    }
    if (sha256 !== undefined) {
      assert.match(sha256, /^[a-f0-9]{64}$/, `Invalid release input digest: ${path}`);
      assert.ok(file.sha256 === sha256, `Release input digest mismatch: ${path}`);
    }
  }
  return byPath;
}

function verifySharedVendorComposition(patchText, paths) {
  const sharedVendorDirs = new Set(['str0m-openssl-0.7.0']);
  let inSdkManifest = false;
  let sawSdkManifest = false;
  for (const rawLine of patchText.split('\n')) {
    const line = rawLine.endsWith('\r') ? rawLine.slice(0, -1) : rawLine;
    if (line.startsWith('diff --git ')) {
      inSdkManifest = line === 'diff --git a/sdk/Cargo.toml b/sdk/Cargo.toml';
      sawSdkManifest ||= inSdkManifest;
      continue;
    }
    if (!inSdkManifest || !line.startsWith('+') || line.startsWith('+++')) continue;
    assert.equal((line.match(/\bpath\s*=/g) || []).length, 1,
      `Malformed shared-vendor manifest addition: ${line}`);
    const match = /^\+\s*[A-Za-z0-9_-]+\s*=\s*\{[^{}]*\bpath\s*=\s*"([^"]*)"[^{}]*\}\s*$/.exec(line);
    assert.ok(match, `Malformed shared-vendor manifest addition: ${line}`);
    const dirMatch = /^\.\.\/vendor\/([A-Za-z0-9][A-Za-z0-9._-]*)$/.exec(match[1]);
    assert.ok(dirMatch, `Malformed shared-vendor path: ${match[1]}`);
    const dir = dirMatch[1];
    assert.ok(!sharedVendorDirs.has(dir), `Duplicate shared-vendor path: ${dir}`);
    sharedVendorDirs.add(dir);
  }
  assert.ok(sawSdkManifest, 'Missing sdk/Cargo.toml hunk in shared-vendor patch');
  assert.equal(sharedVendorDirs.size, 7, `Expected seven distinct vendor paths, found ${sharedVendorDirs.size}`);
  for (const dir of sharedVendorDirs) {
    const path = `template/vendor/${dir}/Cargo.toml`;
    assert.ok(paths.has(path), `Missing release input: ${path}`);
  }
  return sharedVendorDirs;
}

// Compare only the files being shipped. Never use a checksum entry as a filesystem path.
function verifyNoticeInventory(files, sums) {
  const expected = files.filter(({ path }) => path.startsWith('notices/') && path.endsWith('.txt'))
    .map(({ path, sha256 }) => {
      assert.ok(path.endsWith(`-${sha256.slice(0, 12)}.txt`), `Notice digest mismatch: ${path}`);
      return `${sha256}  ${path.slice('notices/'.length)}`;
    });
  assert.deepEqual(sums.trimEnd().split('\n').sort(), expected.sort(), 'Notice checksum inventory mismatch');
}

function selfTest() {
  for (const [path, notice] of changeNotices) {
    const bytes = readFileSync(new URL(`../${path}`, import.meta.url));
    verifyChangeNotice(path, bytes);
    const unmarked = Buffer.from(bytes.toString('utf8').replace(notice, ''));
    assert.throws(() => verifyChangeNotice(path, unmarked), /Missing DEOS change notice/);
  }
  const directory = new URL('../notices/', import.meta.url);
  const texts = readdirSync(directory).filter(name => name.endsWith('.txt')).sort().map(name => ({
    path: `notices/${name}`,
    sha256: digest(readFileSync(new URL(encodeURIComponent(name), directory))),
  }));
  const sums = readFileSync(new URL('SHA256SUMS', directory), 'utf8');
  verifyNoticeInventory(texts, sums);
  const drift = sums.replace(/^(.{12})./, '$1!');
  assert.throws(() => verifyNoticeInventory(texts, drift), /checksum inventory mismatch/);
  assert.throws(() => verifyNoticeInventory(texts.slice(1), sums), /checksum inventory mismatch/);
  assert.throws(() => verifyNoticeInventory(texts, sums + sums), /checksum inventory mismatch/);
  assert.throws(() => verifyNoticeInventory([{ ...texts[0], sha256: '0'.repeat(64) }], sums), /digest mismatch/);
  const validFiles = REQUIRED_INPUTS.map(({ path, mode, sha256 }) => ({
    path, mode: mode || '100644',
    sha256: sha256 === undefined ? undefined : digest(readFileSync(new URL(`../${path}`, import.meta.url))),
  }));
  const required = verifyRequiredInputs(validFiles);
  assert.ok(required.has('scripts/_common.sh'), 'Valid required inputs lack scripts/_common.sh');
  assert.equal(required.get('scripts/_common.sh').mode, '100644', 'Sourced common input stays non-executable');
  verifyRequiredInputs(validFiles.map(file => file.path === 'scripts/_common.sh'
    ? { ...file, mode: '100755' } : file));
  const expectRequiredFailure = (name, mutate, message) => {
    const files = validFiles.map(file => ({ ...file }));
    mutate(files);
    let caught;
    try {
      verifyRequiredInputs(files);
    } catch (error) {
      caught = error;
    }
    assert.ok(caught, `${name}: expected failure`);
    assert.equal(caught.name, 'AssertionError', `${name}: expected assertion failure`);
    assert.equal(caught.message, message, name);
  };
  for (const [index, { path, sha256 }] of validFiles.entries()) {
    expectRequiredFailure(`missing ${path}`, files => files.splice(index, 1), `Missing release input: ${path}`);
    if (sha256 !== undefined) {
      expectRequiredFailure(`changed ${path}`, files => {
        files[index].sha256 = '0'.repeat(64);
      }, `Release input digest mismatch: ${path}`);
    }
  }
  for (const path of [
    'scripts/05-spawn-zombienet.sh', 'scripts/06-network-smoke.sh', 'scripts/07-network-e2e.sh',
    'scripts/08-session-transition.sh', 'scripts/09-composed-economic-path.sh',
    'scripts/bootstrap-local-network.sh', 'scripts/network-assurance-local.sh', 'scripts/network-assurance.mjs',
    'scripts/try-runtime-local.sh', 'scripts/authorized-upgrade-local.sh', 'scripts/pvf-assurance.sh',
    'scripts/other-launcher.sh', 'scripts/inputs/other-launcher.mjs', 'template/tools/pvf-validation/Cargo.toml',
    'template/tools/deos-bounded-dmp/src/main.rs', 'template/tools/other-host/Cargo.toml',
  ]) {
    expectRequiredFailure(path, files => files.push({ path, mode: '100755' }),
      `Operational input outside framework-source: ${path}`);
  }
  const dispatchable = REQUIRED_INPUTS.filter(input => input.mode === '100755');
  assert.ok(dispatchable.length > 0, 'Required inputs lack dispatchable wrappers');
  for (const { path, mode } of dispatchable) {
    expectRequiredFailure(`non-executable ${path}`, files => {
      files.find(file => file.path === path).mode = '100644';
    }, `Release input ${path} must be recorded as ${mode}, found 100644`);
  }

  const patch = readFileSync(new URL('./inputs/omni-2612-shared-vendor.patch', import.meta.url), 'utf8');
  const dirs = ['str0m-openssl-0.7.0', 'webpki-roots', 'crypto-bigint', 'hickory-proto',
    'lru-0.7.8', 'lru-0.12.3', 'memmap2-0.5.10'];
  const manifestPaths = new Set(dirs.map(dir => `template/vendor/${dir}/Cargo.toml`));
  const valid = verifySharedVendorComposition(patch, manifestPaths);
  assert.deepEqual([...valid].sort(), [...dirs].sort(), 'Valid shared-vendor composition mismatch');

  const expectFailure = (name, text, paths, message) => {
    let caught;
    try {
      verifySharedVendorComposition(text, paths);
    } catch (error) {
      caught = error;
    }
    assert.ok(caught, `${name}: expected failure`);
    assert.equal(caught.name, 'AssertionError', `${name}: expected assertion failure`);
    assert.equal(caught.message, message, name);
  };
  const replaceOnce = (text, from, to) => {
    assert.equal(text.split(from).length, 2, `Self-test patch anchor must be unique: ${from}`);
    return text.replace(from, to);
  };

  const missingProvider = new Set(manifestPaths);
  missingProvider.delete('template/vendor/str0m-openssl-0.7.0/Cargo.toml');
  expectFailure('missing provider manifest', patch, missingProvider,
    'Missing release input: template/vendor/str0m-openssl-0.7.0/Cargo.toml');

  const missingOther = new Set(manifestPaths);
  missingOther.delete('template/vendor/webpki-roots/Cargo.toml');
  expectFailure('missing other manifest', patch, missingOther,
    'Missing release input: template/vendor/webpki-roots/Cargo.toml');

  const providerAlias = replaceOnce(patch,
    '+webpki-roots = { path = "../vendor/webpki-roots" }\n',
    '+webpki-roots = { path = "../vendor/webpki-roots" }\n' +
    '+str0m-openssl = { path = "../vendor/str0m-openssl-0.7.0" }\n');
  expectFailure('duplicate provider alias', providerAlias, manifestPaths,
    'Duplicate shared-vendor path: str0m-openssl-0.7.0');

  const duplicateAdded = replaceOnce(patch,
    '+webpki-roots = { path = "../vendor/webpki-roots" }\n',
    '+webpki-roots = { path = "../vendor/webpki-roots" }\n' +
    '+webpki-roots-dup = { path = "../vendor/webpki-roots" }\n');
  expectFailure('duplicate added path', duplicateAdded, manifestPaths,
    'Duplicate shared-vendor path: webpki-roots');

  const traversal = replaceOnce(patch,
    '+webpki-roots = { path = "../vendor/webpki-roots" }\n',
    '+webpki-roots = { path = "../vendor/../webpki-roots" }\n');
  expectFailure('malformed traversal', traversal, manifestPaths,
    'Malformed shared-vendor path: ../vendor/../webpki-roots');

  const sdkHunk = patch.indexOf('diff --git a/sdk/Cargo.toml b/sdk/Cargo.toml');
  assert.ok(sdkHunk > 0, 'Self-test shared-vendor patch lacks sdk/Cargo.toml hunk');
  expectFailure('missing sdk/Cargo.toml hunk', patch.slice(0, sdkHunk), manifestPaths,
    'Missing sdk/Cargo.toml hunk in shared-vendor patch');

  console.log('framework contents: required inputs, notice digests, operator exclusions and shared-vendor composition passed');
}

function main() {
  const [root, version, commit, tree] = process.argv.slice(2);
  assert.equal(process.argv.length, 6, 'Usage: framework-contents.mjs ROOT VERSION COMMIT TREE');
  assert.match(version, /^\d+\.\d+\.\d+$/);
  for (const id of [commit, tree]) assert.match(id, /^(?:[a-f0-9]{40}|[a-f0-9]{64})$/);

  const files = [];
  function walk(prefix) {
    for (const name of readdirSync(join(root, prefix)).sort()) {
      const path = prefix ? `${prefix}/${name}` : name;
      const stat = lstatSync(join(root, path));
      assert.ok(!['web-client', 'wiki', 'bin', '.agents', 'template/research', 'template/chain_spec.json',
        'template/zombienet.toml'].includes(path), `Optional or generated path: ${path}`);
      assert.ok(!['.git', 'node_modules', '.svelte-kit'].includes(name) &&
        !(name === 'target' && (prefix === 'template' || readdirSync(join(root, prefix)).includes('Cargo.toml'))),
      `Build or checkout state: ${path}`);
      if (stat.isDirectory()) walk(path);
      else {
        assert.ok(stat.isFile(), `Not a regular release input: ${path}`);
        const bytes = readFileSync(join(root, path));
        verifyChangeNotice(path, bytes);
        files.push({ path, mode: (stat.mode & 0o111) ? '100755' : '100644', size: bytes.length,
          sha256: digest(bytes) });
      }
    }
  }
  walk('');
  const paths = verifyRequiredInputs(files);
  verifyNoticeInventory(files, readFileSync(join(root, 'notices/SHA256SUMS'), 'utf8'));
  verifySharedVendorComposition(
    readFileSync(join(root, 'scripts/inputs/omni-2612-shared-vendor.patch'), 'utf8'), paths);
  console.log(JSON.stringify({ schema: 1, version, profile: 'framework-source', source: { commit, tree }, files }, null, 2));
}

if (process.argv[2] === '--script-inputs') {
  assert.equal(process.argv.length, 3, 'Usage: framework-contents.mjs --script-inputs');
  for (const path of requiredPaths) if (path.startsWith('scripts/')) console.log(path);
} else if (process.argv[2] === '--self-test') {
  assert.equal(process.argv.length, 3, 'Usage: framework-contents.mjs --self-test');
  selfTest();
} else {
  main();
}
