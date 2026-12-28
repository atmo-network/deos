import assert from 'node:assert/strict';
import crypto from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { copyPackageSource, packageSourceInventory, projectWasmtimeFamilyLock } from '../build-corrected-node.mjs';

const sha256 = value => crypto.createHash('sha256').update(value).digest('hex');
const registry = 'registry+https://github.com/rust-lang/crates.io-index';
const patchHeader = '[patch.crates-io]';
const templateVendorRoot = fileURLToPath(new URL('../../template/vendor', import.meta.url));
const builder23CrateRoot = 'staging-chain-spec-builder-23.0.0';
const builder23CrateFileCount = 41;

export const BUILDER23_PUBLISHED_CRATE_PINS = Object.freeze({
  archiveSha256: '05101ac4e64ea6eeac94f3516efa975809861521c6b980efb6d976a8ebc30a6e',
  root: builder23CrateRoot,
  fileCount: builder23CrateFileCount,
});

export const BUILDER23_PROVIDER_ONLY_PINS = Object.freeze({
  manifestBeforeSha256: 'e306cab7df99580192ca6a71bde9998f76add05b54a8e82fd7747a63e7867a1b',
  lockBeforeSha256: 'da2d6d2890f2e213ad326c689965f75b80117b17e882a4d4824d9e071466d21d',
  manifestAfterSha256: 'aff24707f406e1cc78b9aaf98bdbc11878e8a76d246a1835aba8916fcb2cf8c9',
  lockAfterSha256: 'a91ff555acbe4a15794f54ffa94cd409c11d7fa3b765b3fba638fe74da6f875c',
  packageCount: 833,
});

export const BUILDER23_HICKORY_PINS = Object.freeze({
  lockBeforeSha256: '6ed9bb5b794986cf535834e3e74785f4647f9667661126c3a25eeb9cd063276d',
  patchSha256: 'e169497e720c7e9b17d4c6406d7a302fea507332097e79a9ecb23aa920a7b480',
  lockAfterSha256: 'ce966ed3a894681bf152e90dcc2294b03d35ebbb910fe2f94c125780a5ef73db',
});

export const BUILDER23_VENDOR_SOURCE_PINS = Object.freeze({
  inventorySha256: 'fc24c43a9529a37fd31bbbb4a84688d2d0720c78961fe4775bea3ffdb4c51637',
  vendorEntryCount: 197,
  sourceEntryCount: 238,
});

const provider = (name, folder, fromVersion, toVersion, checksum) =>
  Object.freeze({ name, folder, fromVersion, toVersion, checksum });

const providers = Object.freeze([
  provider('hickory-proto', 'vendor/hickory-proto', '0.24.4', '0.24.4',
    '92652067c9ce6f66ce53cc38d1169daa36e6e7eb7dd3b63b5103bd9d97117248'),
  provider('lru', 'vendor/lru-0.12.3', '0.12.3', '0.12.3',
    'd3262e75e648fce39813cb56ac41f3c3e3f65217ebf3844d818d1f9398cfb0dc'),
  provider('webpki-roots', 'vendor/webpki-roots', '0.25.2', '0.25.4',
    '14247bb57be4f377dfb94c72830b8ce8fc6beac03cf4bf7b9732eadd414123fc'),
]);

function verifyDigest(label, text, expected) {
  const actual = sha256(text);
  assert(actual === expected, `${label} SHA-256 drift: expected ${expected}, got ${actual}`);
}

function assertSynchronousCallback(inspect, label) {
  assert.equal(typeof inspect, 'function', `${label} must be a function`);
  assert.notEqual(inspect.constructor?.name, 'AsyncFunction', `${label} must be synchronous`);
  assert.notEqual(Object.prototype.toString.call(inspect), '[object AsyncFunction]',
    `${label} must be synchronous`);
}

function assertNotThenable(value, label) {
  assert(!(value !== null && (typeof value === 'object' || typeof value === 'function')
    && typeof value.then === 'function'), `${label} must not return a thenable`);
}

function isRelativePath(value) {
  return typeof value === 'string' && value.length > 0 && !value.startsWith('/')
    && !value.startsWith('~') && !value.includes('\\')
    && !value.split('/').some(part => part === '' || part === '.' || part === '..');
}

function fieldLines(block, field) {
  const prefix = `${field} = `;
  return block.split('\n').filter(line => line.startsWith(prefix));
}

function deriveManifest(manifest) {
  assert(!manifest.includes('[patch.'), 'Published Builder23 manifest already contains a source patch');
  assert(manifest.endsWith('\n'), 'Published Builder23 manifest must end with a newline');
  const entries = providers.map(({ name, folder }) => {
    const entry = `${name} = { path = ${JSON.stringify(folder)} }`;
    assert(isRelativePath(folder), `Provider patch path must be relative: ${entry}`);
    return entry;
  });
  const derived = `${manifest}\n${patchHeader}\n${entries.join('\n')}\n`;
  verifyDigest('Derived provider-only manifest', derived, BUILDER23_PROVIDER_ONLY_PINS.manifestAfterSha256);
  return derived;
}

function transformLockBlock(block, spec) {
  const counts = { name: 0, version: 0, source: 0, checksum: 0 };
  const transformed = [];
  for (const line of block.split('\n')) {
    if (line.startsWith('name = ')) {
      counts.name += 1;
      transformed.push(line);
    } else if (line.startsWith('version = ')) {
      counts.version += 1;
      assert(line === `version = ${JSON.stringify(spec.fromVersion)}`,
        `Unexpected baseline version for ${spec.name}: ${line}`);
      transformed.push(`version = ${JSON.stringify(spec.toVersion)}`);
    } else if (line.startsWith('source = ')) {
      counts.source += 1;
      assert(line === `source = ${JSON.stringify(registry)}`,
        `Unexpected baseline source for ${spec.name}: ${line}`);
    } else if (line.startsWith('checksum = ')) {
      counts.checksum += 1;
      assert(line === `checksum = ${JSON.stringify(spec.checksum)}`,
        `Unexpected baseline checksum for ${spec.name}: ${line}`);
    } else {
      transformed.push(line);
    }
  }
  for (const field of ['name', 'version', 'source', 'checksum']) {
    assert(counts[field] === 1,
      `Expected exactly one ${field} in ${spec.name}@${spec.fromVersion}, found ${counts[field]}`);
  }
  const derived = transformed.join('\n');
  assert(derived !== block, `Provider lock package did not change: ${spec.name}`);
  return derived;
}

function deriveLock(lock) {
  const blocks = lock.split('[[package]]');
  assert(blocks.length - 1 === BUILDER23_PROVIDER_ONLY_PINS.packageCount,
    `Unexpected Builder23 lock package count: ${blocks.length - 1}`);
  const derivedBlocks = [...blocks];
  const transformedIndexes = new Map();
  for (const spec of providers) {
    const matches = blocks
      .map((block, index) => ({ block, index }))
      .filter(({ block, index }) => {
        if (index === 0) return false;
        const name = fieldLines(block, 'name');
        const version = fieldLines(block, 'version');
        return name.length === 1 && name[0] === `name = ${JSON.stringify(spec.name)}`
          && version.length === 1 && version[0] === `version = ${JSON.stringify(spec.fromVersion)}`;
      });
    assert(matches.length === 1,
      `Expected exactly one lock package ${spec.name}@${spec.fromVersion}, found ${matches.length}`);
    const { block, index } = matches[0];
    assert(!transformedIndexes.has(index), `Overlapping provider lock package transformation: ${spec.name}`);
    derivedBlocks[index] = transformLockBlock(block, spec);
    transformedIndexes.set(index, spec);
  }
  const derived = derivedBlocks.join('[[package]]');
  verifyDigest('Derived provider-only lock', derived, BUILDER23_PROVIDER_ONLY_PINS.lockAfterSha256);
  return derived;
}

export function deriveProviderOnlyInputs(input) {
  assert(input !== null && typeof input === 'object' && !Array.isArray(input),
    'Builder23 provider-only input must be an object with manifest and lock strings');
  const keys = Object.keys(input).sort();
  assert(keys.length === 2 && keys[0] === 'lock' && keys[1] === 'manifest',
    `Unexpected Builder23 provider-only input fields: ${keys.join(', ')}`);
  const { manifest, lock } = input;
  assert(typeof manifest === 'string', 'Builder23 provider-only manifest must be a string');
  assert(typeof lock === 'string', 'Builder23 provider-only lock must be a string');
  verifyDigest('Published Builder23 manifest', manifest, BUILDER23_PROVIDER_ONLY_PINS.manifestBeforeSha256);
  verifyDigest('Published Builder23 lock', lock, BUILDER23_PROVIDER_ONLY_PINS.lockBeforeSha256);
  return Object.freeze({ manifest: deriveManifest(manifest), lock: deriveLock(lock) });
}

function isolatedGitEnv(root) {
  const env = Object.fromEntries(Object.entries(process.env).filter(([name]) => !name.startsWith('GIT_')));
  env.GIT_CEILING_DIRECTORIES = root;
  env.GIT_CONFIG_NOSYSTEM = '1';
  env.GIT_CONFIG_GLOBAL = os.devNull;
  env.GIT_ATTR_NOSYSTEM = '1';
  return env;
}

export function deriveHickoryLock(familyLock) {
  assert.equal(typeof familyLock, 'string', 'Builder23 family lock must be a string');
  verifyDigest('Builder23 family lock', familyLock, BUILDER23_HICKORY_PINS.lockBeforeSha256);
  const patch = fs.readFileSync(fileURLToPath(new URL('./builder23-hickory.patch', import.meta.url)));
  verifyDigest('Builder23 hickory patch', patch, BUILDER23_HICKORY_PINS.patchSha256);
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'builder23-hickory-'));
  try {
    const work = path.join(root, 'work');
    const lockPath = path.join(work, 'Cargo.lock');
    fs.mkdirSync(work);
    fs.writeFileSync(lockPath, familyLock, 'utf8');
    const env = isolatedGitEnv(root);
    const apply = check => {
      const args = ['apply', ...(check ? ['--check'] : []), '--unidiff-zero', '--whitespace=error', '-'];
      const result = spawnSync('git', args, { cwd: work, env, input: patch, encoding: 'utf8' });
      assert(!result.error, `Builder23 hickory git ${check ? 'check' : 'apply'} failed: ${result.error?.message}`);
      assert.equal(result.status, 0,
        `Builder23 hickory git ${check ? 'check' : 'apply'} refused: ${result.stderr?.trim() ?? ''}`);
    };
    apply(true);
    apply(false);
    const derived = fs.readFileSync(lockPath, 'utf8');
    verifyDigest('Derived Builder23 hickory lock', derived, BUILDER23_HICKORY_PINS.lockAfterSha256);
    return derived;
  } finally {
    fs.rmSync(root, { recursive: true, force: true });
  }
}

export function deriveBuilder23CandidateInputs(input) {
  const providerOnly = deriveProviderOnlyInputs(input);
  const familyLock = projectWasmtimeFamilyLock(providerOnly.lock,
    BUILDER23_HICKORY_PINS.lockBeforeSha256);
  const lock = deriveHickoryLock(familyLock);
  return Object.freeze({ manifest: providerOnly.manifest, lock });
}

function builder23CrateInventory(root) {
  const topLevel = fs.readdirSync(root);
  assert.deepEqual(topLevel, [builder23CrateRoot],
    `Unexpected Builder23 crate top-level entries: ${topLevel.join(', ')}`);
  const packageRoot = path.join(root, builder23CrateRoot);
  const packageStat = fs.lstatSync(packageRoot);
  assert(packageStat.isDirectory() && !packageStat.isSymbolicLink(),
    'Published Builder23 crate root must be a plain directory');
  const inventory = new Map();
  const walk = directory => {
    for (const name of fs.readdirSync(directory).sort()) {
      const file = path.join(directory, name);
      const stat = fs.lstatSync(file);
      const relative = path.relative(packageRoot, file);
      if (stat.isDirectory()) {
        walk(file);
        continue;
      }
      assert(stat.isFile(), `Builder23 crate entry is not a regular file: ${relative}`);
      assert((stat.mode & 0o111) === 0, `Builder23 crate file is executable: ${relative}`);
      inventory.set(relative, sha256(fs.readFileSync(file)));
    }
  };
  walk(packageRoot);
  assert.equal(inventory.size, builder23CrateFileCount,
    `Unexpected Builder23 crate file count: ${inventory.size}`);
  for (const required of ['Cargo.toml', 'Cargo.lock', 'Cargo.toml.orig']) {
    assert(inventory.has(required), `Missing published Builder23 crate file: ${required}`);
  }
  return { packageRoot, inventory };
}

function withExtractedBuilder23Candidate(crateBytes, inspect) {
  assertSynchronousCallback(inspect, 'Builder23 extraction callback');
  assert(crateBytes instanceof Uint8Array,
    'Published Builder23 crate input must be raw archive bytes');
  const bytes = Buffer.isBuffer(crateBytes)
    ? crateBytes
    : Buffer.from(crateBytes.buffer, crateBytes.byteOffset, crateBytes.byteLength);
  verifyDigest('Published Builder23 crate', bytes, BUILDER23_PUBLISHED_CRATE_PINS.archiveSha256);
  const temporary = fs.mkdtempSync(path.join(os.tmpdir(), 'builder23-extract-'));
  try {
    const extracted = spawnSync('/usr/bin/tar', [
      '--extract', '--gzip', '--file', '-',
      '--directory', temporary,
      '--no-same-owner',
    ], {
      input: bytes,
      encoding: 'utf8',
      env: { PATH: '/usr/bin:/bin', LANG: 'C', LC_ALL: 'C' },
    });
    assert(!extracted.error, `Builder23 crate tar failed to start: ${extracted.error?.message}`);
    assert.equal(extracted.status, 0,
      `Builder23 crate tar refused: ${extracted.stderr?.trim() ?? `status ${extracted.status}`}`);
    const before = builder23CrateInventory(temporary);
    const manifestPath = path.join(before.packageRoot, 'Cargo.toml');
    const lockPath = path.join(before.packageRoot, 'Cargo.lock');
    const derived = deriveBuilder23CandidateInputs({
      manifest: fs.readFileSync(manifestPath, 'utf8'),
      lock: fs.readFileSync(lockPath, 'utf8'),
    });
    fs.writeFileSync(manifestPath, derived.manifest, 'utf8');
    fs.writeFileSync(lockPath, derived.lock, 'utf8');
    const after = builder23CrateInventory(temporary);
    for (const [relative, digest] of before.inventory) {
      if (relative === 'Cargo.toml' || relative === 'Cargo.lock') {
        assert.notEqual(after.inventory.get(relative), digest,
          `Builder23 crate transformation did not change ${relative}`);
      } else {
        assert.equal(after.inventory.get(relative), digest,
          `Builder23 crate transformation changed ${relative}`);
      }
    }
    assert.equal(after.inventory.get('Cargo.toml.orig'), before.inventory.get('Cargo.toml.orig'),
      'Published Builder23 Cargo.toml.orig was not preserved');
    const result = inspect(before.packageRoot, derived);
    assertNotThenable(result, 'Builder23 extraction callback');
    return result;
  } finally {
    fs.rmSync(temporary, { recursive: true, force: true });
  }
}

export function extractBuilder23Candidate(crateBytes) {
  return withExtractedBuilder23Candidate(crateBytes, (_root, derived) =>
    Object.freeze({ manifest: derived.manifest, lock: derived.lock }));
}

export function withBuilder23CandidateSource(crateBytes, inspect) {
  assertSynchronousCallback(inspect, 'Builder23 source inspect callback');
  assert.equal(providers.length, 3, 'Builder23 candidate must declare exactly three provider rows');
  return withExtractedBuilder23Candidate(crateBytes, (packageRoot, derived) => {
    const vendorRoot = path.join(packageRoot, 'vendor');
    assert(!fs.lstatSync(vendorRoot, { throwIfNoEntry: false }),
      'Published Builder23 crate already contains vendor directory');
    fs.mkdirSync(vendorRoot);
    const entries = [];
    for (const { folder } of providers) {
      const directory = path.basename(folder);
      assert.equal(folder, `vendor/${directory}`, `Unexpected Builder23 provider folder: ${folder}`);
      copyPackageSource(path.join(templateVendorRoot, directory), path.join(packageRoot, folder));
      entries.push([directory, packageSourceInventory(path.join(packageRoot, folder))]);
    }
    entries.sort(([left], [right]) => left < right ? -1 : left > right ? 1 : 0);
    assert.deepEqual(fs.readdirSync(vendorRoot).sort(),
      entries.map(([directory]) => directory).sort(),
      'Builder23 candidate must contain exactly three copied vendor roots');
    const vendorEntryCount = entries.reduce((count, [, inventory]) => count + inventory.length, 0);
    assert.equal(vendorEntryCount, BUILDER23_VENDOR_SOURCE_PINS.vendorEntryCount,
      `Unexpected Builder23 vendor source entry count: ${vendorEntryCount}`);
    verifyDigest('Builder23 vendor source inventory', JSON.stringify(entries),
      BUILDER23_VENDOR_SOURCE_PINS.inventorySha256);
    const sourceEntryCount = packageSourceInventory(packageRoot).length;
    assert.equal(sourceEntryCount, BUILDER23_VENDOR_SOURCE_PINS.sourceEntryCount,
      `Unexpected Builder23 candidate source entry count: ${sourceEntryCount}`);
    const result = inspect(packageRoot);
    assertNotThenable(result, 'Builder23 source inspect callback');
    return result;
  });
}

export const BUILDER23_CANDIDATE_SOURCE_PINS = Object.freeze({
  inventorySha256: '0564e07dec98187b448f1e58524a31af2f3db384eb59b0a54a0d638e80c1b4f1',
});

function assertBuilder23CrateArchive(archivePath) {
  assert(typeof archivePath === 'string' && archivePath.length > 0 && !archivePath.includes('\0'),
    'Builder23 crate archive must be a nonempty path string without NUL bytes');
  assert(path.isAbsolute(archivePath),
    `Builder23 crate archive must be an absolute path: ${archivePath}`);
  assert.equal(path.resolve(archivePath), archivePath,
    `Builder23 crate archive must be a canonical path: ${archivePath}`);
  const stat = fs.lstatSync(archivePath, { throwIfNoEntry: false });
  assert(stat, `Builder23 crate archive does not exist: ${archivePath}`);
  assert(stat.isFile() && !stat.isSymbolicLink(),
    `Builder23 crate archive must be a canonical regular local file: ${archivePath}`);
  assert.equal(fs.realpathSync(archivePath), archivePath,
    `Builder23 crate archive must not traverse symlinks: ${archivePath}`);
}

function assertBuilder23AbsentOutput(outputPath) {
  assert(typeof outputPath === 'string' && outputPath.length > 0 && !outputPath.includes('\0'),
    'Builder23 output destination must be a nonempty path string without NUL bytes');
  assert(path.isAbsolute(outputPath),
    `Builder23 output destination must be an absolute path: ${outputPath}`);
  assert.equal(path.resolve(outputPath), outputPath,
    `Builder23 output destination must be a canonical path without dot or trailing components: ${outputPath}`);
  const parent = path.dirname(outputPath);
  assert.notEqual(parent, outputPath,
    `Builder23 output destination cannot be the filesystem root: ${outputPath}`);
  const parentStat = fs.lstatSync(parent, { throwIfNoEntry: false });
  assert(parentStat && parentStat.isDirectory() && !parentStat.isSymbolicLink(),
    `Builder23 output parent must be an existing canonical directory: ${parent}`);
  assert.equal(fs.realpathSync(parent), parent,
    `Builder23 output parent must be canonical without symlink components: ${parent}`);
  assert(!fs.lstatSync(outputPath, { throwIfNoEntry: false }),
    `Refusing existing Builder23 output destination: ${outputPath}`);
}

function readBuilder23CrateArchive(archivePath) {
  const flags = fs.constants.O_RDONLY | (fs.constants.O_NOFOLLOW ?? 0)
    | (fs.constants.O_NONBLOCK ?? 0);
  let descriptor;
  try {
    descriptor = fs.openSync(archivePath, flags);
    const stat = fs.fstatSync(descriptor);
    assert(stat.isFile(),
      `Builder23 crate archive must be a canonical regular local file: ${archivePath}`);
    return fs.readFileSync(descriptor);
  } finally {
    if (descriptor !== undefined) fs.closeSync(descriptor);
  }
}

function assertBuilder23NoForbiddenPaths(root, label) {
  const walk = relative => {
    for (const name of fs.readdirSync(path.join(root, relative)).sort()) {
      assert(name !== '.git' && name !== 'target',
        `${label} must not contain .git or target: ${relative ? path.join(relative, name) : name}`);
      const childRelative = relative ? path.join(relative, name) : name;
      const stat = fs.lstatSync(path.join(root, childRelative));
      if (stat.isDirectory() && !stat.isSymbolicLink()) walk(childRelative);
    }
  };
  walk('');
}

function copyBuilder23CandidateTree(sourceRoot, destinationRoot) {
  const copyDirectory = relative => {
    for (const name of fs.readdirSync(path.join(sourceRoot, relative)).sort()) {
      const childRelative = relative ? path.join(relative, name) : name;
      const source = path.join(sourceRoot, childRelative);
      const destination = path.join(destinationRoot, childRelative);
      const stat = fs.lstatSync(source);
      if (stat.isDirectory() && !stat.isSymbolicLink()) {
        fs.mkdirSync(destination);
        copyDirectory(childRelative);
      } else if (stat.isSymbolicLink()) {
        fs.symlinkSync(fs.readlinkSync(source), destination);
      } else {
        assert(stat.isFile(), `Builder23 candidate source contains non-regular entry: ${childRelative}`);
        fs.copyFileSync(source, destination, fs.constants.COPYFILE_EXCL);
        fs.chmodSync(destination, stat.mode & 0o777);
      }
    }
  };
  copyDirectory('');
}

export function materializeBuilder23Candidate(archivePath, outputPath) {
  assertBuilder23CrateArchive(archivePath);
  assertBuilder23AbsentOutput(outputPath);
  const crateBytes = readBuilder23CrateArchive(archivePath);
  return withBuilder23CandidateSource(crateBytes, root => {
    const sourceInventory = packageSourceInventory(root);
    const sourceInventoryDigest = sha256(JSON.stringify(sourceInventory));
    assert.equal(sourceInventoryDigest, BUILDER23_CANDIDATE_SOURCE_PINS.inventorySha256,
      `Builder23 candidate source inventory SHA-256 drift: expected ${BUILDER23_CANDIDATE_SOURCE_PINS.inventorySha256}, got ${sourceInventoryDigest}`);
    assertBuilder23NoForbiddenPaths(root, 'Builder23 candidate source');
    let created = false;
    try {
      fs.mkdirSync(outputPath);
      created = true;
      copyBuilder23CandidateTree(root, outputPath);
      assertBuilder23NoForbiddenPaths(outputPath, 'Delivered Builder23 candidate');
      const deliveredInventory = packageSourceInventory(outputPath);
      assert.deepEqual(deliveredInventory, sourceInventory,
        'Delivered Builder23 candidate inventory does not match its source');
      const deliveredInventoryDigest = sha256(JSON.stringify(deliveredInventory));
      assert.equal(deliveredInventoryDigest, BUILDER23_CANDIDATE_SOURCE_PINS.inventorySha256,
        `Delivered Builder23 candidate inventory SHA-256 drift: got ${deliveredInventoryDigest}`);
      const deliveredStat = fs.lstatSync(outputPath);
      assert(deliveredStat.isDirectory() && !deliveredStat.isSymbolicLink(),
        'Delivered Builder23 candidate root must be a plain directory');
      assert.equal(fs.realpathSync(outputPath), outputPath,
        'Delivered Builder23 candidate destination must be canonical');
    } catch (error) {
      if (created) fs.rmSync(outputPath, { recursive: true, force: true });
      throw error;
    }
    return outputPath;
  });
}

function builder23CandidateSelfTest() {
  const self = fileURLToPath(import.meta.url);
  assert.equal(providers.length, 3, 'Builder23 candidate must declare exactly three provider rows');
  const patch = fs.readFileSync(fileURLToPath(new URL('./builder23-hickory.patch', import.meta.url)));
  verifyDigest('Builder23 hickory patch', patch, BUILDER23_HICKORY_PINS.patchSha256);
  const vendorEntries = [];
  for (const { folder } of providers) {
    const directory = path.basename(folder);
    assert.equal(folder, `vendor/${directory}`, `Unexpected Builder23 provider folder: ${folder}`);
    vendorEntries.push([directory, packageSourceInventory(path.join(templateVendorRoot, directory))]);
  }
  vendorEntries.sort(([left], [right]) => left < right ? -1 : left > right ? 1 : 0);
  const vendorEntryCount = vendorEntries.reduce((count, [, inventory]) => count + inventory.length, 0);
  assert.equal(vendorEntryCount, BUILDER23_VENDOR_SOURCE_PINS.vendorEntryCount,
    `Unexpected Builder23 vendor source entry count: ${vendorEntryCount}`);
  verifyDigest('Builder23 vendor source inventory', JSON.stringify(vendorEntries),
    BUILDER23_VENDOR_SOURCE_PINS.inventorySha256);

  assert.throws(() => deriveProviderOnlyInputs(null), /object with manifest and lock/);
  assert.throws(() => deriveProviderOnlyInputs({ manifest: 'invalid', lock: 'invalid' }),
    /SHA-256 drift/);
  assert.throws(() => deriveProviderOnlyInputs({ manifest: 'invalid' }),
    /Unexpected Builder23 provider-only input fields/);
  assert.throws(() => deriveHickoryLock('invalid'), /SHA-256 drift/);
  // Exercise the real historical input before rejecting an empty baseline.
  assert.throws(() => projectWasmtimeFamilyLock('', '0'.repeat(64)),
    /Unexpected candidate Wasmtime family membership/);

  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'builder23-candidate-self-test-'));
  try {
    const archive = path.join(root, 'fixture.crate');
    fs.writeFileSync(archive, 'not the published Builder23 crate archive');
    const runCli = args => spawnSync(process.execPath, [self, ...args], { encoding: 'utf8' });
    const unusedOutput = path.join(root, 'unused-output');
    for (const [label, args] of [
      ['no arguments', []],
      ['unknown command', ['unknown']],
      ['missing output', ['materialize', archive]],
      ['extra operand', ['materialize', archive, unusedOutput, 'extra']],
      ['self-test operand', ['self-test', 'extra']],
    ]) {
      const result = runCli(args);
      assert.notEqual(result.status, 0, `Builder23 CLI accepted ${label}`);
      assert(!`${result.stdout ?? ''}\n${result.stderr ?? ''}`.includes('Builder23 candidate self-test passed'),
        `Builder23 CLI emitted the self-test pass line for ${label}`);
    }
    assert(!fs.lstatSync(unusedOutput, { throwIfNoEntry: false }),
      'Builder23 CLI created output for an invalid invocation');

    const imported = spawnSync(process.execPath, ['--input-type=module', '-e',
      `await import(${JSON.stringify(import.meta.url)});`], { encoding: 'utf8' });
    assert.equal(imported.status, 0, `Builder23 module import failed: ${imported.stderr?.trim() ?? ''}`);
    assert.equal(imported.stdout, '', 'Builder23 module import must not emit output');
    assert.equal(imported.stderr, '', 'Builder23 module import must not emit errors');

    const absentArchiveOutput = path.join(root, 'absent-archive-output');
    const archiveLink = path.join(root, 'fixture-link.crate');
    fs.symlinkSync(archive, archiveLink);
    for (const [label, badArchive, pattern] of [
      ['relative archive', 'relative.crate', /absolute/],
      ['noncanonical archive', `${root}/./fixture.crate`, /canonical/],
      ['noncanonical parent archive', `${root}/sub/../fixture.crate`, /canonical/],
      ['missing archive', path.join(root, 'missing.crate'), /does not exist/],
      ['directory archive', root, /regular local file/],
      ['symlink archive', archiveLink, /regular local file/],
    ]) {
      assert.throws(() => materializeBuilder23Candidate(badArchive, absentArchiveOutput), pattern,
        `Builder23 materialize accepted invalid archive input: ${label}`);
      assert(!fs.lstatSync(absentArchiveOutput, { throwIfNoEntry: false }),
        `Builder23 materialize created output after invalid archive input: ${label}`);
    }

    const existingDirectory = path.join(root, 'existing-directory');
    fs.mkdirSync(existingDirectory);
    const sentinel = path.join(existingDirectory, 'sentinel.txt');
    fs.writeFileSync(sentinel, 'pre-existing sentinel');
    const existingFile = path.join(root, 'existing-file');
    fs.writeFileSync(existingFile, 'pre-existing file');
    const existingLink = path.join(root, 'existing-link');
    fs.symlinkSync(sentinel, existingLink);
    const danglingLink = path.join(root, 'dangling-link');
    fs.symlinkSync(path.join(root, 'missing-target'), danglingLink);
    const realParent = path.join(root, 'real-parent');
    fs.mkdirSync(realParent);
    const linkedParent = path.join(root, 'linked-parent');
    fs.symlinkSync(realParent, linkedParent);

    for (const [label, badOutput, pattern] of [
      ['relative output', 'relative-output', /absolute/],
      ['noncanonical output', `${root}/./output`, /canonical/],
      ['trailing slash output', `${root}/output/`, /canonical/],
      ['missing output parent', path.join(root, 'missing-parent', 'output'), /parent/],
      ['symlink output parent', path.join(linkedParent, 'output'), /parent/],
      ['existing directory output', existingDirectory, /existing/],
      ['existing file output', existingFile, /existing/],
      ['existing symlink output', existingLink, /existing/],
      ['dangling symlink output', danglingLink, /existing/],
    ]) {
      assert.throws(() => materializeBuilder23Candidate(archive, badOutput), pattern,
        `Builder23 materialize accepted invalid output input: ${label}`);
    }
    assert.equal(fs.readFileSync(sentinel, 'utf8'), 'pre-existing sentinel');
    assert.equal(fs.readFileSync(existingFile, 'utf8'), 'pre-existing file');
    assert(fs.lstatSync(existingLink).isSymbolicLink(), 'Existing symlink output was removed');
    assert.equal(fs.readlinkSync(existingLink), sentinel);
    assert(fs.lstatSync(danglingLink).isSymbolicLink(), 'Existing dangling symlink output was removed');
    assert(!fs.lstatSync(path.join(realParent, 'output'), { throwIfNoEntry: false }),
      'Symlink output parent traversal created a destination');

    const cliExisting = runCli(['materialize', archive, existingDirectory]);
    assert.notEqual(cliExisting.status, 0, 'Builder23 CLI accepted an existing output destination');
    assert.match(cliExisting.stderr ?? '', /existing/i,
      'Builder23 CLI did not report existing destination refusal');
    assert.equal(fs.readFileSync(sentinel, 'utf8'), 'pre-existing sentinel');

    const digestOutput = path.join(root, 'digest-refusal-output');
    assert.throws(() => materializeBuilder23Candidate(archive, digestOutput), /SHA-256 drift/);
    assert(!fs.lstatSync(digestOutput, { throwIfNoEntry: false }),
      'Builder23 materialize created output after archive digest refusal');

    console.log('Builder23 candidate self-test passed');
  } finally {
    fs.rmSync(root, { recursive: true, force: true });
  }
}

if (typeof import.meta.main !== 'boolean') {
  throw new Error('builder23-candidate.mjs requires a Node.js runtime exposing boolean import.meta.main; run it with the pinned Node.js 22.23.5 from .node-version');
}

if (import.meta.main) {
  try {
    const args = process.argv.slice(2);
    if (args.length === 1 && args[0] === 'self-test') {
      builder23CandidateSelfTest();
    } else if (args.length === 3 && args[0] === 'materialize') {
      materializeBuilder23Candidate(args[1], args[2]);
    } else {
      throw new Error('Usage: builder23-candidate.mjs materialize ARCHIVE NEW_DIR | self-test');
    }
  } catch (error) {
    console.error(`Builder23 candidate: ${error?.message ?? error}`);
    process.exitCode = 1;
  }
}
