import fs from 'node:fs';
import path from 'node:path';
import crypto from 'node:crypto';
import assert from 'node:assert/strict';
import os from 'node:os';
import { fileURLToPath } from 'node:url';
import { spawnSync } from 'node:child_process';

const hash = bytes => crypto.createHash('sha256').update(bytes).digest('hex');
const digest = file => hash(fs.readFileSync(file));
const read = file => JSON.parse(fs.readFileSync(file, 'utf8'));
const save = (file, value) => fs.writeFileSync(file, JSON.stringify(value, null, 2) + '\n', { flag: 'wx' });
const macro = 'substrate/primitives/api/proc-macro/src/impl_runtime_apis.rs';
const original = '5466016552eef8393ba2b15a51c5f23fadd6c5c5f874f2e5439f05bebd9758a8';
const corrected = 'c2d2f02bd4372b402fb15c2bc43046131d2e9a8f6b84ac91789e6507e557be3d';
const patches = ['crypto-bigint', 'hickory-proto', 'webpki-roots'];
const registry = 'registry+https://github.com/rust-lang/crates.io-index';
const provider = 'str0m-openssl';
const providerSource = 'f583a3c550be2b12979dff2fc2459b52f861ba0bb2c31b8007721dee7cba7e5d';
const providerArchive = 'ae33ce33dcd4dd2d9b6c01e7e425b604be9b811f69511b4387e76d5a36fe606b';
const provider2611Dir = `${provider}-0.7.0`;
const provider2611Archive = '0c4fd2de0fd9f7a6c05f620bbfe19d6b6551d16520ebf3620e770d5471a9f9a3';
const provider2611VendorInventory = '20db330bf70d78efc6ca004b0d412b2645c1fb9bb4a58da628c1cf7e70d2ccaa';
// Exact SDK parent blocks bound both the original selection and the retained edge.
// These multi-range requirements admit both choices; a package-wide Cargo update
// cannot select a dependency version for just one parent.
const parentSelections = [
  ['errno', '0.3.10', 'windows-sys', '0.52.0', '0.59.0', '>=0.52, <=0.59', '56b1f6f858154916dfb5c69bac8f628aac7de0522ba0102e509b84a3a0170481', '9772464afdbbc19798d5184d8552db3bced0f22a12909dd2f9253e0c8aa7e640'],
  ['quinn-udp', '0.6.1', 'windows-sys', '0.52.0', '0.60.2', '>=0.52, <=0.61', '0086ad9916a21cd8bdb06ccae168be5724878e97785d2cef59a06d7f264e6c3d', 'ea049c3379391db3cba4a11b33829d76ac14b04d36492ad5c6cadde19048f0d4'],
  ['rustix', '0.38.42', 'windows-sys', '0.52.0', '0.59.0', '>=0.52, <=0.59', '4fd94bf407cce113db412b9e0eee8e6e33d400c39f7d5370cc23c7324e61b5bd', '55dc6f221e30640706981f5aaf91c254b1c9d230825e8a2de54b963de55b1b7a'],
  ['rustix', '1.0.8', 'windows-sys', '0.52.0', '0.60.2', '>=0.52, <0.61', 'f1afe8469831ac2e1cca59a8cf40c68873868c7441ae126bf45989bc1e374714', 'b74c9ee20fd040a2ac1aa11c58941ccc4f8210202da828cc524a312195448dd2'],
  ['rustls-platform-verifier', '0.5.3', 'windows-sys', '0.52.0', '0.59.0', '>=0.52.0, <0.60.0', 'cde5be71a878b885ac25917c4c010e11a07e75a307599707cb98bccc8b097ecc', '845b1455c4c2fb5022fe3ecd2af84cceeebfc47c0b57c40515ed053c379f2616'],
  ['rustls-platform-verifier', '0.6.2', 'windows-sys', '0.52.0', '0.60.2', '>=0.52.0, <0.62.0', '14fc2dee142520406e9bbfe3209e7a357c6fea211002bde6ed21cec60e761a66', '45c19c702a306af711931d9faa03b1eda7af777b94f26fd43be1b37c4b0ffab1'],
  ['tempfile', '3.14.0', 'windows-sys', '0.52.0', '0.59.0', '>=0.52, <=0.59', 'ab327a3bd811085edb00240774fbf3a31bba683859700848ee26b6a946a1792e', '1dfa443ee037b59ec5366c12dd5c37d3cb77281fff54ba8834a392c7ccc8d0c2'],
  ['prost-build', '0.13.2', 'heck', '0.4.1', '0.5.0', '>=0.4, <=0.5', '0e41d16cc6b22e63af0675cc265942423a436f1a338c85e86afdb082fdcfbb08', 'fac096ef2f539b034e7eed299b67d0d6ab71fff36bb01ca10dd117bb312f30de'],
  ['prost-build', '0.14.1', 'heck', '0.4.1', '0.5.0', '>=0.4, <=0.5', '71988fc9a129a04f2741f26bc60445493f9cd0f589ad9d11daa9750fec1aa3b1', '7bcf6221bb72c40165a85791d9e820c073b47726f4c4aa80d25f7741be9478db'],
];

function retainedParentLock(text, metadata, selections = parentSelections) {
  const blocks = text.split('[[package]]');
  const field = (block, name) => new RegExp(`^${name} = "([^"]+)"`, 'm').exec(block)?.[1];
  const find = (name, version) => blocks.map((block, index) => ({ block, index })).filter(({ block }) =>
    field(block, 'name') === name && field(block, 'version') === version);
  for (const [name, version, dependency, from, to, requirement, beforeHash, afterHash] of selections) {
    const parents = find(name, version);
    assert.equal(parents.length, 1, `Missing or ambiguous retained parent: ${name}@${version}`);
    const { block, index } = parents[0];
    assert.equal(field(block, 'source'), registry, `Changed parent source: ${name}`);
    assert.equal(hash(block), beforeHash, `Changed parent block: ${name}@${version}`);
    const packages = metadata.packages.filter(pkg => pkg.name === name && pkg.version === version && pkg.source === registry);
    assert.equal(packages.length, 1, `Missing retained parent manifest: ${name}@${version}`);
    const deps = packages[0].dependencies.filter(dep => dep.name === dependency);
    assert.equal(deps.length, 1, `Changed parent requirement: ${name}`);
    assert.equal(deps[0].source, registry);
    assert.equal(deps[0].req, requirement, `Changed parent requirement: ${name}`);
    assert.equal(deps[0].kind, null);
    assert.equal(deps[0].target, dependency === 'windows-sys' ? 'cfg(windows)' : null);
    for (const selected of [from, to]) {
      const targets = find(dependency, selected);
      assert.equal(targets.length, 1, `Missing or ambiguous dependency: ${dependency}@${selected}`);
      assert.equal(field(targets[0].block, 'source'), registry, `Changed dependency source: ${dependency}`);
    }
    const edge = `\n "${dependency} ${from}",\n`;
    assert.equal(block.split(edge).length, 2, `Missing or duplicate retained edge: ${name}`);
    const retained = block.replace(edge, `\n "${dependency} ${to}",\n`);
    assert.equal(hash(retained), afterHash, `Changed retained block: ${name}@${version}`);
    blocks[index] = retained;
  }
  return blocks.join('[[package]]');
}

function retainParents(work) {
  const file = path.join(work, 'sdk/Cargo.lock');
  const before = fs.readFileSync(file, 'utf8');
  const after = retainedParentLock(before, read(path.join(work, 'baseline-metadata.json')));
  // Complete lock identity binds every compiler checksum and necessary dependency
  // edge as well as the unchanged remainder of this exact SDK construction.
  assert.equal(hash(after), '14c26cf10b721dfe0c4f78add53e3815b38daccdbb76fe425e647336301f8e03', 'Unexpected coupled compiler lock delta');
  fs.writeFileSync(file + '.retained', after, { flag: 'wx' });
  assert.equal(fs.readFileSync(file, 'utf8'), before, 'Lock changed during retention');
  fs.renameSync(file + '.retained', file);
  save(path.join(work, 'retained-parents.json'), parentSelections.map(([name, version, dependency, from, to, requirement]) =>
    ({ name, version, dependency, from, to, requirement })));
}

function assertRetainedGraph(work, metadata, selected) {
  // Project only the separately checked provider source substitution back onto
  // the old graph authority; never bless unrelated graph changes with new counts.
  const baseline = read(path.join(work, 'baseline-metadata.json')).packages.filter(pkg => pkg.name === provider);
  assert.equal(baseline.length, 1, 'Ambiguous baseline provider');
  assert.equal(baseline[0].version, '0.6.0');
  assert.equal(baseline[0].source, registry);
  const current = metadata.packages.filter(pkg => pkg.name === provider);
  assert.equal(current.length, 1, 'Ambiguous selected provider');
  assert.equal(current[0].source, null, 'Unpatched registry provider');
  assert.equal(current[0].manifest_path, path.join(work, `vendor/${provider}/Cargo.toml`));
  const projected = selected.map(pkg => pkg.name === provider ? { ...pkg,
    source: registry, manifest: baseline[0].manifest_path } : pkg);
  const normalize = value => JSON.parse(JSON.stringify(value).replaceAll(current[0].id, baseline[0].id).replaceAll(work, '$WORK')
    .replaceAll('36.0.7', '36.0.20').replaceAll('0.123.7', '0.123.20'));
  const packages = normalize(projected).map(pkg => ({ ...pkg, parents: [...pkg.parents].sort() }))
    .sort((a, b) => a.id.localeCompare(b.id));
  const nodes = normalize(metadata.resolve.nodes).map(node => ({ ...node,
    deps: [...node.deps].sort((a, b) => a.name.localeCompare(b.name)),
    dependencies: [...node.dependencies].sort(), features: [...node.features].sort(),
  })).sort((a, b) => a.id.localeCompare(b.id));
  // Fingerprints of the accepted graph, normalizing only the coupled patch IDs.
  // The full host closure includes all 49 crypto callers; nodes include Windows.
  assert.equal(hash(JSON.stringify(packages)), '8a899936f6b8fc5d814483a01a4b3ec498b009ba00ac701a383ac4ab162b8c13', 'Unrelated host graph delta');
  assert.equal(hash(JSON.stringify(nodes)), 'eef045cd637936faa23490361b7d86aa7ec07b1ab37762d417d9ca27b6a7177f', 'Unrelated workspace graph delta');
}

function inventory(root, prefix = '', rootExclusions = ['.git']) {
  return fs.readdirSync(path.join(root, prefix)).sort().flatMap(name => {
    if (!prefix && rootExclusions.includes(name)) return [];
    const relative = path.join(prefix, name);
    const stat = fs.lstatSync(path.join(root, relative));
    if (stat.isSymbolicLink()) {
      const target = fs.readlinkSync(path.join(root, relative));
      assert(fs.realpathSync(path.join(root, relative)).startsWith(fs.realpathSync(root) + path.sep), `External frozen symlink: ${relative}`);
      return [[relative, 'symlink', target]];
    }
    if (stat.isDirectory()) return inventory(root, relative, rootExclusions);
    assert(stat.isFile(), `Not a regular input: ${relative}`);
    return [[relative, digest(path.join(root, relative)), stat.mode & 0o111]];
  });
}

// Only the known local package import boundary omits Cargo output. Complete SDK,
// registry consumer and frozen-tree inventories retain their original semantics.
export function packageSourceInventory(root) {
  const output = fs.lstatSync(path.join(root, 'target'), { throwIfNoEntry: false });
  assert(!output || (output.isDirectory() && !output.isSymbolicLink()), 'Package Cargo output must be a plain directory');
  return inventory(root, '', ['.git', 'target']);
}
export function copyPackageSource(source, destination) {
  source = fs.realpathSync(source);
  const before = packageSourceInventory(source);
  assert(!fs.lstatSync(destination, { throwIfNoEntry: false }), 'Existing package destination');
  fs.cpSync(source, destination, { recursive: true, verbatimSymlinks: true,
    filter: file => !['.git', 'target'].some(name => file === path.join(source, name)) });
  assert.deepEqual(inventory(destination), before, 'Package source copy drift');
  assert.deepEqual(packageSourceInventory(source), before, 'Package source changed during import');
}

function patch(sdk, vendor) {
  const input = path.join(sdk, macro);
  const replacement = path.join(vendor, 'sp-api-proc-macro/src/impl_runtime_apis.rs');
  assert.equal(digest(input), original, 'Unexpected SDK macro');
  assert.equal(digest(replacement), corrected, 'Unexpected reviewed correction');
  const before = fs.readFileSync(input, 'utf8');
  const after = fs.readFileSync(replacement, 'utf8');
  const oldBlock = '\t\t\t\t\tstd::cell::RefCell::borrow_mut(&self.transaction_depth)\n\t\t\t\t\t\t.checked_sub(1)\n\t\t\t\t\t\t.expect("Transactions are opened and closed together; qed");';
  const newBlock = '\t\t\t\t\t{\n\t\t\t\t\t\tlet mut depth = std::cell::RefCell::borrow_mut(&self.transaction_depth);\n\t\t\t\t\t\t*depth = depth.checked_sub(1)\n\t\t\t\t\t\t\t.expect("Transactions are opened and closed together; qed");\n\t\t\t\t\t}';
  assert(before.includes(oldBlock));
  assert.equal(before.replace(oldBlock, newBlock), after,
    'Correction must only assign the checked decrement result');
  fs.copyFileSync(replacement, input);
  const manifest = path.join(sdk, 'Cargo.toml');
  const text = fs.readFileSync(manifest, 'utf8');
  assert(!/^\[patch\.crates-io\]/m.test(text), 'Unexpected existing patch table');
  fs.appendFileSync(manifest, '\n[patch.crates-io]\n' + patches.map(name =>
    `${name} = { path = "../vendor/${name}" }\n`).join(''));
}

function patchProvider(sdk, vendor) {
  assertProviderSource(vendor);
  const manifest = path.join(sdk, 'Cargo.toml');
  const text = fs.readFileSync(manifest, 'utf8');
  assert.equal((text.match(/^\[patch\.crates-io\]$/gm) || []).length, 1, 'Missing or duplicate SDK patch table');
  assert(!/^str0m-openssl\s*=/m.test(text), 'Duplicate provider patch');
  fs.writeFileSync(manifest, text.replace('[patch.crates-io]\n',
    `[patch.crates-io]\n${provider} = { path = "../vendor/${provider}" }\n`));
}

function assertProviderSource(vendor) {
  assert.equal(digest(path.join(vendor, provider, 'Cargo.toml')), '873875f893878c43727c1e91fce4c0d6879336b15310e3256b50e83bc37d83fd', 'Changed provider manifest');
  assert.equal(digest(path.join(vendor, provider, 'src/dtls_ossl.rs')), providerSource, 'Changed reviewed provider source');
  assert.equal(digest(path.join(vendor, provider, 'src/lib.rs')), '79a84a365b2bf2cbaa4b5c2650feabb12d5a33efc210b65288d96eb25cf2eff9', 'Changed provider backend dispatch');
}

function assertSelectedProvider(vendor, selected, version) {
  const pkgs = selected.filter(pkg => pkg.name === provider);
  assert.equal(pkgs.length, 1, `Missing or duplicate selected ${provider}`);
  const ssl = pkgs[0];
  assert.equal(ssl.version, version, 'Selected provider version drift');
  assert.equal(ssl.source, null, 'Unpatched registry provider');
  const directory = version === '0.6.0' ? provider : version === '0.7.0' ? `${provider}-${version}` : null;
  assert(directory, `Unsupported provider version: ${version}`);
  assert.equal(ssl.manifest, path.join(vendor, directory, 'Cargo.toml'), 'Selected provider path drift');
  return ssl;
}

function assertProviderGraph(work, selected) {
  const one = name => {
    const pkgs = selected.filter(pkg => pkg.name === name);
    assert.equal(pkgs.length, 1, `Missing or duplicate selected ${name}`);
    return pkgs[0];
  };
  const ssl = assertSelectedProvider(path.join(work, 'vendor'), selected, '0.6.0');
  assert.deepEqual(ssl.features, ['vendored'], 'Provider must select Ossl, not dimpl');
  const str0m = one('str0m');
  assert.equal(str0m.version, '0.23.1');
  assert.deepEqual(str0m.features, ['openssl', 'vendored']);
  assert.deepEqual(ssl.parents, [str0m.id]);
  const lite = selected.filter(pkg => pkg.name === 'litep2p' && pkg.version === '0.15.3');
  assert.equal(lite.length, 1);
  assert(lite[0].features.includes('webrtc'), 'WebRTC not selected');
  assert.deepEqual(str0m.parents, [lite[0].id]);
  assert(selected.some(pkg => pkg.name === 'sc-network' && pkg.version === '0.60.0' && lite[0].parents.includes(pkg.id)), 'Missing SDK network provider path');
}

function assertProviderMetadataFeatures(ssl, metadata) {
  const packages = metadata?.packages?.filter(pkg => pkg.id === ssl.id) ?? [];
  assert.equal(packages.length, 1, 'Missing or duplicate provider metadata package');
  const pkg = packages[0];
  assert.equal(pkg.name, provider);
  assert.equal(pkg.version, ssl.version, 'Provider metadata version drift');
  assert.equal(pkg.source, ssl.source, 'Provider metadata source drift');
  assert.equal(pkg.manifest_path, ssl.manifest, 'Provider metadata manifest drift');
  const nodes = metadata?.resolve?.nodes?.filter(node => node.id === ssl.id) ?? [];
  assert.equal(nodes.length, 1, 'Missing or duplicate provider metadata node');
  const active = [...new Set(nodes[0].features ?? [])].sort();
  assert.deepEqual(active, ['vendored'], 'Provider metadata must select Ossl vendored, not dimpl');
  const declared = pkg.features ?? {};
  const selected = [...new Set(ssl.features ?? [])]
    .filter(name => name !== 'default' || Object.hasOwn(declared, 'default'))
    .sort();
  assert.deepEqual(selected, active, 'Provider active features disagree with Cargo metadata');
}

function assertProviderGraph2611(vendor, selected, metadata) {
  const ssl = assertSelectedProvider(vendor, selected, '0.7.0');
  assertProviderMetadataFeatures(ssl, metadata);
  const str0m = selected.filter(pkg => pkg.name === 'str0m');
  assert.equal(str0m.length, 1, 'Missing or duplicate selected str0m');
  assert.equal(str0m[0].version, '0.25.0', 'Selected str0m version drift');
  assert.deepEqual(ssl.parents, [str0m[0].id], 'Provider must be selected by str0m');
}

function restoreProviderLock(text, version, checksum, expected) {
  const packageHeader = `[[package]]\nname = "${provider}"\n`;
  assert.equal(text.split(packageHeader).length, 2, 'Missing or duplicate provider lock');
  const header = packageHeader + `version = "${version}"\n`;
  assert.equal(text.split(header).length, 2, 'Missing or duplicate provider lock');
  const suffix = text.split(header)[1];
  const end = suffix.indexOf('\n[[package]]');
  const block = end === -1 ? suffix : suffix.slice(0, end);
  assert(!/^(?:source|checksum) = /m.test(block), 'Provider lock already carries source or checksum');
  const restored = text.replace(header, header + `source = "${registry}"\nchecksum = "${checksum}"\n`);
  assert.equal(hash(restored), expected, 'Unrelated provider lock delta');
  return restored;
}

function providerLock(work) {
  const file = path.join(work, 'sdk/Cargo.lock');
  restoreProviderLock(fs.readFileSync(file, 'utf8'), '0.6.0', providerArchive,
    '14c26cf10b721dfe0c4f78add53e3815b38daccdbb76fe425e647336301f8e03');
}

function closure(metadata) {
  const nodes = new Map(metadata.resolve.nodes.map(node => [node.id, node]));
  const root = metadata.packages.find(pkg => pkg.name === 'polkadot-omni-node');
  assert(root, 'Missing Omni package');
  const reached = new Set();
  const visit = id => {
    if (reached.has(id)) return;
    reached.add(id);
    for (const dep of nodes.get(id).deps) {
      if (dep.dep_kinds.some(kind => kind.kind === null || kind.kind === 'build')) visit(dep.pkg);
    }
  };
  visit(root.id);
  return { nodes, reached, packages: metadata.packages.filter(pkg => reached.has(pkg.id)) };
}

function treeClosure(metadata, text) {
  const nodes = new Map();
  const roots = [];
  const stack = [];
  for (const line of text.split('\n')) {
    const match = /^(\d+)([^\d\s]\S*) v(\S+)(?: \(proc-macro\))?(?: \(([^)]+)\))?\|([^\n]*?)(?: \(\*\))?$/.exec(line);
    if (/^\d/.test(line)) assert(match, `Unparsed Cargo tree entry: ${line}`);
    if (!match) continue;
    const [, level, name, version, source, features] = match;
    const choices = metadata.packages.filter(pkg => pkg.name === name && pkg.version === version &&
      (source?.startsWith('/') ? path.dirname(pkg.manifest_path) === source : pkg.source !== null));
    assert.equal(choices.length, 1, `Ambiguous tree package: ${line}`);
    const { id } = choices[0];
    if (!nodes.has(id)) nodes.set(id, { features: [], deps: [] });
    const node = nodes.get(id);
    node.features = [...new Set([...node.features, ...features.split(',').filter(Boolean)])].sort();
    if (+level === 0) roots.push(id);
    else {
      assert(stack[+level - 1], `Missing tree parent: ${line}`);
      nodes.get(stack[+level - 1]).deps.push({ pkg: id, dep_kinds: [{ kind: null }] });
    }
    stack[+level] = id;
    stack.length = +level + 1;
  }
  assert(nodes.size > 0, 'Empty Cargo tree');
  const reached = new Set(nodes.keys());
  return { nodes, roots, reached, packages: metadata.packages.filter(pkg => reached.has(pkg.id)) };
}

function assertCompilerProfile(selected) {
  for (const [family, version] of [[/^wasmtime(?:-|$)/, '36.0.20'], [/^cranelift-/, '0.123.20']]) {
    const members = selected.filter(pkg => family.test(pkg.name));
    assert(members.length > 0, `Missing compiler family: ${family}`);
    for (const pkg of members) assert.equal(pkg.version, version, `Uncorrected compiler: ${pkg.name}`);
  }
  const root = selected.filter(pkg => pkg.name === 'polkadot-omni-node');
  assert.equal(root.length, 1, 'Ambiguous Omni root');
  assert(root[0].features.includes('runtime-benchmarks'), 'Missing Omni runtime-benchmarks');
}

function graphSelection(metadata, text) {
  const { nodes, roots, reached, packages } = treeClosure(metadata, text);
  const selected = packages.map(pkg => ({
    id: pkg.id, name: pkg.name, version: pkg.version, source: pkg.source,
    manifest: pkg.manifest_path, features: nodes.get(pkg.id).features,
    parents: packages.filter(parent => nodes.get(parent.id).deps.some(dep => dep.pkg === pkg.id &&
      dep.dep_kinds.some(kind => kind.kind === null || kind.kind === 'build'))).map(parent => parent.id),
  })).sort((a, b) => a.id.localeCompare(b.id));
  return { selected, reached, roots };
}

function graph(work, label) {
  const metadata = read(path.join(work, `${label}-metadata.json`));
  const { selected, reached } = graphSelection(metadata, fs.readFileSync(path.join(work, `${label}-tree.txt`), 'utf8'));
  if (label === 'candidate') {
    assertCompilerProfile(selected);
    assertProviderSource(path.join(work, 'vendor'));
    assertProviderGraph(work, selected);
    providerLock(work);
    assertRetainedGraph(work, metadata, selected);
    const cryptos = selected.filter(pkg => pkg.name === 'crypto-bigint');
    assert(cryptos.length > 0, 'Missing Crypto in Omni closure');
    for (const pkg of cryptos) {
      assert.equal(pkg.version, '0.5.5');
      assert.equal(pkg.source, null, 'Registry Crypto remains reachable');
      assert.equal(pkg.manifest, path.join(work, 'vendor/crypto-bigint/Cargo.toml'));
    }
    for (const name of patches.slice(1)) {
      const version = name === 'hickory-proto' ? '0.24.4' : '0.25.4';
      for (const pkg of selected.filter(pkg => pkg.name === name && pkg.version === version))
        assert.equal(pkg.manifest, path.join(work, `vendor/${name}/Cargo.toml`));
    }
    assert.equal(digest(path.join(work, 'sdk', macro)), corrected);
    const macros = selected.filter(pkg => pkg.name === 'sp-api-proc-macro');
    assert.equal(macros.length, 1, 'Ambiguous client macro in node closure');
    assert.equal(macros[0].version, '15.0.0');
    assert.equal(macros[0].source, null);
    assert.equal(macros[0].manifest, path.join(work, 'sdk/substrate/primitives/api/proc-macro/Cargo.toml'));
    const ct = selected.find(pkg => pkg.name === 'ctutils');
    assert.equal(ct?.version, '0.4.8');
    assert.equal(ct.source, 'registry+https://github.com/rust-lang/crates.io-index');
    assert(!ct.features.includes('default'), 'ctutils default features unexpectedly enabled');
    const cmov = selected.filter(pkg => pkg.name === 'cmov');
    assert.equal(cmov.length, 1);
    assert.equal(cmov[0].version, '0.5.4');
    assert.equal(cmov[0].source, 'registry+https://github.com/rust-lang/crates.io-index');
    for (const name of patches.slice(1)) {
      assert(selected.some(pkg => pkg.name === name && pkg.source === null), `Reviewed ${name} patch unused`);
    }
  }
  save(path.join(work, `${label}-closure.json`), {
    scope: 'Actual host-target Omni Cargo tree normal/build closure and features, joined to full workspace metadata; not executed calls or whole SDK ownership',
    libp2pIdentity: selected.filter(pkg => pkg.name === 'libp2p-identity').map(pkg => ({ id: pkg.id, features: pkg.features, secp256k1Selected: pkg.features.includes('secp256k1') })),
    p256Callers: selected.filter(pkg => pkg.name === 'p256'),
    count: reached.size, packages: selected,
  });
}

// This is an explicit exploratory composition, not a caller-extensible policy.
const compositionPatches = [
  ['hickory-proto-026', 'hickory-proto', '8d96022d321d8e20f7c3d846a424d0f6a0890295129b37a52044219ba3c80ecd'],
  ['lru-0.7.8', 'lru', '581dc40b8231a11b4082a1a5503e6b6a904dc713049a63e69f27d5080dbfc873'],
  ['lru-0.12.3', 'lru', 'ba866e50566f1dd7561507e5f531ba355cd6140f09050477cff209fa2cee4d3e'],
  ['memmap2-0.5.10', 'memmap2', 'cbf8d835df0ae240cd6ce717346d698eca65f15319d84053c5a40372415d2c9d'],
];

const compositionSources = [
  ['hickory-proto-026', 'adc588665b22255b084b031abc3ea2682a358855d6222dec544aca5081250ba9'],
  ['lru-0.7.8', 'e8ac2462a97ceb9f27f7332a08ac44ddec47d658187c968453e30099dbd17429'],
  ['lru-0.12.3', 'a55deff7910bc57f656e2ae57d92dd44c17bafd5b95e69f804645ef121a763d8'],
  ['memmap2-0.5.10', 'c31931c8dfc90c2b685763834d8150a472293fe4846ce94c66ded547f71bba62'],
  ['hickory-proto', '4f192287f05b80e81bffe1c879ffd6fb8bc0fd258f3b7c703dcdaefbdb56f2e8'],
];

function assertCompositionSources(work) {
  for (const [dir, expected] of compositionSources)
    assert.equal(hash(JSON.stringify(packageSourceInventory(path.join(work, 'vendor', dir)))), expected, `Changed composed source: ${dir}`);
}

function composePatches(work) {
  providerLock(work);
  assertCompositionSources(work);
  const file = path.join(work, 'sdk/Cargo.toml');
  const before = fs.readFileSync(file, 'utf8');
  assert.equal((before.match(/^\[patch\.crates-io\]$/gm) || []).length, 1);
  for (const [dir, , expected] of compositionPatches)
    assert.equal(digest(path.join(work, 'vendor', dir, 'Cargo.toml')), expected, `Changed imported manifest: ${dir}`);
  fs.writeFileSync(file, before + compositionPatches.map(([dir, name]) =>
    `${dir.replaceAll('.', '-')} = { package = "${name}", path = "../vendor/${dir}" }\n`).join(''));
}

function composeMinimums(work) {
  const file = path.join(work, 'sdk/Cargo.toml');
  let text = fs.readFileSync(file, 'utf8');
  for (const [name, from, to] of [
    ['anyhow', '1.0.81', '1.0.103'], ['memmap2', '0.9.3', '0.9.11'],
    ['rustix', '1.0.3', '1.1.6'], ['tokio', '1.45.0', '1.53.3'],
    ['tracing-subscriber', '=0.3.19', '=0.3.20'],
  ]) {
    const old = `${name} = { version = "${from}"`;
    assert.equal(text.split(old).length, 2, `Changed manifest minimum: ${name}`);
    text = text.replace(old, `${name} = { version = "${to}"`);
  }
  fs.writeFileSync(file, text);
}

function composeRetain(work) {
  const file = path.join(work, 'sdk/Cargo.lock');
  const before = fs.readFileSync(file, 'utf8');
  const blocks = before.split('[[package]]');
  const field = (block, key) => new RegExp(`^${key} = "([^"]+)"`, 'm').exec(block)?.[1];
  // Retain all eight still-existing parent choices; replaced rustix1 is obsolete.
  // Retain every unrelated multi-range edge found by the complete workspace
  // comparison, not only the nine historical named choices.
  const choices = parentSelections.filter(([name, version]) => name !== 'rustix' || version !== '1.0.8')
    .map(([name, version, dep, , to]) => [name, version, dep, to]);
  choices.push(
    ['prost-derive', '0.12.6', 'itertools', '0.11.0'],
    ['alloy-rpc-types-eth', '1.8.3', 'itertools', '0.13.0'],
    ['alloy-transport-http', '1.8.3', 'itertools', '0.13.0'],
    ['prost-build', '0.14.1', 'itertools', '0.13.0'],
    ['prost-derive', '0.13.5', 'itertools', '0.13.0'],
    ['prost-derive', '0.14.1', 'itertools', '0.13.0'],
    ['num_enum_derive', '0.7.6', 'proc-macro-crate', '1.3.1'],
    ['hyper-util', '0.1.17', 'socket2', '0.5.9'],
    ['quinn', '0.11.9', 'socket2', '0.5.9'],
    ['quinn-udp', '0.6.1', 'socket2', '0.5.9'],
  );
  for (const [name, version, dep, to] of choices) {
    const matches = blocks.map((block, index) => ({ block, index })).filter(({ block }) =>
      field(block, 'name') === name && field(block, 'version') === version);
    assert.equal(matches.length, 1, `Missing retained composition parent: ${name}@${version}`);
    const { block, index } = matches[0];
    assert.equal(field(block, 'source'), registry);
    assert(blocks.some(b => field(b, 'name') === dep && field(b, 'version') === to), `Missing retained target: ${dep}@${to}`);
    const edge = new RegExp(`\n "${dep} [^"]+",\n`, 'g');
    assert.equal([...block.matchAll(edge)].length, 1, `Missing or ambiguous retained edge: ${name}`);
    blocks[index] = block.replace(edge, `\n "${dep} ${to}",\n`);
  }
  fs.writeFileSync(file, blocks.join('[[package]]'));
  save(path.join(work, 'composed-retained-parents.json'), { choices, obsolete: 'rustix@1.0.8 replaced by reviewed1.1.6' });
}

// Measured exploratory identity only. Independent acceptance and the parent's
// final Native prerequisite guard are still required; these pins confer neither.
const composedIdentity = {
  manifest: 'e4fca58f4fb0e1bc1edc87bfdc4c55e43087ff377940403d7ad18c7568d3f81a',
  lock: '4930b498b00c8b6820da65a1ed08c5ce3c1c200dc5a4a1b019a51b1dd0efb8b0',
  sdk: '96e724553e457385400ca68ff1c2f12a6bda9970d9c072aaadd2bcae21f384a7',
  vendor: '32c3c37dcd02f86fbc2675705f89dac6d2c71df6934f8e62d818500c0229ab32',
  normal: 'f24c7440b1e01033f81435f3fd871ddeaff566a8f5496c7f580b7d3f743c7d65',
  workspace: '893cb743c3bf5a75fac73095f205b99b9104020990ad2d75bf5dcfffff885bc1',
};

// Original artifact receipts bind the raw capture, including unused Cargo output.
// Prospective source-only layouts must never be labelled as that historical tree.
const originalComposedIdentity = { ...composedIdentity,
  vendor: '048b9ec875e3eb84213bddb7d33ab8cb1d69e9106433f11bf3ffd6cefa49fa54' };

function assertComposedIdentity(actual) {
  assert.deepEqual(actual, composedIdentity, 'Unexpected exploratory composition delta (not source acceptance)');
}

function composeReport(work) {
  const before = read(path.join(work, 'candidate-metadata.json'));
  const after = read(path.join(work, 'composed-metadata.json'));
  const normalize = value => JSON.parse(JSON.stringify(value).replaceAll(work, '$WORK'));
  const key = pkg => `${pkg.name}@${pkg.version}:${pkg.source || '$LOCAL'}`;
  const oldPackages = new Map(before.packages.map(pkg => [key(pkg), pkg]));
  const newPackages = new Map(after.packages.map(pkg => [key(pkg), pkg]));
  const oldNodes = new Map(before.resolve.nodes.map(node => [node.id, node]));
  const newNodes = new Map(after.resolve.nodes.map(node => [node.id, node]));
  const project = (pkg, nodes, metadata) => {
    const names = new Map(metadata.packages.map(p => [p.id, key(p)]));
    const node = nodes.get(pkg.id);
    return { features: [...node.features].sort(), deps: node.deps.map(dep => ({
      name: dep.name, pkg: names.get(dep.pkg), kinds: dep.dep_kinds,
    })).sort((a, b) => a.name.localeCompare(b.name) || a.pkg.localeCompare(b.pkg)) };
  };
  const changed = [];
  for (const [id, pkg] of oldPackages) if (newPackages.has(id)) {
    const left = project(pkg, oldNodes, before);
    const right = project(newPackages.get(id), newNodes, after);
    if (JSON.stringify(left) !== JSON.stringify(right)) changed.push({ package: id, before: left, after: right });
  }
  const selected = read(path.join(work, 'composed-closure.json')).packages;
  assertCompilerProfile(selected);
  assertProviderSource(path.join(work, 'vendor'));
  assertProviderGraph(work, selected);
  assertCompositionSources(work);
  const required = [
    ['hickory-net', '0.26.2'], ['hickory-resolver', '0.26.2'], ['rustls', '0.23.46'],
    ['rustls-webpki', '0.103.16'], ['h2', '0.4.16'], ['rustls-native-certs', '0.8.1'],
    ['tokio', '1.53.3'], ['rustix', '1.1.6'], ['crossbeam-epoch', '0.9.20'],
    ['anyhow', '1.0.103'], ['cxx', '1.0.196'], ['cxx-build', '1.0.196'],
    ['memmap2', '0.9.11'], ['zstd', '0.13.4'], ['zstd-safe', '7.4.0'],
    ['zstd-sys', '2.1.2+zstd.1.5.7'], ['tracing-subscriber', '0.3.20'],
    ['ctutils', '0.4.8'], ['cmov', '0.5.4'],
  ];
  for (const [name, version] of required) assert(selected.some(p => p.name === name && p.version === version), `Missing selected remedy: ${name}@${version}`);
  for (const [dir, name] of compositionPatches) assert(selected.some(p => p.name === name && p.source === null &&
    p.manifest === path.join(work, 'vendor', dir, 'Cargo.toml')), `Unused local remedy: ${dir}`);
  assert.equal(digest(path.join(work, 'sdk', macro)), corrected);
  assert(!selected.some(p => p.name === 'hickory-proto' && p.version === '0.24.4' && p.features.includes('text-parsing')));
  for (const [name, version, feature] of [['keccak', '0.1.4', 'asm'], ['rand', '0.8.5', 'log'], ['rand', '0.9.0', 'log']]) {
    const packages = selected.filter(p => p.name === name && p.version === version);
    assert.equal(packages.length, 1);
    assert(!packages[0].features.includes(feature), `Unreviewed feature: ${name}/${feature}`);
  }
  const identity = {
    manifest: digest(path.join(work, 'sdk/Cargo.toml')), lock: digest(path.join(work, 'sdk/Cargo.lock')),
    sdk: hash(JSON.stringify(inventory(path.join(work, 'sdk')))),
    vendor: hash(JSON.stringify(inventory(path.join(work, 'vendor')))),
    normal: hash(JSON.stringify(normalize(selected))), workspace: hash(JSON.stringify(normalize(after.resolve))),
  };
  assertComposedIdentity(identity);
  const files = ['sdk/Cargo.toml', 'sdk/Cargo.lock', 'composed-metadata.json', 'composed-tree.txt', 'composed-closure.json'];
  save(path.join(work, 'composition-report.json'), normalize({
    qualification: 'Exploratory full SDK composition; independent complete source/graph review required before freeze or build',
    identity, files: files.map(file => [file, digest(path.join(work, file))]),
    sourceInventories: ['sdk', 'vendor'].map(dir => [dir, hash(JSON.stringify(inventory(path.join(work, dir))))]),
    required, added: [...newPackages].filter(([id]) => !oldPackages.has(id)).map(([, pkg]) => pkg),
    removed: [...oldPackages].filter(([id]) => !newPackages.has(id)).map(([, pkg]) => pkg),
    unchangedParentDeltas: changed,
    normalParentDeltas: (() => {
      const old = read(path.join(work, 'candidate-closure.json')).packages;
      const identity = p => `${p.name}@${p.version}:${p.source || '$LOCAL'}`;
      const delta = [];
      for (const pkg of old) {
        const current = selected.find(p => identity(p) === identity(pkg));
        if (!current) continue;
        if (JSON.stringify(pkg.features) !== JSON.stringify(current.features) ||
            JSON.stringify([...pkg.parents].sort()) !== JSON.stringify([...current.parents].sort()))
          delta.push({ package: identity(pkg), before: pkg, after: current });
      }
      return delta;
    })(),
    normalGraphSha256: hash(JSON.stringify(normalize(selected))),
    workspaceGraphSha256: hash(JSON.stringify(normalize(after.resolve))),
    vendor: inventory(path.join(work, 'vendor')),
  }));
}

// Source preflight deliberately has no build/admission authority. These fixed
// accepted composition pins cannot be replaced by a caller-provided digest.
const sourceConfigSha256 = 'b19bf3b1b8fe09e7af28738a31dac7584490c7e97457b6372363351fc87f49f5';
function sourceConfiguration(sdk, env = process.env, home = os.userInfo().homedir) {
  for (const [name, value] of Object.entries(env)) {
    assert(!(name.startsWith('CARGO_') && !/^(CARGO_BUILD_JOBS|CARGO_TARGET_DIR|CARGO_NET_OFFLINE|CARGO_TERM_[A-Z_]+|CARGO_HOME)$/.test(name)) &&
      !/^(RUSTFLAGS|CARGO_ENCODED_RUSTFLAGS|RUSTDOCFLAGS|CARGO_ENCODED_RUSTDOCFLAGS|RUSTC|RUSTDOC|RUSTC_WRAPPER|RUSTC_WORKSPACE_WRAPPER|RUSTC_BOOTSTRAP)$/.test(name),
    `Unsupported source compiler/configuration override: ${name}`);
    if (name.startsWith('WASM_')) assert(
      (name === 'WASM_BUILD_TOOLCHAIN' && value === '1.94.1') ||
      (name === 'WASM_BUILD_WORKSPACE_HINT' && value === sdk), `Unsupported source Wasm override: ${name}`);
  }
  assert.equal(env.HOME ?? home, home, 'Unsupported source HOME');
  assert.equal(env.CARGO_HOME ?? path.join(home, '.cargo'), path.join(home, '.cargo'), 'Unsupported source CARGO_HOME');
  assert.equal(env.RUSTUP_HOME ?? path.join(home, '.rustup'), path.join(home, '.rustup'), 'Unsupported source RUSTUP_HOME');
  assert.equal(env.RUSTUP_TOOLCHAIN ?? '1.94.1', '1.94.1', 'Unsupported source RUSTUP_TOOLCHAIN');
  assert(!Object.hasOwn(env, 'SKIP_WASM_BUILD'), 'Unsupported source SKIP_WASM_BUILD');
  const reviewed = path.join(sdk, '.cargo/config.toml');
  const configs = new Set(['config', 'config.toml'].map(name => path.join(home, '.cargo', name)));
  for (let dir = sdk; ; dir = path.dirname(dir)) {
    for (const name of ['config', 'config.toml']) configs.add(path.join(dir, '.cargo', name));
    if (dir === path.dirname(dir)) break;
  }
  for (const file of configs) {
    if (!fs.existsSync(file)) { assert.notEqual(file, reviewed, 'Missing source Cargo config'); continue; }
    assert.equal(file, reviewed, `Unreviewed source Cargo config: ${file}`);
    assert(fs.lstatSync(file).isFile() && !fs.lstatSync(file).isSymbolicLink(), 'Source Cargo config substitution');
    assert.equal(fs.realpathSync(file), file, 'Source Cargo config path substitution');
    assert.equal(digest(file), sourceConfigSha256, 'Changed source Cargo config');
  }
  return { home, cargoHome: path.join(home, '.cargo'), rustupHome: path.join(home, '.rustup'),
    configs: [[reviewed, sourceConfigSha256]] };
}

function composedSourceIdentity(sourceWork, metadata, selected) {
  const normalize = value => JSON.parse(JSON.stringify(value).replaceAll(sourceWork, '$WORK'));
  return {
    manifest: digest(path.join(sourceWork, 'sdk/Cargo.toml')), lock: digest(path.join(sourceWork, 'sdk/Cargo.lock')),
    sdk: hash(JSON.stringify(inventory(path.join(sourceWork, 'sdk')))),
    vendor: hash(JSON.stringify(inventory(path.join(sourceWork, 'vendor')))),
    normal: hash(JSON.stringify(normalize(selected))), workspace: hash(JSON.stringify(normalize(metadata.resolve))),
  };
}

const sourceRole = { package: 'polkadot-omni-node', features: ['runtime-benchmarks'], target: 'x86_64-unknown-linux-gnu',
  edges: 'normal,build', toolchain: '1.94.1', profile: 'production: opt3, unwind, fat LTO, codegen-units 1' };

// Isolated candidate identity only. It neither accepts nor changes the stable2609-2 route.
const candidate2611Source = {
  tag: 'polkadot-stable2611',
  tagObject: 'ddf95c4d217c5c8f30d3b09c789cc907bf106461',
  commit: 'ab6dc25243abd566abec27f3024e80b104759edc',
  tree: 'd4b8e125611a3290390bb9aeb1284a2c99019701',
  manifest: '6e06e00d939e4767b6c2c7964512f7b70d41324fb5f80c510a0a81d77019061c',
  lock: '329abb95d125e91415376bd1f460c94c8c1a636a13a2d8ff934697da588b6a78',
  nodeVersion: '1.26.0',
};
const candidate2611NodeVersionSource = 'polkadot/node/primitives/src/lib.rs';

// Explicit candidate graph lock variants. The default candidate graph CLI
// accepts only the provider-only lock; the reviewed Wasmtime family update is
// selected only by the explicit --candidate-wasmtime-36-0-24 opt-in.
const candidate2611ProviderOnlyLock = '4f981fde2ef304475c783ad2ec9cdb81d0be36b6d3472a397caa126d842f644f';
const candidate2611WasmtimeFamilyLock = 'fe9f07d66fb3b26480e390840c02ccb22f316a2720f0df2e846ba329e59e8bf9';
const candidate2611FamilySource = fileURLToPath(new URL('./inputs/wasmtime-36.0.24.toml', import.meta.url));
const candidate2611SharedVendor = fileURLToPath(new URL(`../template/vendor/${provider2611Dir}`, import.meta.url));
// Independent digest of the changed family tuples (name, old/new version and
// checksum) derived from the explicit baseline and pinned historical compiler inputs.
const candidate2611WasmtimeFamilyTupleDigest = '484b2a0741bb53268b22d9762d4338ae1c39f0ed8106198822fae7b666e86820';
const candidate2611FamilyPins = { text: candidate2611WasmtimeFamilyLock, baseline: candidate2611ProviderOnlyLock,
  tuples: candidate2611WasmtimeFamilyTupleDigest, source: null };
const candidate2611MaterializationPins = { providerOnlyLock: candidate2611ProviderOnlyLock,
  family: candidate2611FamilyPins };
// The shared-vendor patch is bound to the exact materialized Wasmtime-family
// sdk root only; all digests are internal constants, never caller inputs.
const candidate2611SharedVendorPatchFile = fileURLToPath(new URL('./inputs/omni-2611-shared-vendor.patch', import.meta.url));
const candidate2611SharedVendorPatchDigest = 'f8f3dadbc9b79278779a81ea3724b7a4561f648f7296c10af3608a58a1a48f0f';
const candidate2611SharedVendorPatchSpec = Object.freeze({
  patchFile: candidate2611SharedVendorPatchFile,
  patchSha256: candidate2611SharedVendorPatchDigest,
  pre: Object.freeze({
    manifest: '63f54e7606382b83f2cf16d23087f20aff7883ca6656fe2efd1d50f58cfa7f2c',
    lock: 'fe9f07d66fb3b26480e390840c02ccb22f316a2720f0df2e846ba329e59e8bf9',
  }),
  post: Object.freeze({
    manifest: '6c141c6f6f81166211f0a12f34a0053c5542d1d50f66f3adc1b2003f3c8fdbaa',
    lock: 'df27e9e853d9d992cb8b6499bcd3013b442cc53fe70696fccc9a13bb0e8d2880',
  }),
});
// Seven shared package roots referenced by the candidate Wasmtime-family
// shared-vendor patch. The combined digest is SHA-256 over sorted
// [packageRoot, packageSourceInventory(root)] pairs; package-root Cargo output
// and VCS metadata are excluded only at the package root.
const candidate2611VendorSource = fileURLToPath(new URL('../template/vendor', import.meta.url));
const candidate2611SharedVendorPackageRoots = Object.freeze([
  'crypto-bigint',
  'hickory-proto',
  'lru-0.12.3',
  'lru-0.7.8',
  'memmap2-0.5.10',
  provider2611Dir,
  'webpki-roots',
]);
const candidate2611SharedVendorInventoryDigest = 'ce35ffc965139359e23e89de1331b44316a8162350d2298ba2f1f024485dc0dc';
const candidate2611SharedVendorSelection = Object.freeze({
  source: candidate2611VendorSource,
  roots: candidate2611SharedVendorPackageRoots,
  digest: candidate2611SharedVendorInventoryDigest,
});
// Active Linux host-target Omni tree identities and feature sets measured by
// the locked runtime-benchmarks graph capture. Both lru versions are local;
// hickory-proto and memmap2 keep same-name registry variants in the tree,
// while other registry versions remain metadata-only workspace resolution.
const candidate2611ActiveLocalProviders = [
  ['crypto-bigint', '0.5.5', 'crypto-bigint', ['generic-array', 'rand_core', 'zeroize']],
  ['hickory-proto', '0.24.4', 'hickory-proto', ['mdns', 'socket2', 'tokio', 'tokio-runtime']],
  ['lru', '0.7.8', 'lru-0.7.8', ['default', 'hashbrown']],
  ['lru', '0.12.3', 'lru-0.12.3', ['default', 'hashbrown']],
  ['memmap2', '0.5.10', 'memmap2-0.5.10', []],
  [provider, '0.7.0', provider2611Dir, ['vendored']],
  ['webpki-roots', '0.25.4', 'webpki-roots', []],
];
const candidate2611ActiveRegistryProviders = [
  ['hickory-proto', '0.26.4', ['access-control', 'std']],
  ['memmap2', '0.9.3', []],
];
const candidate2611MetadataOnlyProviders = [
  ['hickory-proto', '0.25.2', ['futures-io', 'std', 'tokio']],
  ['lru', '0.16.3', ['default', 'hashbrown']],
  ['webpki-roots', '0.26.3', []],
];
const candidate2611CompilerName = /^(?:wasmtime(?:-|$)|cranelift-|pulley-|winch-)/;
const candidate2611WasmtimeFamily = [
  ['cranelift-assembler-x64', '0.123.19', '0.123.24'],
  ['cranelift-assembler-x64-meta', '0.123.19', '0.123.24'],
  ['cranelift-bforest', '0.123.19', '0.123.24'],
  ['cranelift-bitset', '0.123.19', '0.123.24'],
  ['cranelift-codegen', '0.123.19', '0.123.24'],
  ['cranelift-codegen-meta', '0.123.19', '0.123.24'],
  ['cranelift-codegen-shared', '0.123.19', '0.123.24'],
  ['cranelift-control', '0.123.19', '0.123.24'],
  ['cranelift-entity', '0.123.19', '0.123.24'],
  ['cranelift-frontend', '0.123.19', '0.123.24'],
  ['cranelift-isle', '0.123.19', '0.123.24'],
  ['cranelift-native', '0.123.19', '0.123.24'],
  ['cranelift-srcgen', '0.123.19', '0.123.24'],
  ['pulley-interpreter', '36.0.19', '36.0.24'],
  ['pulley-macros', '36.0.19', '36.0.24'],
  ['wasmtime', '36.0.19', '36.0.24'],
  ['wasmtime-environ', '36.0.19', '36.0.24'],
  ['wasmtime-internal-asm-macros', '36.0.19', '36.0.24'],
  ['wasmtime-internal-cache', '36.0.19', '36.0.24'],
  ['wasmtime-internal-cranelift', '36.0.19', '36.0.24'],
  ['wasmtime-internal-fiber', '36.0.19', '36.0.24'],
  ['wasmtime-internal-jit-debug', '36.0.19', '36.0.24'],
  ['wasmtime-internal-jit-icache-coherence', '36.0.19', '36.0.24'],
  ['wasmtime-internal-math', '36.0.19', '36.0.24'],
  ['wasmtime-internal-slab', '36.0.19', '36.0.24'],
  ['wasmtime-internal-unwinder', '36.0.19', '36.0.24'],
  ['wasmtime-internal-versioned-export-macros', '36.0.19', '36.0.24'],
  ['wasmtime-internal-winch', '36.0.19', '36.0.24'],
  ['winch-codegen', '36.0.19', '36.0.24'],
];

function candidate2611WasmtimeFamilyTargetChecksums(sourceText) {
  const blocks = sourceText.split('[[package]]');
  const field = (block, name) => new RegExp(`^${name} = "([^"]+)"`, 'm').exec(block)?.[1];
  const familyBlocks = blocks.filter(block => {
    const name = field(block, 'name');
    return name && candidate2611CompilerName.test(name);
  });
  const expectedNames = candidate2611WasmtimeFamily.map(([name]) => name).sort();
  const targets = new Map();
  for (const [name, , newVersion] of candidate2611WasmtimeFamily) {
    const matches = familyBlocks.filter(block => field(block, 'name') === name && field(block, 'version') === newVersion);
    assert.equal(matches.length, 1, `Missing or duplicate candidate family source: ${name}@${newVersion}`);
    assert.equal(field(matches[0], 'source'), registry,
      `Changed candidate family source registry: ${name}@${newVersion}`);
    const checksums = [...matches[0].matchAll(/^checksum = "([^"]+)"$/gm)].map(match => match[1]);
    assert.equal(checksums.length, 1, `Missing or duplicate candidate family source checksum: ${name}@${newVersion}`);
    targets.set(name, checksums[0]);
  }
  assert.equal(familyBlocks.length, expectedNames.length, 'Unexpected candidate Wasmtime family source membership');
  assert.deepEqual(familyBlocks.map(block => field(block, 'name')).sort(), expectedNames,
    'Unexpected candidate Wasmtime family source membership');
  return targets;
}

function candidate2611DeriveWasmtimeFamilyLock(baseline, sourceText,
  expectedTuples = candidate2611WasmtimeFamilyTupleDigest,
  expectedFamily = candidate2611WasmtimeFamilyLock) {
  const targets = candidate2611WasmtimeFamilyTargetChecksums(sourceText);
  const field = (block, name) => new RegExp(`^${name} = "([^"]+)"`, 'm').exec(block)?.[1];
  const rawBlocks = baseline.split('[[package]]');
  const family = rawBlocks.map((block, index) => ({ block, index })).filter(({ block }) => {
    const name = field(block, 'name');
    return name && candidate2611CompilerName.test(name);
  });
  const expectedNames = candidate2611WasmtimeFamily.map(([name]) => name).sort();
  assert.equal(family.length, expectedNames.length, 'Unexpected candidate Wasmtime family membership');
  assert.deepEqual(family.map(({ block }) => field(block, 'name')).sort(), expectedNames,
    'Unexpected candidate Wasmtime family membership');
  const derived = [...rawBlocks];
  const tuples = [];
  for (const [name, oldVersion, newVersion] of candidate2611WasmtimeFamily) {
    const matches = family.filter(({ block }) => field(block, 'name') === name);
    assert.equal(matches.length, 1, `Missing or duplicate candidate family package: ${name}`);
    const { block, index } = matches[0];
    assert.equal(field(block, 'source'), registry, `Changed candidate family source: ${name}`);
    const versions = [...block.matchAll(/^version = "([^"]+)"$/gm)].map(match => match[1]);
    const checksums = [...block.matchAll(/^checksum = "([^"]+)"$/gm)].map(match => match[1]);
    assert.equal(versions.length, 1, `Missing or duplicate candidate family version: ${name}`);
    assert.equal(checksums.length, 1, `Missing or duplicate candidate family checksum: ${name}`);
    assert.equal(versions[0], oldVersion, `Missing or duplicate candidate family version: ${name}`);
    const checksum = targets.get(name);
    tuples.push([name, oldVersion, checksums[0], newVersion, checksum]);
    derived[index] = block
      .replace(/^version = "[^"]+"$/m, `version = "${newVersion}"`)
      .replace(/^checksum = "[^"]+"$/m, `checksum = "${checksum}"`);
  }
  assert.equal(hash(JSON.stringify(tuples)), expectedTuples, 'Unexpected candidate Wasmtime family tuples');
  const lock = derived.join('[[package]]');
  assert.equal(hash(lock), expectedFamily, 'Unexpected candidate Wasmtime family lock delta');
  return lock;
}

// Builder23 and Omni reproduce the same historical family independently of
// the active workspace lock. Each caller still binds its complete output.
export function projectWasmtimeFamilyLock(baseline, expectedOutputSha256) {
  assert.equal(typeof baseline, 'string', 'Wasmtime projection baseline must be a string');
  assert.equal(typeof expectedOutputSha256, 'string',
    'Wasmtime projection requires a caller expected output SHA-256');
  assert.match(expectedOutputSha256, /^[0-9a-f]{64}$/,
    'Wasmtime projection expected output must be a SHA-256 digest');
  return candidate2611DeriveWasmtimeFamilyLock(baseline, candidate2611FamilySourceState().text,
    candidate2611WasmtimeFamilyTupleDigest, expectedOutputSha256);
}

function candidate2611ProviderFamilyLockCheck(text, baseline, sourceText,
  expectedFamily = candidate2611WasmtimeFamilyLock, expectedBaseline = candidate2611ProviderOnlyLock,
  expectedTuples = candidate2611WasmtimeFamilyTupleDigest) {
  assert.equal(hash(text), expectedFamily, 'Unexpected candidate Wasmtime family lock delta');
  assert.equal(hash(baseline), expectedBaseline, 'Unrelated candidate provider-only lock delta');
  const derived = candidate2611DeriveWasmtimeFamilyLock(baseline, sourceText, expectedTuples, expectedFamily);
  assert.equal(text, derived, 'Unexpected candidate Wasmtime family lock delta');
  return baseline;
}

function candidate2611ProviderOnlyLockBaseline(text, expected = candidate2611ProviderOnlyLock) {
  const packageHeader = `[[package]]\nname = "${provider}"\n`;
  assert.equal(text.split(packageHeader).length, 2, 'Missing or duplicate provider lock');
  const header = packageHeader + 'version = "0.7.0"\n';
  const pair = `${header}source = "${registry}"\nchecksum = "${provider2611Archive}"\n`;
  assert.equal(text.split(pair).length, 2, 'Missing or duplicate 0.7.0 provider lock source/checksum');
  const baseline = text.replace(pair, header);
  assert.equal(hash(baseline), expected, 'Unexpected candidate provider-only lock delta');
  return baseline;
}

function candidate2611RestoreStagedLock(stagedLock, pristineLock, expectedPristine, wasmtimeFamily = false,
  family = candidate2611FamilyPins) {
  assert.equal(typeof wasmtimeFamily, 'boolean', 'Candidate Wasmtime family opt-in must be boolean');
  if (wasmtimeFamily) {
    const baseline = candidate2611ProviderOnlyLockBaseline(pristineLock, family.baseline);
    const restored = candidate2611ProviderFamilyLockCheck(stagedLock, baseline,
      family.source ?? candidate2611FamilySourceState().text,
      family.text, family.baseline, family.tuples);
    assert.equal(restoreProviderLock(restored, '0.7.0', provider2611Archive, expectedPristine), pristineLock,
      'Candidate graph lock differs beyond exact provider restoration');
    return;
  }
  assert.equal(restoreProviderLock(stagedLock, '0.7.0', provider2611Archive, expectedPristine), pristineLock,
    'Candidate graph lock differs beyond exact provider restoration');
}

function candidate2611SourceIdentity(root, expected = candidate2611Source) {
  assert.equal(fs.realpathSync(root), root, 'Candidate source must be canonical');
  const git = (args, failure = `Candidate source git failed: ${args.join(' ')}`) => {
    const result = spawnSync('git', ['-c', 'protocol.allow=never', '--no-optional-locks', '-C', root, ...args], {
      encoding: 'utf8', env: { ...process.env, GIT_ALLOW_PROTOCOL: '', GIT_TERMINAL_PROMPT: '0' } });
    assert.equal(result.status, 0, `${failure}: ${result.error ?? result.stderr}`);
    return result.stdout;
  };
  const commit = git(['rev-parse', 'HEAD']).trim();
  assert.equal(commit, expected.commit, 'Candidate SDK commit drift');
  const tree = git(['rev-parse', 'HEAD^{tree}']).trim();
  assert.equal(tree, expected.tree, 'Candidate SDK tree drift');
  const tagRef = `refs/tags/${expected.tag}`;
  const tagObject = git(['rev-parse', '--verify', tagRef], 'Candidate SDK tag drift').trim();
  const tagType = git(['cat-file', '-t', tagRef], 'Candidate SDK tag drift').trim();
  assert.equal(tagType, 'tag', 'Candidate SDK tag type drift');
  assert.equal(tagObject, expected.tagObject, 'Candidate SDK tag object drift');
  const tagCommit = git(['rev-parse', '--verify', `${tagRef}^{commit}`], 'Candidate SDK tag drift').trim();
  assert.equal(tagCommit, expected.commit, 'Candidate SDK tag commit drift');
  const manifest = digest(path.join(root, 'Cargo.toml'));
  assert.equal(manifest, expected.manifest, 'Candidate SDK manifest drift');
  const lock = digest(path.join(root, 'Cargo.lock'));
  assert.equal(lock, expected.lock, 'Candidate SDK lock drift');
  const nodeVersion = /^pub const NODE_VERSION: &'static str = "([^"]+)";$/m
    .exec(fs.readFileSync(path.join(root, candidate2611NodeVersionSource), 'utf8'))?.[1];
  assert.equal(nodeVersion, expected.nodeVersion, 'Candidate SDK node version drift');
  assert.equal(git(['status', '--porcelain=v1', '--ignored', '--untracked-files=all']).trim(), '', 'Candidate SDK worktree drift');
  return { tag: expected.tag, tagObject, commit, tree, manifest, lock, nodeVersion };
}

function candidate2611SourceCheck(root, expected = candidate2611Source) {
  return candidate2611SourceIdentity(root, expected);
}

function candidate2611PatchedManifest(pristine) {
  assert(!/^str0m-openssl\s*=/m.test(pristine), 'Pristine candidate manifest already patches provider');
  const patchLine = `${provider} = { path = "../vendor/${provider2611Dir}" }\n`;
  const tables = pristine.match(/^\[patch\.crates-io\]$/gm) || [];
  assert(tables.length <= 1, 'Duplicate patch table in pristine candidate manifest');
  if (tables.length === 0) return `${pristine}\n[patch.crates-io]\n${patchLine}`;
  assert.equal(pristine.split('[patch.crates-io]\n').length, 2, 'Candidate manifest patch table must end with newline');
  return pristine.replace('[patch.crates-io]\n', `[patch.crates-io]\n${patchLine}`);
}

function candidate2611CanonicalDirectory(dir, label) {
  assert(typeof dir === 'string' && path.isAbsolute(dir), `${label} must be an absolute path`);
  const stat = fs.lstatSync(dir, { throwIfNoEntry: false });
  assert(stat?.isDirectory() && !stat.isSymbolicLink(), `${label} must be a plain directory`);
  assert.equal(fs.realpathSync(dir), dir, `${label} must be canonical`);
  return stat;
}

function candidate2611StagedGraphInputs(graphRoot, pristine, expected = candidate2611Source, wasmtimeFamily = false,
  family = candidate2611FamilyPins) {
  assert.equal(typeof wasmtimeFamily, 'boolean', 'Candidate Wasmtime family opt-in must be boolean');
  const identity = candidate2611SourceIdentity(pristine, expected);
  candidate2611CanonicalDirectory(graphRoot, 'Candidate graph root');
  const sdk = path.join(graphRoot, 'sdk');
  const vendor = path.join(graphRoot, 'vendor');
  const providerDir = path.join(vendor, provider2611Dir);
  const sdkStat = candidate2611CanonicalDirectory(sdk, 'Staged candidate sdk');
  const providerStat = candidate2611CanonicalDirectory(providerDir, 'Staged candidate provider vendor');
  assert.notEqual(sdk, providerDir, 'Staged sdk and provider vendor must be distinct');
  assert(!sdk.startsWith(providerDir + path.sep) && !providerDir.startsWith(sdk + path.sep),
    'Staged sdk and provider vendor must be non-nested');
  assert(!(sdkStat.dev === providerStat.dev && sdkStat.ino === providerStat.ino),
    'Staged sdk and provider vendor must be distinct directories');
  for (const [dir, label] of [[sdk, 'Staged candidate sdk'], [providerDir, 'Staged candidate provider vendor']]) {
    assert(!(dir === pristine || dir.startsWith(pristine + path.sep) || pristine.startsWith(dir + path.sep)),
      `${label} must be distinct from pristine candidate source`);
  }
  const sharedVendor = candidate2611SharedVendor;
  candidate2611CanonicalDirectory(sharedVendor, 'Shared 2611 provider vendor');
  assert.notEqual(providerDir, sharedVendor, 'Staged provider vendor must be distinct from shared vendor source');
  assert(!fs.lstatSync(path.join(sdk, '.git'), { throwIfNoEntry: false }), 'Staged candidate sdk must not contain .git');
  const readRegular = (file, label) => {
    const stat = fs.lstatSync(file, { throwIfNoEntry: false });
    assert(stat?.isFile() && !stat.isSymbolicLink(), `${label} must be a regular file`);
    assert.equal(fs.realpathSync(file), file, `${label} must be canonical`);
    return fs.readFileSync(file, 'utf8');
  };
  const pristineManifest = fs.readFileSync(path.join(pristine, 'Cargo.toml'), 'utf8');
  const stagedManifest = readRegular(path.join(sdk, 'Cargo.toml'), 'Staged candidate manifest');
  assert.equal(stagedManifest, candidate2611PatchedManifest(pristineManifest),
    'Candidate graph manifest differs beyond intended provider patch');
  const pristineLock = fs.readFileSync(path.join(pristine, 'Cargo.lock'), 'utf8');
  const stagedLock = readRegular(path.join(sdk, 'Cargo.lock'), 'Staged candidate lock');
  candidate2611RestoreStagedLock(stagedLock, pristineLock, expected.lock, wasmtimeFamily, family);
  const sharedInventory = inventory(sharedVendor);
  assert.equal(hash(JSON.stringify(sharedInventory)), provider2611VendorInventory, 'Changed shared 2611 provider vendor');
  const graphInventory = inventory(graphRoot);
  const subInventory = (entries, dir) => {
    const prefix = dir + path.sep;
    return entries.filter(([name]) => name.startsWith(prefix))
      .map(([name, ...entry]) => [name.slice(prefix.length), ...entry]);
  };
  const stagedProviderInventory = subInventory(graphInventory, path.join('vendor', provider2611Dir));
  assert.deepEqual(stagedProviderInventory, sharedInventory, 'Candidate provider vendor differs from shared vendor');
  const pristineInventory = inventory(pristine);
  const stagedSdkInventory = subInventory(graphInventory, 'sdk');
  const withoutRootManifestAndLock = ([name]) => name !== 'Cargo.toml' && name !== 'Cargo.lock';
  assert.deepEqual(stagedSdkInventory.filter(withoutRootManifestAndLock),
    pristineInventory.filter(withoutRootManifestAndLock),
    'Staged candidate sdk differs from pristine source beyond root Cargo.toml/Cargo.lock');
  return { identity, pristine, graphRoot, sdk, vendor, providerDir, sharedVendor,
    snapshots: { pristine: pristineInventory, graph: graphInventory, shared: sharedInventory } };
}

function candidate2611FamilySourceState() {
  const stat = fs.lstatSync(candidate2611FamilySource, { throwIfNoEntry: false });
  assert(stat?.isFile() && !stat.isSymbolicLink(), 'Candidate family input must be a regular file');
  assert.equal(fs.realpathSync(candidate2611FamilySource), candidate2611FamilySource,
    'Candidate family input must be canonical');
  const bytes = fs.readFileSync(candidate2611FamilySource);
  const sha256 = hash(bytes);
  assert.equal(sha256, '0fbbea797e7a3adf1d1a1dd14c73aadc66eb083d55582f8789a197c37165e563',
    'Candidate Wasmtime 36.0.24 source identity drift');
  return { text: bytes.toString('utf8'), sha256 };
}

function candidate2611SharedVendorStagedGraphInputs(graphRoot, pristine, expected = candidate2611Source,
  wasmtimeFamily = true, pins = candidate2611MaterializationPins,
  selection = candidate2611SharedVendorSelection, patchSpec = candidate2611SharedVendorPatchSpec) {
  assert.equal(typeof wasmtimeFamily, 'boolean', 'Candidate Wasmtime family opt-in must be boolean');
  assert.equal(wasmtimeFamily, true,
    'Candidate shared-vendor graph requires --candidate-wasmtime-36-0-24');
  candidate2611CanonicalDirectory(pristine, 'Pristine candidate source');
  const identity = candidate2611SourceIdentity(pristine, expected);
  candidate2611CanonicalDirectory(graphRoot, 'Candidate graph root');
  const sdk = path.join(graphRoot, 'sdk');
  const vendor = path.join(graphRoot, 'vendor');
  candidate2611CanonicalDirectory(sdk, 'Staged candidate sdk');
  candidate2611CanonicalDirectory(vendor, 'Staged candidate graph vendor');
  const sharedEntries = candidate2611SharedVendorInventories(selection);
  const selectionSource = selection.source;
  const roots = sharedEntries.map(([name]) => name);
  for (const [input, label] of [
    [pristine, 'pristine candidate source'],
    [selectionSource, 'shared 2611 vendor source'],
    ...roots.map(name => [path.join(selectionSource, name), `shared 2611 vendor root ${name}`]),
  ]) {
    assert(graphRoot !== input && !graphRoot.startsWith(input + path.sep) &&
      !input.startsWith(graphRoot + path.sep),
      `Candidate graph root must not nest with ${label}`);
  }
  assert(!fs.lstatSync(path.join(graphRoot, '.git'), { throwIfNoEntry: false }),
    'Candidate graph root must not contain .git');
  assert(!fs.lstatSync(path.join(sdk, '.git'), { throwIfNoEntry: false }),
    'Staged candidate sdk must not contain .git');
  assert(typeof pins?.providerOnlyLock === 'string', 'Candidate provider-only lock pin required');
  const family = pins?.family;
  assert(family && typeof family === 'object', 'Candidate Wasmtime family pins required');
  const pristineManifest = fs.readFileSync(path.join(pristine, 'Cargo.toml'), 'utf8');
  const pristineLock = fs.readFileSync(path.join(pristine, 'Cargo.lock'), 'utf8');
  assert.equal(hash(candidate2611PatchedManifest(pristineManifest)), patchSpec.pre.manifest,
    'Candidate shared vendor manifest precondition drift');
  const familySource = family.source === null || family.source === undefined
    ? candidate2611FamilySourceState() : null;
  const baseline = candidate2611ProviderOnlyLockBaseline(pristineLock, family.baseline);
  const familyLock = candidate2611DeriveWasmtimeFamilyLock(baseline,
    family.source ?? familySource.text, family.tuples, family.text);
  assert.equal(hash(familyLock), patchSpec.pre.lock,
    'Candidate shared vendor lock precondition drift');
  candidate2611RestoreStagedLock(familyLock, pristineLock, expected.lock, true, family);
  const pristineInventory = inventory(pristine);
  const stage = candidate2611AssertSharedVendorGraphState(graphRoot, pristineInventory, sharedEntries,
    patchSpec, 'Candidate shared vendor');
  return { identity, pristine, graphRoot, sdk, vendor, sharedVendor: selectionSource,
    selection, sharedEntries, ...stage };
}

function candidate2611ExclusiveGraphDestination(destination, inputs) {
  assert(typeof destination === 'string' && path.isAbsolute(destination) && path.normalize(destination) === destination,
    'Candidate graph destination must be a normalized absolute path');
  ownedDirectory(path.dirname(destination));
  assert(!fs.lstatSync(destination, { throwIfNoEntry: false }), 'Refusing existing candidate graph destination');
  for (const input of inputs) {
    assert(destination !== input && !destination.startsWith(input + path.sep) && !input.startsWith(destination + path.sep),
      'Candidate graph destination must not nest with inputs');
  }
  fs.mkdirSync(destination, { mode: 0o700 });
  assert.equal(fs.realpathSync(destination), destination, 'Candidate graph destination must be canonical');
  ownedDirectory(destination);
}

function candidate2611MaterializeGraph(pristine, destination, expected = candidate2611Source,
  wasmtimeFamily = false, pins = candidate2611MaterializationPins) {
  assert.equal(typeof wasmtimeFamily, 'boolean', 'Candidate Wasmtime family opt-in must be boolean');
  candidate2611CanonicalDirectory(pristine, 'Pristine candidate source');
  const identity = candidate2611SourceIdentity(pristine, expected);
  candidate2611CanonicalDirectory(candidate2611SharedVendor, 'Shared 2611 provider vendor');
  const familySource = candidate2611FamilySourceState();
  assert(typeof pins?.providerOnlyLock === 'string', 'Candidate provider-only lock pin required');
  const family = wasmtimeFamily ? pins?.family : (pins?.family ?? candidate2611FamilyPins);
  assert(!wasmtimeFamily || (family && typeof family === 'object'), 'Candidate Wasmtime family pins required');
  const pristineBefore = inventory(pristine);
  const sharedBefore = inventory(candidate2611SharedVendor);
  candidate2611ExclusiveGraphDestination(destination, [pristine, candidate2611SharedVendor, candidate2611FamilySource]);
  const sdk = path.join(destination, 'sdk');
  const vendor = path.join(destination, 'vendor');
  const providerDir = path.join(vendor, provider2611Dir);
  copyPackageSource(pristine, sdk);
  fs.mkdirSync(vendor);
  copyPackageSource(candidate2611SharedVendor, providerDir);
  const pristineManifest = fs.readFileSync(path.join(pristine, 'Cargo.toml'), 'utf8');
  const pristineLock = fs.readFileSync(path.join(pristine, 'Cargo.lock'), 'utf8');
  const manifest = candidate2611PatchedManifest(pristineManifest);
  const baseline = candidate2611ProviderOnlyLockBaseline(pristineLock,
    wasmtimeFamily ? family.baseline : pins.providerOnlyLock);
  const lock = wasmtimeFamily
    ? candidate2611DeriveWasmtimeFamilyLock(baseline, family.source ?? familySource.text, family.tuples, family.text)
    : baseline;
  fs.writeFileSync(path.join(sdk, 'Cargo.toml'), manifest);
  fs.writeFileSync(path.join(sdk, 'Cargo.lock'), lock);
  const staged = candidate2611StagedGraphInputs(destination, pristine, expected, wasmtimeFamily, family);
  assert.deepEqual(staged.snapshots.graph, inventory(destination), 'Materialized candidate graph drifted during validation');
  assert.deepEqual(candidate2611SourceIdentity(pristine, expected), identity,
    'Pristine candidate identity changed during materialization');
  assert.deepEqual(inventory(pristine), pristineBefore, 'Pristine candidate source changed during materialization');
  assert.deepEqual(inventory(candidate2611SharedVendor), sharedBefore,
    'Shared 2611 provider vendor changed during materialization');
  assert.equal(digest(candidate2611FamilySource), familySource.sha256,
    'Candidate family input changed during materialization');
  return { ...staged, wasmtimeFamily };
}

function applySharedVendorPatchInRoot(root, spec) {
  const patchStat = fs.lstatSync(spec.patchFile, { throwIfNoEntry: false });
  assert(patchStat?.isFile() && !patchStat.isSymbolicLink(), 'Candidate shared vendor patch must be a regular file');
  assert.equal(fs.realpathSync(spec.patchFile), spec.patchFile, 'Candidate shared vendor patch must be canonical');
  assert.equal(hash(fs.readFileSync(spec.patchFile)), spec.patchSha256, 'Changed candidate 2611 shared vendor patch');
  ownedDirectory(root);
  assert(!fs.lstatSync(path.join(root, '.git'), { throwIfNoEntry: false }),
    'Disposable candidate graph root must not contain .git');
  const sdk = path.join(root, 'sdk');
  candidate2611CanonicalDirectory(sdk, 'Disposable candidate sdk root');
  assert(!fs.lstatSync(path.join(sdk, '.git'), { throwIfNoEntry: false }),
    'Disposable candidate sdk root must not contain .git');
  const manifestFile = path.join(sdk, 'Cargo.toml');
  const lockFile = path.join(sdk, 'Cargo.lock');
  const readRegular = (file, label) => {
    const stat = fs.lstatSync(file, { throwIfNoEntry: false });
    assert(stat?.isFile() && !stat.isSymbolicLink(), `${label} must be a regular file`);
    assert.equal(fs.realpathSync(file), file, `${label} must be canonical`);
    return fs.readFileSync(file);
  };
  const manifestBytes = readRegular(manifestFile, 'Disposable candidate manifest');
  const lockBytes = readRegular(lockFile, 'Disposable candidate lock');
  assert.equal(hash(manifestBytes), spec.pre.manifest, 'Candidate shared vendor manifest precondition drift');
  assert.equal(hash(lockBytes), spec.pre.lock, 'Candidate shared vendor lock precondition drift');
  const patchEnv = { ...process.env, GIT_ALLOW_PROTOCOL: '', GIT_TERMINAL_PROMPT: '0',
    GIT_CEILING_DIRECTORIES: path.dirname(root) };
  for (const name of ['GIT_DIR', 'GIT_WORK_TREE', 'GIT_INDEX_FILE', 'GIT_COMMON_DIR', 'GIT_OBJECT_DIRECTORY',
    'GIT_ALTERNATE_OBJECT_DIRECTORIES']) delete patchEnv[name];
  const gitApply = (args, failure) => {
    const result = spawnSync('git', ['-c', 'protocol.allow=never', '--no-optional-locks', 'apply', ...args], {
      cwd: root, encoding: 'utf8', env: patchEnv, maxBuffer: 8 * 1024 * 1024 });
    assert.equal(result.error, undefined, `${failure}: ${result.error?.message ?? result.error}`);
    assert.equal(result.status, 0, `${failure}: ${result.stderr || result.signal || 'git failed'}`);
  };
  gitApply(['--check', '--unidiff-zero', '--whitespace=error', spec.patchFile],
    'Candidate shared vendor patch check failed');
  try {
    gitApply(['--unidiff-zero', '--whitespace=error', spec.patchFile],
      'Candidate shared vendor patch apply failed');
    assert.equal(hash(fs.readFileSync(manifestFile)), spec.post.manifest,
      'Candidate shared vendor manifest postcondition drift');
    assert.equal(hash(fs.readFileSync(lockFile)), spec.post.lock,
      'Candidate shared vendor lock postcondition drift');
  } catch (error) {
    fs.writeFileSync(manifestFile, manifestBytes);
    fs.writeFileSync(lockFile, lockBytes);
    throw error;
  }
  assert(!fs.lstatSync(path.join(root, '.git'), { throwIfNoEntry: false }),
    'Shared vendor patch created graph .git');
  assert(!fs.lstatSync(path.join(sdk, '.git'), { throwIfNoEntry: false }),
    'Shared vendor patch created sdk .git');
  return { root, sdk, patchFile: spec.patchFile, patchSha256: spec.patchSha256,
    manifest: spec.post.manifest, lock: spec.post.lock };
}

function candidate2611ApplySharedVendorPatch(root, spec = candidate2611SharedVendorPatchSpec) {
  if (spec === candidate2611SharedVendorPatchSpec) {
    assert.equal(candidate2611SharedVendorPatchSpec.pre.lock, candidate2611WasmtimeFamilyLock,
      'Shared vendor patch preimage must match the materialized family lock');
  }
  return applySharedVendorPatchInRoot(root, spec);
}

function candidate2611SharedVendorInventories(selection = candidate2611SharedVendorSelection) {
  assert(selection && typeof selection === 'object', 'Shared 2611 vendor selection required');
  candidate2611CanonicalDirectory(selection.source, 'Shared 2611 vendor source');
  const roots = selection.roots;
  assert(Array.isArray(roots) && roots.length === 7,
    'Shared 2611 vendor selection requires exactly seven package roots');
  for (const name of roots) {
    assert(typeof name === 'string' && name.length > 0 && path.basename(name) === name &&
      name !== '.' && name !== '..', 'Shared 2611 vendor root must be one package directory name');
  }
  assert.deepEqual([...roots].sort(), roots, 'Shared 2611 vendor roots must be sorted');
  assert.equal(new Set(roots).size, 7, 'Shared 2611 vendor roots must be unique');
  const entries = roots.map(name => {
    const root = path.join(selection.source, name);
    candidate2611CanonicalDirectory(root, `Shared 2611 package root ${name}`);
    return [name, packageSourceInventory(root)];
  });
  assert.equal(hash(JSON.stringify(entries)), selection.digest,
    'Shared 2611 vendor selection digest drift');
  return entries;
}

function candidate2611SortedRows(entries) {
  return [...entries].sort(([left], [right]) => left < right ? -1 : left > right ? 1 : 0);
}

function candidate2611AssertSharedVendorGraphState(root, pristineInventory, sharedEntries, patchSpec,
  label = 'Candidate shared vendor') {
  assert(Array.isArray(sharedEntries) && sharedEntries.length === 7,
    'Shared 2611 vendor graph requires exactly seven package roots');
  const sdk = path.join(root, 'sdk');
  const vendor = path.join(root, 'vendor');
  candidate2611CanonicalDirectory(root, `${label} graph root`);
  candidate2611CanonicalDirectory(sdk, `${label} sdk`);
  candidate2611CanonicalDirectory(vendor, `${label} vendor`);
  assert(!fs.lstatSync(path.join(root, '.git'), { throwIfNoEntry: false }),
    `${label} graph must not contain .git`);
  assert(!fs.lstatSync(path.join(sdk, '.git'), { throwIfNoEntry: false }),
    `${label} sdk must not contain .git`);
  const roots = sharedEntries.map(([name]) => name);
  assert.deepEqual(fs.readdirSync(root).sort(), ['sdk', 'vendor'],
    `${label} graph has stray root paths`);
  assert.deepEqual(fs.readdirSync(vendor).sort(), [...roots].sort(),
    `${label} graph must contain exactly seven package roots`);
  for (const [file, name] of [[path.join(sdk, 'Cargo.toml'), 'Cargo.toml'],
    [path.join(sdk, 'Cargo.lock'), 'Cargo.lock']]) {
    const stat = fs.lstatSync(file, { throwIfNoEntry: false });
    assert(stat?.isFile() && !stat.isSymbolicLink(), `${label} ${name} must be a regular file`);
    assert.equal(fs.realpathSync(file), file, `${label} ${name} must be canonical`);
  }
  assert.equal(digest(path.join(sdk, 'Cargo.toml')), patchSpec.post.manifest,
    `${label} manifest postimage drift`);
  assert.equal(digest(path.join(sdk, 'Cargo.lock')), patchSpec.post.lock,
    `${label} lock postimage drift`);
  for (const [name, expectedInventory] of sharedEntries) {
    const pkgRoot = path.join(vendor, name);
    candidate2611CanonicalDirectory(pkgRoot, `${label} package root ${name}`);
    assert(!fs.lstatSync(path.join(pkgRoot, '.git'), { throwIfNoEntry: false }),
      `${label} package root must not contain .git: ${name}`);
    assert.deepEqual(packageSourceInventory(pkgRoot), expectedInventory,
      `${label} package root source drift: ${name}`);
    assert.deepEqual(inventory(pkgRoot), expectedInventory,
      label === 'Materialized shared vendor'
        ? `Stray path in materialized shared vendor package root: ${name}`
        : `${label} package root stray path: ${name}`);
  }
  const expectedSdk = pristineInventory.map(([name, value, mode]) => {
    if (name === 'Cargo.toml') return [name, patchSpec.post.manifest, mode];
    if (name === 'Cargo.lock') return [name, patchSpec.post.lock, mode];
    return [name, value, mode];
  });
  assert.deepEqual(inventory(sdk), expectedSdk,
    label === 'Materialized shared vendor'
      ? 'Materialized shared vendor graph contains stray paths or stale output'
      : `${label} sdk inventory differs from pristine source beyond root Cargo.toml/Cargo.lock postimages`);
  const expectedGraph = [
    ...expectedSdk.map(([name, ...rest]) => [path.join('sdk', name), ...rest]),
    ...sharedEntries.flatMap(([name, entries]) => entries.map(([relative, ...rest]) =>
      [path.join('vendor', name, relative), ...rest])),
  ];
  const graph = inventory(root);
  assert.deepEqual(candidate2611SortedRows(graph),
    candidate2611SortedRows(expectedGraph),
    label === 'Materialized shared vendor'
      ? 'Materialized shared vendor graph contains stray paths or stale output'
      : 'Candidate shared vendor graph contains stray paths or stale output');
  // Use the verified post-patch files, not a second walk or the provider-only snapshot.
  return { snapshots: { pristine: pristineInventory, graph, shared: sharedEntries },
    stageInventorySha256: hash(JSON.stringify(graph)) };
}

function candidate2611MaterializeSharedVendorGraph(pristine, destination, expected = candidate2611Source,
  pins = candidate2611MaterializationPins, selection = candidate2611SharedVendorSelection,
  patchSpec = candidate2611SharedVendorPatchSpec) {
  assert(typeof destination === 'string' && path.isAbsolute(destination) && path.normalize(destination) === destination,
    'Candidate graph destination must be a normalized absolute path');
  const sharedEntries = candidate2611SharedVendorInventories(selection);
  for (const input of [selection.source, ...selection.roots.map(name => path.join(selection.source, name))]) {
    assert(destination !== input && !destination.startsWith(input + path.sep) && !input.startsWith(destination + path.sep),
      'Candidate graph destination must not nest with inputs');
  }
  let materialized;
  try {
    materialized = candidate2611MaterializeGraph(pristine, destination, expected, true, pins);
    const vendor = path.join(destination, 'vendor');
    for (const name of selection.roots) {
      if (name === provider2611Dir) continue;
      copyPackageSource(path.join(selection.source, name), path.join(vendor, name));
    }
    const applied = candidate2611ApplySharedVendorPatch(destination, patchSpec);
    assert.equal(applied.manifest, patchSpec.post.manifest, 'Applied shared vendor manifest proof drift');
    assert.equal(applied.lock, patchSpec.post.lock, 'Applied shared vendor lock proof drift');
    const stage = candidate2611AssertSharedVendorGraphState(destination, materialized.snapshots.pristine,
      sharedEntries, patchSpec, 'Materialized shared vendor');
    assert.deepEqual(candidate2611SharedVendorInventories(selection), sharedEntries,
      'Shared 2611 vendor sources changed during materialization');
    return { ...materialized, ...stage, sharedVendor: selection.source,
      sharedVendorRoots: [...selection.roots], sharedVendorDigest: selection.digest,
      sharedVendorInventories: sharedEntries, appliedSharedVendorPatch: applied,
      manifest: patchSpec.post.manifest, lock: patchSpec.post.lock };
  } catch (error) {
    if (materialized) fs.rmSync(destination, { recursive: true, force: true });
    throw error;
  }
}

function candidate2611StageLabel({ stageInventorySha256 }) {
  assert.match(stageInventorySha256, /^[0-9a-f]{64}$/, 'Missing verified seven-root stage identity');
  return ` shared-vendor-roots=${candidate2611SharedVendorPackageRoots.length} stage-inventory-sha256=${stageInventorySha256}`;
}

function candidate2611ProviderFeatures(features, label) {
  assert(Array.isArray(features), `Missing or invalid ${label} features`);
  return [...new Set(features)].sort();
}

function candidate2611ProviderPathInVendor(vendor, file) {
  assert(typeof file === 'string' && path.isAbsolute(file),
    'Provider manifest path must be absolute');
  const normalized = path.resolve(file);
  return normalized === vendor || normalized.startsWith(vendor + path.sep);
}

// Joint verifier over graphSelection output and full Cargo metadata. The
// existing str0m guard remains the owner of the provider/str0m edge; this
// adds the six other active local roots, both lru versions, active registry
// variants and the metadata-only workspace resolution variants.
function assertCandidate2611ProviderIdentities(vendor, selected, metadata) {
  assert(Array.isArray(selected), 'Candidate provider selection required');
  assert(metadata && typeof metadata === 'object', 'Candidate provider metadata required');
  candidate2611CanonicalDirectory(vendor, 'Candidate provider vendor root');
  assert.deepEqual(candidate2611ActiveLocalProviders.map(([, , root]) => root).sort(),
    [...candidate2611SharedVendorPackageRoots].sort(),
    'Candidate active provider roots disagree with shared vendor selection');
  assertProviderGraph2611(vendor, selected, metadata);
  const active = [];
  for (const [name, version, root, features] of candidate2611ActiveLocalProviders) {
    const label = `active local provider ${name}@${version}`;
    const dir = path.join(vendor, root);
    candidate2611CanonicalDirectory(dir, `Candidate local provider root ${root}`);
    const manifest = path.join(dir, 'Cargo.toml');
    const stat = fs.lstatSync(manifest, { throwIfNoEntry: false });
    assert(stat?.isFile() && !stat.isSymbolicLink(), `${label} manifest must be a regular file`);
    assert.equal(fs.realpathSync(manifest), manifest, `${label} manifest must be canonical`);
    const matches = selected.filter(pkg => pkg.name === name && pkg.version === version);
    assert.equal(matches.length, 1, `Missing or duplicate ${label}`);
    const pkg = matches[0];
    assert.equal(pkg.source, null, `Changed ${label} source`);
    assert.equal(pkg.manifest, manifest, `Changed ${label} canonical path`);
    assert.deepEqual(candidate2611ProviderFeatures(pkg.features, label), [...features].sort(),
      `Changed ${label} selected features`);
    const metaMatches = metadata.packages?.filter(candidate => candidate.id === pkg.id) ?? [];
    assert.equal(metaMatches.length, 1, `Missing or duplicate ${label} metadata package`);
    const metadataPkg = metaMatches[0];
    assert.equal(metadataPkg.name, name, `Changed ${label} metadata name`);
    assert.equal(metadataPkg.version, version, `Changed ${label} metadata version`);
    assert.equal(metadataPkg.source, null, `Changed ${label} metadata source`);
    assert.equal(metadataPkg.manifest_path, manifest, `Changed ${label} metadata canonical path`);
    const identity = metadata.packages?.filter(candidate => candidate.name === name &&
      candidate.version === version) ?? [];
    assert.equal(identity.length, 1, `Duplicate ${label} metadata identity`);
    assert.equal(identity[0].id, pkg.id, `Changed ${label} metadata id`);
    const nodes = metadata.resolve?.nodes?.filter(node => node.id === pkg.id) ?? [];
    assert.equal(nodes.length, 1, `Missing or duplicate ${label} metadata node`);
    assert.deepEqual(candidate2611ProviderFeatures(nodes[0].features, `${label} metadata`),
      [...features].sort(), `Changed ${label} metadata features`);
    active.push({ name, version, source: null });
  }
  for (const [name, version, features] of candidate2611ActiveRegistryProviders) {
    const label = `active registry provider ${name}@${version}`;
    const matches = selected.filter(pkg => pkg.name === name && pkg.version === version);
    assert.equal(matches.length, 1, `Missing or duplicate ${label}`);
    const pkg = matches[0];
    assert.equal(pkg.source, registry, `Changed ${label} source`);
    assert(!candidate2611ProviderPathInVendor(vendor, pkg.manifest), `Localized ${label} manifest`);
    assert.deepEqual(candidate2611ProviderFeatures(pkg.features, label), [...features].sort(),
      `Changed ${label} selected features`);
    const metaMatches = metadata.packages?.filter(candidate => candidate.id === pkg.id) ?? [];
    assert.equal(metaMatches.length, 1, `Missing or duplicate ${label} metadata package`);
    const metadataPkg = metaMatches[0];
    assert.equal(metadataPkg.name, name, `Changed ${label} metadata name`);
    assert.equal(metadataPkg.version, version, `Changed ${label} metadata version`);
    assert.equal(metadataPkg.source, registry, `Changed ${label} metadata source`);
    assert(!candidate2611ProviderPathInVendor(vendor, metadataPkg.manifest_path),
      `Localized ${label} metadata manifest`);
    const identity = metadata.packages?.filter(candidate => candidate.name === name &&
      candidate.version === version) ?? [];
    assert.equal(identity.length, 1, `Duplicate ${label} metadata identity`);
    assert.equal(identity[0].id, pkg.id, `Changed ${label} metadata id`);
    const nodes = metadata.resolve?.nodes?.filter(node => node.id === pkg.id) ?? [];
    assert.equal(nodes.length, 1, `Missing or duplicate ${label} metadata node`);
    assert.deepEqual(candidate2611ProviderFeatures(nodes[0].features, `${label} metadata`),
      [...features].sort(), `Changed ${label} metadata features`);
    active.push({ name, version, source: registry });
  }
  for (const [name, version, features] of candidate2611MetadataOnlyProviders) {
    const label = `metadata-only provider variant ${name}@${version}`;
    assert(!selected.some(pkg => pkg.name === name && pkg.version === version),
      `Metadata-only provider variant became active: ${name}@${version}`);
    const identity = metadata.packages?.filter(candidate => candidate.name === name &&
      candidate.version === version) ?? [];
    assert.equal(identity.length, 1, `Missing or duplicate ${label}`);
    const metadataPkg = identity[0];
    assert.equal(metadataPkg.source, registry, `Changed ${label} source`);
    assert(!candidate2611ProviderPathInVendor(vendor, metadataPkg.manifest_path),
      `Localized ${label} manifest`);
    const nodes = metadata.resolve?.nodes?.filter(node => node.id === metadataPkg.id) ?? [];
    assert.equal(nodes.length, 1, `Missing or duplicate ${label} metadata node`);
    assert.deepEqual(candidate2611ProviderFeatures(nodes[0].features, label),
      [...features].sort(), `Changed ${label} features`);
  }
  for (const name of new Set(active.map(pkg => pkg.name))) {
    const expectedCount = active.filter(pkg => pkg.name === name).length;
    assert.equal(selected.filter(pkg => pkg.name === name).length, expectedCount,
      `Unexpected active provider variant set: ${name}`);
  }
  const localPrefix = vendor + path.sep;
  const localSelected = selected.filter(pkg => typeof pkg.manifest === 'string' &&
    (pkg.manifest === vendor || pkg.manifest.startsWith(localPrefix)));
  assert.equal(localSelected.length, candidate2611ActiveLocalProviders.length,
    'Unexpected active local provider count');
  return active;
}

function candidate2611ProviderGraph(metadataText, treeText, sdk, vendor, sharedVendor = false) {
  assert.equal(typeof sharedVendor, 'boolean', 'Candidate shared vendor selection must be boolean');
  const metadata = JSON.parse(metadataText);
  assert.equal(metadata.workspace_root, sdk, 'Candidate graph metadata workspace drift');
  const { selected, roots } = graphSelection(metadata, treeText);
  if (sharedVendor) {
    assertCandidate2611ProviderIdentities(vendor, selected, metadata);
    // The pinned workspace lock includes inactive packages. Check the actual Omni role,
    // not every compiler backend in the workspace or the legacy 2609 preparation profile.
    assert.equal(roots.length, 1, 'Expected one active Omni root');
    const root = selected.find(pkg => pkg.id === roots[0]);
    assert.deepEqual(selected.filter(pkg => pkg.name === sourceRole.package), [root], 'Wrong or ambiguous Omni root');
    assert.equal(root.parents.length, 0, 'Omni root repeated as a dependency');
    assert.equal(root.version, '0.26.0', 'Unexpected Omni package version');
    assert(metadata.workspace_members.includes(root.id), 'Omni root is not a workspace member');
    assert.equal(root.source, null, 'Expected local Omni root');
    assert.equal(root.manifest, path.join(sdk, 'cumulus/polkadot-omni-node/Cargo.toml'), 'Wrong staged Omni manifest');
    assert(root.features.includes('runtime-benchmarks'), 'Missing Omni runtime-benchmarks');
    const versions = new Map(candidate2611WasmtimeFamily.map(([name, , version]) => [name, version]));
    for (const pkg of selected.filter(pkg => candidate2611CompilerName.test(pkg.name))) {
      assert.equal(pkg.source, registry, `Unexpected compiler source: ${pkg.name}`);
      assert.equal(pkg.version, versions.get(pkg.name), `Unexpected active compiler: ${pkg.name}`);
      versions.delete(pkg.name);
    }
    for (const name of ['wasmtime', 'cranelift-codegen'])
      assert(selected.some(pkg => pkg.name === name), `Missing active ${name}`);
  } else assertProviderGraph2611(vendor, selected, metadata);
  return selected;
}

function assertCandidate2611StableInventory(actual, expected, message) {
  assert.equal(hash(JSON.stringify(actual)), hash(JSON.stringify(expected)), message);
}

function candidate2611GraphPostCheck(staged, before, expected = candidate2611Source, sharedVendor = false,
  selection = candidate2611SharedVendorSelection) {
  assert.equal(typeof sharedVendor, 'boolean', 'Candidate shared vendor selection must be boolean');
  assertCandidate2611StableInventory(inventory(staged.pristine), before.pristine,
    'Candidate pristine source changed during graph check');
  assertCandidate2611StableInventory(inventory(staged.graphRoot), before.graph,
    'Candidate graph inputs changed during graph check');
  if (sharedVendor) {
    assertCandidate2611StableInventory(candidate2611SharedVendorInventories(selection), before.shared,
      'Shared 2611 vendor sources changed during graph check');
  } else {
    assertCandidate2611StableInventory(inventory(staged.sharedVendor), before.shared,
      'Shared vendor source changed during graph check');
  }
  assert.deepEqual(candidate2611SourceIdentity(staged.pristine, expected), staged.identity,
    'Candidate pristine identity changed during graph check');
}

// Source comparison only. Bind the active external consumers, not the entire Cargo
// cache or metadata-only variants, to the verified seven-root stage.
function candidate2611CheckedConsumers(staged, selected, cargoHome, postCheck) {
  assert.match(staged.stageInventorySha256, /^[0-9a-f]{64}$/, 'Missing verified consumer stage');
  const sources = path.join(cargoHome, 'registry', 'src');
  const snapshot = () => {
    const external = new Map();
    for (const { id, name, version, source, manifest, features } of selected) {
      const root = path.dirname(manifest);
      assert.equal(path.join(root, 'Cargo.toml'), manifest, 'Unexpected consumer manifest');
      assert.equal(fs.realpathSync(manifest), manifest, 'Noncanonical consumer manifest');
      assert(fs.lstatSync(manifest).isFile(), 'Expected regular consumer manifest');
      if (source === null) {
        assert([staged.sdk, staged.vendor].some(dir => manifest.startsWith(dir + path.sep)),
          'Local consumer outside checked stage');
        continue;
      }
      assert.equal(source, registry, 'Unexpected external consumer registry');
      assert.equal(id, `${registry}#${name}@${version}`, 'External consumer ID drift');
      assert.equal(path.dirname(path.dirname(root)), sources, 'External consumer outside Cargo registry');
      assert.equal(path.basename(root), `${name}-${version}`, 'External consumer package path drift');
      assert(!external.has(id), 'Duplicate external consumer');
      external.set(id, [path.relative(sources, root), features, hash(JSON.stringify(inventory(root)))]);
    }
    assert(external.size, 'Missing external consumers');
    return candidate2611SortedRows(external);
  };
  const before = snapshot();
  postCheck();
  assert.deepEqual(snapshot(), before, 'External consumer changed during graph post-check');
  return hash(JSON.stringify([staged.stageInventorySha256, before]));
}

function candidate2611GraphCheck(pristine, graphRoot, expected = candidate2611Source, wasmtimeFamily = false,
  sharedVendor = false, pins = candidate2611MaterializationPins,
  selection = candidate2611SharedVendorSelection, patchSpec = candidate2611SharedVendorPatchSpec) {
  assert.equal(typeof wasmtimeFamily, 'boolean', 'Candidate Wasmtime family opt-in must be boolean');
  assert.equal(typeof sharedVendor, 'boolean', 'Candidate shared vendor selection must be boolean');
  assert(!sharedVendor || wasmtimeFamily,
    'Candidate shared-vendor graph requires --candidate-wasmtime-36-0-24');
  const staged = sharedVendor
    ? candidate2611SharedVendorStagedGraphInputs(graphRoot, pristine, expected, true, pins, selection, patchSpec)
    : candidate2611StagedGraphInputs(graphRoot, pristine, expected, wasmtimeFamily);
  const before = staged.snapshots;
  const configuration = sourceConfiguration(staged.sdk);
  assert.equal(process.platform, 'linux', 'Candidate graph requires Linux');
  assert.equal(process.arch, 'x64', 'Candidate graph requires x86_64');
  const toolBin = path.join(configuration.rustupHome, 'toolchains/1.94.1-x86_64-unknown-linux-gnu/bin');
  for (const tool of ['cargo', 'rustc'])
    assert.equal(fs.realpathSync(path.join(toolBin, tool)), path.join(toolBin, tool), 'Fixed candidate toolchain substitution');
  const temporary = fs.mkdtempSync(path.join(os.tmpdir(), 'deos-candidate-2611-graph-'));
  try {
    const run = (command, args) => {
      const result = spawnSync(command, args, { cwd: staged.sdk, encoding: 'utf8', maxBuffer: 128 * 1024 * 1024,
        env: { ...process.env, RUSTC: path.join(toolBin, 'rustc'), CARGO_TARGET_DIR: path.join(temporary, 'target'),
          CARGO_TERM_COLOR: 'never', CARGO_NET_OFFLINE: 'true', GIT_ALLOW_PROTOCOL: '', GIT_TERMINAL_PROMPT: '0' } });
      assert.equal(result.status, 0, `Candidate graph command failed: ${command} ${args.join(' ')}: ${result.error ?? result.stderr}`);
      return result.stdout;
    };
    const rustc = run(path.join(toolBin, 'rustc'), ['-vV']);
    assert.match(rustc, /^release: 1\.94\.1$/m);
    assert.match(rustc, /^commit-hash: e408947bfd200af42db322daf0fadfe7e26d3bd1$/m);
    assert.match(rustc, /^host: x86_64-unknown-linux-gnu$/m);
    assert.match(rustc, /^LLVM version: 21\.1\.8$/m);
    const cargo = run(path.join(toolBin, 'cargo'), ['-V']);
    assert.equal(cargo.trim(), 'cargo 1.94.1 (29ea6fb6a 2026-03-24)');
    run(path.join(toolBin, 'rustc'), ['--print', 'cfg', '--target', sourceRole.target]);
    const metadataText = run(path.join(toolBin, 'cargo'), ['metadata', '--offline', '--locked', '--format-version', '1',
      '--features', 'polkadot-omni-node/runtime-benchmarks']);
    const treeText = run(path.join(toolBin, 'cargo'), ['tree', '--offline', '--locked', '-p', 'polkadot-omni-node',
      '--features', 'runtime-benchmarks', '--target', sourceRole.target, '--edges', 'normal,build', '--prefix', 'depth', '--format', '{p}|{f}']);
    const selected = candidate2611ProviderGraph(metadataText, treeText, staged.sdk, staged.vendor, sharedVendor);
    const postCheck = () => candidate2611GraphPostCheck(staged, before, expected, sharedVendor, selection);
    const result = { identity: staged.identity, selectedCount: selected.length,
      stageInventorySha256: staged.stageInventorySha256 };
    if (sharedVendor) {
      result.consumerSha256 = candidate2611CheckedConsumers(staged, selected, configuration.cargoHome, postCheck);
      assert.deepEqual(sourceConfiguration(staged.sdk), configuration, 'Candidate source configuration changed');
    } else postCheck();
    return result;
  } finally { fs.rmSync(temporary, { recursive: true, force: true }); }
}

const sourceProofs = ['git-refs.txt', 'source-tools.txt', 'composed-metadata.json', 'composed-tree.txt', 'composed-closure.json', 'source-consumers.json'];
const currentProducers = () => ['build-corrected-node.sh', '_common.sh', 'build-corrected-node.mjs']
  .map(name => { const file = path.join(path.dirname(fs.realpathSync(process.argv[1])), name); return [file, digest(file)]; });

function sourcePreflight(sdk, work, script, common) {
  assert.equal(fs.realpathSync(sdk), sdk, 'Source SDK must be canonical');
  const sourceWork = path.dirname(sdk);
  assert.equal(path.basename(sdk), 'sdk', 'Source requires an actual sdk/vendor composition');
  assert.equal(fs.realpathSync(path.dirname(work)), path.dirname(work), 'Evidence parent must be canonical');
  assert(!fs.existsSync(work), 'Refusing existing source preflight');
  const configuration = sourceConfiguration(sdk);
  const producers = currentProducers();
  assert.deepEqual([script, common, process.argv[1]].map(file => [fs.realpathSync(file), digest(file)]), producers);
  assert.equal(process.platform, 'linux', 'Source role requires Linux');
  assert.equal(process.arch, 'x64', 'Source role requires x86_64');
  const toolBin = path.join(configuration.rustupHome, 'toolchains/1.94.1-x86_64-unknown-linux-gnu/bin');
  for (const tool of ['cargo', 'rustc']) assert.equal(fs.realpathSync(path.join(toolBin, tool)), path.join(toolBin, tool), 'Fixed source toolchain substitution');
  fs.mkdirSync(work);
  const run = (command, args) => {
    const result = spawnSync(command, args, { cwd: sdk, encoding: 'utf8', maxBuffer: 128 * 1024 * 1024,
      env: { ...process.env, RUSTC: path.join(toolBin, 'rustc'), CARGO_TARGET_DIR: path.join(work, 'target'),
        CARGO_TERM_COLOR: 'never', CARGO_NET_OFFLINE: 'true', GIT_ALLOW_PROTOCOL: '', GIT_TERMINAL_PROMPT: '0' } });
    assert.equal(result.status, 0, `Source preflight command failed: ${command} ${args.join(' ')}: ${result.error ?? result.stderr}`);
    return result.stdout;
  };
  const git = args => run('git', ['-c', 'protocol.allow=never', '--no-optional-locks', ...args]);
  assert.equal(git(['rev-parse', 'HEAD']).trim(), '9448fe4f252936d241b8d2663506813b884f94f3', 'Source SDK commit drift');
  assert.equal(git(['rev-parse', 'HEAD^{tree}']).trim(), '97a1f73479286fdbd94e4bed0c5062999fab3073', 'Source SDK release tree drift');
  const refs = git(['show-ref']);
  fs.writeFileSync(path.join(work, 'git-refs.txt'), refs, { flag: 'wx' });
  const rustc = run(path.join(toolBin, 'rustc'), ['-vV']);
  assert.match(rustc, /^release: 1\.94\.1$/m);
  assert.match(rustc, /^commit-hash: e408947bfd200af42db322daf0fadfe7e26d3bd1$/m);
  assert.match(rustc, /^host: x86_64-unknown-linux-gnu$/m);
  assert.match(rustc, /^LLVM version: 21\.1\.8$/m);
  const cargo = run(path.join(toolBin, 'cargo'), ['-V']);
  assert.equal(cargo.trim(), 'cargo 1.94.1 (29ea6fb6a 2026-03-24)');
  const cfg = run(path.join(toolBin, 'rustc'), ['--print', 'cfg', '--target', 'x86_64-unknown-linux-gnu']);
  fs.writeFileSync(path.join(work, 'source-tools.txt'), rustc + cargo + cfg, { flag: 'wx' });
  const sourceBefore = { sdk: inventory(sdk), vendor: inventory(path.join(sourceWork, 'vendor')) };
  assert.equal(hash(JSON.stringify(sourceBefore.sdk)), composedIdentity.sdk, 'Unaccepted source SDK');
  assert.equal(hash(JSON.stringify(sourceBefore.vendor)), composedIdentity.vendor, 'Unaccepted source vendor');
  const metadata = run(path.join(toolBin, 'cargo'), ['metadata', '--offline', '--locked', '--format-version', '1',
    '--features', 'polkadot-omni-node/runtime-benchmarks']);
  fs.writeFileSync(path.join(work, 'composed-metadata.json'), metadata, { flag: 'wx' });
  const tree = run(path.join(toolBin, 'cargo'), ['tree', '--offline', '--locked', '-p', 'polkadot-omni-node',
    '--features', 'runtime-benchmarks', '--target', 'x86_64-unknown-linux-gnu', '--edges', 'normal,build', '--prefix', 'depth', '--format', '{p}|{f}']);
  fs.writeFileSync(path.join(work, 'composed-tree.txt'), tree, { flag: 'wx' });
  graph(work, 'composed');
  const current = JSON.parse(metadata);
  assert.equal(current.workspace_root, sdk, 'Source metadata owner drift');
  assertComposedGraphEvidence(sourceWork, work);
  const selected = read(path.join(work, 'composed-closure.json')).packages;
  assertComposedIdentity(composedSourceIdentity(sourceWork, current, selected));
  assertCompilerProfile(selected);
  assertProviderSource(path.join(sourceWork, 'vendor'));
  assertProviderGraph(sourceWork, selected);
  assertCompositionSources(sourceWork);
  // Seal every selected external consumer, including manifests, build scripts,
  // macros and non-Rust generator inputs. This is not an operation review.
  const consumers = selected.map(pkg => {
    const root = path.dirname(pkg.manifest);
    assert.equal(fs.realpathSync(root), root, 'Source consumer path substitution');
    const owner = root.startsWith(sdk + path.sep) ? 'sdk' : root.startsWith(path.join(sourceWork, 'vendor') + path.sep) ? 'vendor' : null;
    return { id: pkg.id, root, owner, files: owner ? null : inventory(root) };
  });
  save(path.join(work, 'source-consumers.json'), { sourceRoot: sourceWork, sourceInventories: sourceBefore, consumers });
  assert.deepEqual(sourceConfiguration(sdk), configuration, 'Source configuration changed during preflight');
  assert.deepEqual(currentProducers(), producers, 'Source producers changed during preflight');
  assert.equal(run(path.join(toolBin, 'rustc'), ['-vV']), rustc, 'Source compiler changed during preflight');
  assert.equal(run(path.join(toolBin, 'cargo'), ['-V']), cargo, 'Source Cargo changed during preflight');
  assert.equal(run(path.join(toolBin, 'rustc'), ['--print', 'cfg', '--target', sourceRole.target]), cfg, 'Source cfg changed during preflight');
  assert.equal(git(['rev-parse', 'HEAD']).trim(), '9448fe4f252936d241b8d2663506813b884f94f3', 'Source HEAD changed during preflight');
  assert.equal(git(['rev-parse', 'HEAD^{tree}']).trim(), '97a1f73479286fdbd94e4bed0c5062999fab3073', 'Source tree changed during preflight');
  assert.deepEqual(inventory(sdk), sourceBefore.sdk, 'Source SDK changed during preflight');
  assert.deepEqual(inventory(path.join(sourceWork, 'vendor')), sourceBefore.vendor, 'Source vendor changed during preflight');
  for (const consumer of consumers) if (consumer.files) assert.deepEqual(inventory(consumer.root), consumer.files, 'Source consumer changed during preflight');
  assert.equal(git(['show-ref']), refs, 'Source refs changed during preflight');
  save(path.join(work, 'source-preflight.json'), {
    schema: 1, stage: 'accepted-composition-source-preflight', capturedAt: new Date().toISOString(),
    qualification: 'UNQUALIFIED source evidence only; not a reviewed Native operation proof, finding clearance, freeze or build admission',
    sourceRoot: sourceWork, workspaceRoot: sdk, evidenceRoot: work, identity: composedIdentity,
    role: sourceRole,
    configuration, sharedCaches: [configuration.cargoHome, configuration.rustupHome],
    producers,
    proofs: sourceProofs.map(file => [file, digest(path.join(work, file))]),
  });
  console.log(`Unqualified current-source preflight only; no freeze, finding clearance or build: ${work}`);
}

// Technical source immutability only. Independent operation/security approval
// remains a caller workflow gate; --build is a separate explicit admission.
const composedKind = 'composed-source';
const composedStage = 'technically-frozen-source-only';
const composedQualification = 'Technical source freeze only; no Native finding clearance, security acceptance, ELF qualification or implicit build admission';
function regularCanonical(file) {
  assert.equal(fs.realpathSync(file), file, `Noncanonical proof path: ${file}`);
  const stat = fs.lstatSync(file);
  assert(stat.isFile() && !stat.isSymbolicLink() && stat.uid === process.getuid(), `Nonregular or unowned proof: ${file}`);
}

function sourceEvidence(work, evidence) {
  assert.equal(fs.realpathSync(work), work, 'Noncanonical composed workspace');
  assert.equal(fs.realpathSync(evidence), evidence, 'Noncanonical evidence root');
  assert(evidence !== work && !evidence.startsWith(work + path.sep), 'Evidence must be outside source workspace');
  const file = path.join(evidence, 'source-preflight.json');
  regularCanonical(file);
  const proof = read(file);
  assert.deepEqual(Object.keys(proof).sort(), ['schema', 'stage', 'capturedAt', 'qualification', 'sourceRoot', 'workspaceRoot',
    'evidenceRoot', 'identity', 'role', 'configuration', 'sharedCaches', 'producers', 'proofs'].sort(), 'Unknown/missing source evidence fields');
  assert.equal(proof.schema, 1);
  assert.equal(proof.stage, 'accepted-composition-source-preflight');
  assert.equal(proof.qualification, 'UNQUALIFIED source evidence only; not a reviewed Native operation proof, finding clearance, freeze or build admission');
  assert.equal(new Date(proof.capturedAt).toISOString(), proof.capturedAt);
  assert.equal(proof.sourceRoot, work, 'Source evidence relocation forbidden');
  assert.equal(proof.workspaceRoot, path.join(work, 'sdk'));
  assert.equal(proof.evidenceRoot, evidence);
  assertComposedIdentity(proof.identity);
  assert.deepEqual(proof.role, sourceRole, 'Source role drift');
  assert.deepEqual(proof.configuration, sourceConfiguration(path.join(work, 'sdk')), 'Source configuration drift');
  assert.deepEqual(proof.sharedCaches, [proof.configuration.cargoHome, proof.configuration.rustupHome]);
  assert.deepEqual(proof.producers, currentProducers(), 'Source producer drift');
  assert.deepEqual(proof.proofs.map(([name]) => name), sourceProofs, 'Unknown/missing source proofs');
  for (const [name, expected] of proof.proofs) {
    regularCanonical(path.join(evidence, name));
    assert.equal(digest(path.join(evidence, name)), expected, `Source evidence drift: ${name}`);
  }
  return proof;
}

function composedManifest(work, evidence, proof) {
  const files = ['.corrected-node-owner', 'git-refs.txt', ...(fs.existsSync(path.join(work, 'acquisition.json'))
    ? ['acquisition.json'] : ['composed-metadata.json', 'composed-tree.txt', 'composed-closure.json'])];
  return {
    schema: 1, kind: composedKind, stage: composedStage, scope: 'source-only', qualification: composedQualification,
    sourceRoot: work, evidenceRoot: evidence, identity: proof.identity, role: proof.role,
    configuration: proof.configuration, producers: proof.producers,
    sourceEvidenceSha256: digest(path.join(evidence, 'source-preflight.json')),
    consumerSealSha256: digest(path.join(evidence, 'source-consumers.json')),
    proofs: files.map(name => { regularCanonical(path.join(work, name)); return [name, digest(path.join(work, name))]; }),
    expectedBinary: path.join(work, 'target/production/polkadot-omni-node'),
  };
}

function compareSourceSnapshots(evidence, fresh) {
  const before = read(path.join(evidence, 'source-preflight.json'));
  const after = read(path.join(fresh, 'source-preflight.json'));
  for (const key of ['sourceRoot', 'workspaceRoot', 'identity', 'role', 'configuration', 'sharedCaches', 'producers'])
    assert.deepEqual(after[key], before[key], `Source snapshot drift: ${key}`);
  for (const name of sourceProofs) {
    if (name === 'composed-metadata.json') {
      // Only Cargo's evidence-local output directories differ. Package IDs,
      // manifests, resolve/features and workspace ownership remain exact.
      const semantic = root => {
        const metadata = read(path.join(root, name));
        assert.equal(metadata.target_directory, path.join(root, 'target'));
        if (metadata.build_directory !== undefined) assert.equal(metadata.build_directory, path.join(root, 'target'));
        delete metadata.target_directory;
        delete metadata.build_directory;
        return metadata;
      };
      assert.deepEqual(semantic(fresh), semantic(evidence), 'Fresh source metadata drift');
    } else assert.equal(digest(path.join(fresh, name)), digest(path.join(evidence, name)), `Fresh source proof drift: ${name}`);
  }
}

function assertComposedState(manifest, expected) {
  assert.deepEqual(manifest, expected, 'Unknown/missing/drifted composed frozen state');
}

function assertComposedGraphEvidence(work, evidence) {
  const names = ['composed-metadata.json', 'composed-tree.txt', 'composed-closure.json'];
  if (fs.existsSync(path.join(work, 'acquisition.json'))) {
    regularCanonical(path.join(work, 'acquisition.json'));
    const accepted = referenceSource(work, true);
    assert.deepEqual(read(path.join(work, 'acquisition.json')), {
      schema: 1, stage: 'source-acquisition-only', commit: accepted.source.commit,
      patch_sha256: digest(new URL('./inputs/' + accepted.recipe.patch, import.meta.url)),
      acceptance_sha256: digest(referenceFile),
    }, 'Acquired source recipe drift');
    // Acquired roots have no historical graph receipts. Independently project
    // the fresh raw Cargo outputs onto the fixed accepted graph, never an ELF.
    for (const name of names) {
      assert(!fs.lstatSync(path.join(work, name), { throwIfNoEntry: false }), 'Mixed acquired/historical graph evidence');
      regularCanonical(path.join(evidence, name));
    }
    const metadata = read(path.join(evidence, names[0]));
    assert.equal(metadata.workspace_root, path.join(work, 'sdk'));
    const { selected } = graphSelection(metadata, fs.readFileSync(path.join(evidence, names[1]), 'utf8'));
    assert.deepEqual(selected, read(path.join(evidence, names[2])).packages, 'Acquired source raw tree/closure mismatch');
    assertComposedIdentity(composedSourceIdentity(work, metadata, selected));
    assert.equal(digest(path.join(work, 'git-refs.txt')), digest(path.join(evidence, 'git-refs.txt')), 'Acquired refs drift');
    return;
  }
  const metadata = read(path.join(work, 'composed-metadata.json'));
  assert.equal(metadata.workspace_root, path.join(work, 'sdk'), 'Composed metadata relocation');
  const captured = read(path.join(evidence, 'composed-metadata.json'));
  assert.deepEqual(metadata.resolve, captured.resolve, 'Composed resolve mismatch');
  assert.deepEqual(metadata.packages, captured.packages, 'Composed package mismatch');
  for (const name of ['git-refs.txt', 'composed-closure.json'])
    assert.equal(digest(path.join(work, name)), digest(path.join(evidence, name)), `Composed proof mismatch: ${name}`);
  // Cargo's explicit --target separates host/target deduplication in raw tree
  // rendering. Require the exact same package/features/parents projection, not
  // identical (*) placement; both raw trees are independently sealed.
  const { selected } = graphSelection(metadata, fs.readFileSync(path.join(work, 'composed-tree.txt'), 'utf8'));
  assert.deepEqual(selected, read(path.join(evidence, 'composed-closure.json')).packages, 'Composed tree projection mismatch');
}

function verifyComposed(work, manifest) {
  const evidence = manifest.evidenceRoot;
  assert.equal(typeof evidence, 'string', 'Missing composed evidence root');
  const proof = sourceEvidence(work, evidence);
  assertComposedState(manifest, composedManifest(work, evidence, proof));
  assert.equal(fs.readFileSync(path.join(work, '.corrected-node-owner'), 'utf8'), 'deos-corrected-node-v1\n');
  // The constructor's original graph is bound independently of the fresh
  // preflight. Never reinterpret candidate-era metadata as the composed role.
  assertComposedGraphEvidence(work, evidence);
  const temporary = fs.mkdtempSync(path.join(os.tmpdir(), 'deos-composed-verifier-'));
  try {
    const fresh = path.join(temporary, 'preflight');
    const producers = currentProducers();
    sourcePreflight(path.join(work, 'sdk'), fresh, producers[0][0], producers[1][0]);
    compareSourceSnapshots(evidence, fresh);
    // Re-read the originals after the complete live graph/consumer capture.
    sourceEvidence(work, evidence);
    assert.deepEqual(manifest, composedManifest(work, evidence, proof), 'Frozen inputs changed during verification');
  } finally { fs.rmSync(temporary, { recursive: true, force: true }); }
}

function publishSourceFreeze(work, prepareManifest) {
  assert.equal(fs.realpathSync(work), work, 'Noncanonical composed workspace');
  for (const name of ['prepared.json', 'attempts', 'build-admission'])
    assert(!fs.lstatSync(path.join(work, name), { throwIfNoEntry: false }), 'Refusing prepared or attempted workspace');
  const admission = path.join(work, 'source-freeze-admission');
  fs.mkdirSync(admission);
  try {
    const manifest = prepareManifest();
    // Exclusive publish only after all before/after checks; no legacy retrofit.
    save(path.join(work, 'prepared.json'), manifest);
    console.log(`Technical composed source freeze only; separate review and explicit build admission required: ${work}`);
  } finally { fs.rmdirSync(admission); }
}

function freezeComposed(work, evidence) {
  publishSourceFreeze(work, () => {
    const proof = sourceEvidence(work, evidence);
    const manifest = composedManifest(work, evidence, proof);
    verifyComposed(work, manifest);
    return manifest;
  });
}

function freeze(work, script, common) {
  assert(!fs.existsSync(path.join(work, 'composed-closure.json')) && !fs.existsSync(path.join(work, 'source-preflight.json')),
    'Composed source requires a distinct approved Native source-stage freeze; candidate-era freeze forbidden');
  const candidate = read(path.join(work, 'candidate-closure.json')).packages;
  const baseline = read(path.join(work, 'baseline-closure.json')).packages;
  const securityNames = ['wasmtime', 'cranelift-codegen', 'rustls', 'rustls-webpki', 'tokio', 'rustix', 'zstd', 'zstd-safe', 'zstd-sys', 'hickory-proto'];
  save(path.join(work, 'prepared.json'), {
    schema: 1, sdkCommit: '9448fe4f252936d241b8d2663506813b884f94f3',
    sdkTree: '97a1f73479286fdbd94e4bed0c5062999fab3073', toolchain: '1.94.1',
    profile: 'production: opt3, unwind, fat LTO, codegen-units 1', features: ['runtime-benchmarks'],
    qualification: 'Diagnostic production-like source build, not published binary equivalence or accepted node',
    expectedBinary: path.join(work, 'target/production/polkadot-omni-node'),
    build: ['cargo', '+1.94.1', 'build', '--verbose', '--locked', '--profile', 'production', '-p', 'polkadot-omni-node', '--bin', 'polkadot-omni-node', '--features', 'runtime-benchmarks', '-j', '2'],
    securityReviewRequired: candidate.filter(pkg => securityNames.includes(pkg.name)),
    libp2pIdentity: read(path.join(work, 'candidate-closure.json')).libp2pIdentity,
    p256Callers: read(path.join(work, 'candidate-closure.json')).p256Callers,
    originalLockSha256: digest(path.join(work, 'baseline.lock')),
    candidateLockSha256: digest(path.join(work, 'sdk/Cargo.lock')),
    changes: { removed: baseline.filter(a => !candidate.some(b => a.id === b.id)), added: candidate.filter(a => !baseline.some(b => a.id === b.id)) },
    scripts: [script, common, process.argv[1]].map(file => [fs.realpathSync(file), digest(file)]),
    inputs: ['sdk', 'vendor'].map(dir => [dir, inventory(path.join(work, dir))]),
    proofs: ['git-refs.txt', 'retained-parents.json', 'lock-delta.patch', 'baseline.lock', 'baseline-metadata.json', 'candidate-metadata.json', 'baseline-closure.json', 'candidate-closure.json', 'candidate-tree.txt', 'baseline-tree.txt'].map(file => [file, digest(path.join(work, file))]),
  });
}

function verify(work) {
  const manifest = read(path.join(work, 'prepared.json'));
  if (manifest.kind === 'composed-source') return verifyComposed(work, manifest);
  assert(!Object.hasOwn(manifest, 'kind'), 'Unknown prepared kind');
  assert(!fs.existsSync(path.join(work, 'composed-closure.json')) &&
    digest(path.join(work, 'sdk/Cargo.toml')) !== composedIdentity.manifest, 'Composed workspace requires composed-source prepared kind');
  assert.equal(manifest.schema, 1);
  for (const [file, expected] of manifest.scripts) assert.equal(digest(file), expected, `Changed script: ${file}`);
  for (const [dir, expected] of manifest.inputs) assert.deepEqual(inventory(path.join(work, dir)), expected, `Changed prepared ${dir}`);
  for (const [file, expected] of manifest.proofs) assert.equal(digest(path.join(work, file)), expected, `Changed proof: ${file}`);
}

function environment(work, record = work) {
  const names = ['PATH', 'PROTOC', 'PERL5LIB', 'LD_LIBRARY_PATH', 'LIBCLANG_PATH',
    'CC', 'CXX', 'CFLAGS', 'CXXFLAGS', 'LDFLAGS', 'CARGO_TARGET_DIR',
    'WASM_BUILD_WORKSPACE_HINT', 'WASM_BUILD_TOOLCHAIN', 'CARGO_BUILD_JOBS',
    'BINDGEN_EXTRA_CLANG_ARGS'];
  const cargoHome = process.env.CARGO_HOME || path.join(os.homedir(), '.cargo');
  save(path.join(record, 'build-environment.json'), {
    target: 'Linux x86_64 host; exact Rust host and versions in build-tools.txt',
    environment: Object.fromEntries(names.map(name => [name, process.env[name] ?? null])),
    globalCargoConfigs: ['config', 'config.toml'].map(name => path.join(cargoHome, name))
      .filter(file => fs.existsSync(file)).map(file => [file, digest(file)]),
    toolsReceiptSha256: digest(path.join(record, 'build-tools.txt')),
    skipWasmBuildPresent: Object.hasOwn(process.env, 'SKIP_WASM_BUILD'),
  });
}

function composedSelfTest() {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'deos-composed-test-'));
  try {
    const work = path.join(root, 'source');
    const evidence = path.join(root, 'evidence');
    const fresh = path.join(root, 'fresh');
    for (const dir of [work, evidence, fresh]) fs.mkdirSync(dir);
    const proof = { sourceRoot: work, workspaceRoot: path.join(work, 'sdk'), identity: composedIdentity,
      role: sourceRole, configuration: { fixture: true }, sharedCaches: [], producers: [['fixture', hash('producer')]] };
    for (const dir of [evidence, fresh]) {
      save(path.join(dir, 'source-preflight.json'), proof);
      for (const name of sourceProofs) fs.writeFileSync(path.join(dir, name), 'fixture');
      fs.writeFileSync(path.join(dir, 'composed-metadata.json'), JSON.stringify({
        workspace_root: path.join(work, 'sdk'), target_directory: path.join(dir, 'target'),
        build_directory: path.join(dir, 'target'), packages: [{ id: 'fixture', name: 'polkadot-omni-node', version: '1',
          source: null, manifest_path: path.join(work, 'sdk/Cargo.toml') }], resolve: { nodes: [] },
      }));
      fs.writeFileSync(path.join(dir, 'composed-tree.txt'), `0polkadot-omni-node v1 (${work}/sdk)|\n`);
      fs.writeFileSync(path.join(dir, 'composed-closure.json'), JSON.stringify({ packages:
        graphSelection(read(path.join(dir, 'composed-metadata.json')), fs.readFileSync(path.join(dir, 'composed-tree.txt'), 'utf8')).selected }));
    }
    fs.writeFileSync(path.join(work, '.corrected-node-owner'), 'fixture');
    for (const name of ['git-refs.txt', 'composed-metadata.json', 'composed-tree.txt', 'composed-closure.json'])
      fs.copyFileSync(path.join(evidence, name), path.join(work, name));
    const manifest = composedManifest(work, evidence, proof);
    assertComposedState(structuredClone(manifest), manifest);
    for (const key of Object.keys(manifest)) {
      const missing = structuredClone(manifest); delete missing[key];
      assert.throws(() => assertComposedState(missing, manifest));
      assert.throws(() => assertComposedState({ ...manifest, [key]: 'drift' }, manifest));
    }
    assert.throws(() => assertComposedState({ ...manifest, unknown: true }, manifest));
    for (const key of Object.keys(composedIdentity)) {
      const changed = structuredClone(manifest); changed.identity[key] = hash('drift');
      assert.throws(() => assertComposedState(changed, manifest));
    }
    // No preparation or graph evidence alone publishes frozen state.
    assert(!fs.existsSync(path.join(work, 'prepared.json')));
    compareSourceSnapshots(evidence, fresh);
    for (const name of sourceProofs) {
      const file = path.join(fresh, name), bytes = fs.readFileSync(file);
      fs.appendFileSync(file, 'drift');
      assert.throws(() => compareSourceSnapshots(evidence, fresh));
      fs.writeFileSync(file, bytes);
    }
    for (const key of Object.keys(proof)) {
      const changed = { ...proof, [key]: 'drift' };
      fs.writeFileSync(path.join(fresh, 'source-preflight.json'), JSON.stringify(changed));
      assert.throws(() => compareSourceSnapshots(evidence, fresh));
    }
    fs.writeFileSync(path.join(fresh, 'source-preflight.json'), JSON.stringify(proof));
    const metaFile = path.join(fresh, 'composed-metadata.json');
    const metadata = read(metaFile);
    for (const key of ['workspace_root', 'target_directory', 'build_directory', 'packages', 'resolve']) {
      fs.writeFileSync(metaFile, JSON.stringify({ ...metadata, [key]: 'drift' }));
      assert.throws(() => compareSourceSnapshots(evidence, fresh));
    }
    fs.writeFileSync(metaFile, JSON.stringify(metadata));
    const sourceMetadata = path.join(work, 'composed-metadata.json');
    const originalMetadata = fs.readFileSync(sourceMetadata);
    fs.writeFileSync(sourceMetadata, JSON.stringify({ ...metadata, target_directory: path.join(work, 'target') }));
    assertComposedGraphEvidence(work, fresh);
    for (const key of ['workspace_root', 'packages', 'resolve']) {
      fs.writeFileSync(sourceMetadata, JSON.stringify({ ...metadata, [key]: 'drift' }));
      assert.throws(() => assertComposedGraphEvidence(work, fresh));
    }
    fs.writeFileSync(sourceMetadata, originalMetadata);
    const seal = path.join(evidence, 'source-consumers.json');
    fs.appendFileSync(seal, 'changed generator input');
    assert.throws(() => assertComposedState(manifest, composedManifest(work, evidence, proof)));
    fs.writeFileSync(seal, 'fixture');
    for (const name of ['.corrected-node-owner', 'git-refs.txt', 'composed-metadata.json', 'composed-tree.txt', 'composed-closure.json']) {
      const file = path.join(work, name), bytes = fs.readFileSync(file);
      fs.appendFileSync(file, 'drift');
      assert.throws(() => assertComposedState(manifest, composedManifest(work, evidence, proof)));
      fs.writeFileSync(file, bytes);
    }
    fs.unlinkSync(path.join(work, 'git-refs.txt'));
    fs.symlinkSync(path.join(evidence, 'git-refs.txt'), path.join(work, 'git-refs.txt'));
    assert.throws(() => composedManifest(work, evidence, proof), /Noncanonical/);
    fs.unlinkSync(path.join(work, 'git-refs.txt'));
    fs.writeFileSync(path.join(work, 'git-refs.txt'), 'fixture');
    // Exercise publication ordering with a fixture-only verifier. Production
    // always supplies verifyComposed and its fixed accepted source pins.
    assert.throws(() => publishSourceFreeze(work, () => { throw Error('before/after verification refused'); }));
    assert(!fs.existsSync(path.join(work, 'prepared.json')));
    assert(!fs.existsSync(path.join(work, 'source-freeze-admission')));
    fs.mkdirSync(path.join(work, 'source-freeze-admission'));
    assert.throws(() => publishSourceFreeze(work, () => manifest));
    assert(fs.existsSync(path.join(work, 'source-freeze-admission')));
    fs.rmdirSync(path.join(work, 'source-freeze-admission'));
    publishSourceFreeze(work, () => { compareSourceSnapshots(evidence, fresh); return manifest; });
    assert.deepEqual(read(path.join(work, 'prepared.json')), manifest);
    assert.throws(() => publishSourceFreeze(work, () => manifest), /Refusing prepared/);
    // Build verification cannot route composed/missing/unknown kinds to legacy.
    fs.writeFileSync(path.join(work, 'prepared.json'), JSON.stringify({ schema: 1, kind: 'unknown' }));
    assert.throws(() => verify(work), /Unknown prepared kind/);
    fs.writeFileSync(path.join(work, 'prepared.json'), JSON.stringify({ schema: 1 }));
    assert.throws(() => verify(work), /Composed workspace requires/);
    fs.writeFileSync(path.join(work, 'prepared.json'), JSON.stringify({ schema: 1, kind: composedKind }));
    assert.throws(() => verify(work), /Missing composed evidence root/);
    // Source evidence schema fails closed before it can acquire authority.
    assert.throws(() => sourceEvidence(work, evidence), /Unknown\/missing source evidence fields/);
    assert.throws(() => sourceEvidence(work, work), /Evidence must be outside/);
    // Neither a graph directory nor a missing proof may be presented as a
    // prepared composed source, and a path target cannot replace its seal.
    fs.unlinkSync(path.join(work, 'prepared.json'));
    assert.throws(() => verify(work));
    fs.symlinkSync(path.join(root, 'missing'), path.join(work, 'prepared.json'));
    assert.throws(() => publishSourceFreeze(work, () => manifest), /Refusing prepared/);
    fs.unlinkSync(path.join(work, 'prepared.json'));
    fs.mkdirSync(path.join(work, 'attempts'));
    assert.throws(() => publishSourceFreeze(work, () => manifest), /Refusing prepared/);
  } finally { fs.rmSync(root, { recursive: true, force: true }); }
  console.log('Composed manifest/snapshot/publish/routing fixture self-tests passed (no accepted source freeze)');
}

function packageSourceSelfTest() {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'deos-package-source-'));
  try {
    const source = path.join(root, 'package');
    for (const dir of ['target/debug', '.git', 'src/target']) fs.mkdirSync(path.join(source, dir), { recursive: true });
    for (const file of ['Cargo.toml', 'build.rs', 'src/lib.rs', 'src/target/payload', 'generator.bin', 'target/debug/cache', '.git/config'])
      fs.writeFileSync(path.join(source, file), file);
    fs.chmodSync(path.join(source, 'build.rs'), 0o755);
    fs.symlinkSync('src/lib.rs', path.join(source, 'local-link'));
    const seal = packageSourceInventory(source);
    const raw = inventory(source);
    assert(seal.some(([name]) => name === 'src/target/payload'));
    for (const file of ['target/debug/cache', 'target/new-output', '.git/config']) {
      fs.writeFileSync(path.join(source, file), 'changed build/VCS output');
      assert.deepEqual(packageSourceInventory(source), seal);
    }
    assert.notDeepEqual(inventory(source), raw, 'Generic frozen inventory must still seal root output');
    copyPackageSource(source, path.join(root, 'import'));
    assert.deepEqual(inventory(path.join(root, 'import')), seal);
    assert(!fs.existsSync(path.join(root, 'import/target')));
    assert(!fs.existsSync(path.join(root, 'import/.git')));
    for (const file of ['src/target/payload', 'src/lib.rs', 'Cargo.toml', 'build.rs', 'generator.bin', 'untracked-generator']) {
      const full = path.join(source, file), before = fs.existsSync(full) ? fs.readFileSync(full) : null;
      fs.writeFileSync(full, 'source drift');
      assert.notDeepEqual(packageSourceInventory(source), seal, `Unsealed package source: ${file}`);
      if (before) fs.writeFileSync(full, before); else fs.unlinkSync(full);
    }
    fs.chmodSync(path.join(source, 'build.rs'), 0o644);
    assert.notDeepEqual(packageSourceInventory(source), seal, 'Unsealed executable bit');
    fs.chmodSync(path.join(source, 'build.rs'), 0o755);
    fs.unlinkSync(path.join(source, 'local-link'));
    fs.symlinkSync('build.rs', path.join(source, 'local-link'));
    assert.notDeepEqual(packageSourceInventory(source), seal, 'Unsealed internal symlink');
    fs.symlinkSync('/etc/passwd', path.join(source, 'external-link'));
    assert.throws(() => packageSourceInventory(source), /External frozen symlink/);
    fs.unlinkSync(path.join(source, 'external-link'));
    // A source link into excluded output cannot become an unsealed imported input.
    fs.symlinkSync('target/debug/cache', path.join(source, 'cache-link'));
    assert.throws(() => copyPackageSource(source, path.join(root, 'invalid-import')));
    fs.rmSync(path.join(source, 'target'), { recursive: true });
    fs.symlinkSync('src/target', path.join(source, 'target'));
    assert.throws(() => packageSourceInventory(source), /plain directory/);
    fs.unlinkSync(path.join(source, 'target'));
    fs.writeFileSync(path.join(source, 'target'), 'not Cargo output');
    assert.throws(() => packageSourceInventory(source), /plain directory/);
  } finally { fs.rmSync(root, { recursive: true, force: true }); }
  console.log('Package-root cache/VCS independence, nested target/source/generator/mode/symlink seals passed');
}

function sharedVendorPatchSelfTest() {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'deos-shared-vendor-patch-'));
  try {
    const beforeManifest = 'manifest-before\n';
    const beforeLock = 'lock-before\n';
    const afterManifest = 'manifest-after\n';
    const afterLock = 'lock-after\n';
    const patchText = [
      'diff --git a/sdk/Cargo.lock b/sdk/Cargo.lock',
      '--- a/sdk/Cargo.lock',
      '+++ b/sdk/Cargo.lock',
      '@@ -1 +1 @@',
      '-lock-before',
      '+lock-after',
      'diff --git a/sdk/Cargo.toml b/sdk/Cargo.toml',
      '--- a/sdk/Cargo.toml',
      '+++ b/sdk/Cargo.toml',
      '@@ -1 +1 @@',
      '-manifest-before',
      '+manifest-after',
      '',
    ].join('\n');
    const patchFile = path.join(root, 'patch');
    fs.writeFileSync(patchFile, patchText);
    const spec = {
      patchFile, patchSha256: hash(patchText),
      pre: { manifest: hash(beforeManifest), lock: hash(beforeLock) },
      post: { manifest: hash(afterManifest), lock: hash(afterLock) },
    };
    const disposable = path.join(root, 'disposable');
    const sdk = path.join(disposable, 'sdk');
    fs.mkdirSync(sdk, { recursive: true });
    const manifest = path.join(sdk, 'Cargo.toml');
    const lock = path.join(sdk, 'Cargo.lock');
    fs.writeFileSync(manifest, beforeManifest);
    fs.writeFileSync(lock, beforeLock);
    const applied = applySharedVendorPatchInRoot(disposable, spec);
    assert.equal(applied.root, disposable);
    assert.equal(applied.sdk, sdk);
    assert.equal(applied.patchSha256, spec.patchSha256);
    assert.equal(applied.manifest, spec.post.manifest);
    assert.equal(applied.lock, spec.post.lock);
    assert.equal(fs.readFileSync(manifest, 'utf8'), afterManifest);
    assert.equal(fs.readFileSync(lock, 'utf8'), afterLock);
    assert(!fs.lstatSync(path.join(disposable, '.git'), { throwIfNoEntry: false }));
    assert(!fs.lstatSync(path.join(sdk, '.git'), { throwIfNoEntry: false }));
    const patchedState = inventory(disposable);
    assert.throws(() => applySharedVendorPatchInRoot(disposable, spec), /precondition drift/);
    assert.deepEqual(inventory(disposable), patchedState, 'Second apply mutated already patched root');
    for (const target of ['manifest', 'lock']) {
      const drifted = path.join(root, `drifted-${target}`);
      const driftedSdk = path.join(drifted, 'sdk');
      fs.mkdirSync(driftedSdk, { recursive: true });
      const driftedManifest = Buffer.from(beforeManifest);
      const driftedLock = Buffer.from(beforeLock);
      if (target === 'manifest') driftedManifest[0] ^= 1; else driftedLock[0] ^= 1;
      fs.writeFileSync(path.join(driftedSdk, 'Cargo.toml'), driftedManifest);
      fs.writeFileSync(path.join(driftedSdk, 'Cargo.lock'), driftedLock);
      const snapshot = inventory(drifted);
      assert.throws(() => applySharedVendorPatchInRoot(drifted, spec), /precondition drift/);
      assert.deepEqual(inventory(drifted), snapshot, `One-byte ${target} drift mutated root`);
    }
    const digestRefusal = path.join(root, 'digest-refusal');
    const digestSdk = path.join(digestRefusal, 'sdk');
    fs.mkdirSync(digestSdk, { recursive: true });
    fs.writeFileSync(path.join(digestSdk, 'Cargo.toml'), beforeManifest);
    fs.writeFileSync(path.join(digestSdk, 'Cargo.lock'), beforeLock);
    const digestSnapshot = inventory(digestRefusal);
    assert.throws(() => applySharedVendorPatchInRoot(digestRefusal,
      { ...spec, patchSha256: hash('wrong-patch') }), /Changed candidate 2611 shared vendor patch/);
    assert.deepEqual(inventory(digestRefusal), digestSnapshot, 'Patch digest refusal mutated root');
    const wrongPatchText = patchText.replaceAll('sdk/Cargo.lock', 'sdk/Cargo.other');
    const wrongPatchFile = path.join(root, 'wrong-patch');
    fs.writeFileSync(wrongPatchFile, wrongPatchText);
    const wrongSpec = { ...spec, patchFile: wrongPatchFile,
      patchSha256: hash(wrongPatchText) };
    const wrongRoot = path.join(root, 'wrong-path-refusal');
    const wrongSdk = path.join(wrongRoot, 'sdk');
    fs.mkdirSync(wrongSdk, { recursive: true });
    fs.writeFileSync(path.join(wrongSdk, 'Cargo.toml'), beforeManifest);
    fs.writeFileSync(path.join(wrongSdk, 'Cargo.lock'), beforeLock);
    const wrongSnapshot = inventory(wrongRoot);
    assert.throws(() => applySharedVendorPatchInRoot(wrongRoot, wrongSpec), /patch check failed/);
    assert.deepEqual(inventory(wrongRoot), wrongSnapshot, 'git apply check failure mutated root');
    const gitRoot = path.join(root, 'git-refusal');
    const gitSdk = path.join(gitRoot, 'sdk');
    fs.mkdirSync(gitSdk, { recursive: true });
    fs.mkdirSync(path.join(gitRoot, '.git'));
    fs.writeFileSync(path.join(gitSdk, 'Cargo.toml'), beforeManifest);
    fs.writeFileSync(path.join(gitSdk, 'Cargo.lock'), beforeLock);
    assert.throws(() => applySharedVendorPatchInRoot(gitRoot, spec), /must not contain \.git/);
    const realSdk = path.join(root, 'real-sdk');
    fs.mkdirSync(realSdk);
    fs.writeFileSync(path.join(realSdk, 'Cargo.toml'), beforeManifest);
    fs.writeFileSync(path.join(realSdk, 'Cargo.lock'), beforeLock);
    const linkedRoot = path.join(root, 'symlink-sdk-refusal');
    fs.mkdirSync(linkedRoot);
    fs.symlinkSync(realSdk, path.join(linkedRoot, 'sdk'));
    assert.throws(() => applySharedVendorPatchInRoot(linkedRoot, spec), /must be a plain directory/);
    const linkedFileRoot = path.join(root, 'symlink-file-refusal');
    const linkedFileSdk = path.join(linkedFileRoot, 'sdk');
    fs.mkdirSync(linkedFileSdk, { recursive: true });
    fs.writeFileSync(path.join(root, 'outside-manifest'), beforeManifest);
    fs.symlinkSync(path.join(root, 'outside-manifest'), path.join(linkedFileSdk, 'Cargo.toml'));
    fs.writeFileSync(path.join(linkedFileSdk, 'Cargo.lock'), beforeLock);
    assert.throws(() => applySharedVendorPatchInRoot(linkedFileRoot, spec), /must be a regular file/);
    const productionRoot = path.join(root, 'production-refusal');
    const productionSdk = path.join(productionRoot, 'sdk');
    fs.mkdirSync(productionSdk, { recursive: true });
    fs.writeFileSync(path.join(productionSdk, 'Cargo.toml'), beforeManifest);
    fs.writeFileSync(path.join(productionSdk, 'Cargo.lock'), beforeLock);
    const productionSnapshot = inventory(productionRoot);
    assert.throws(() => candidate2611ApplySharedVendorPatch(productionRoot),
      /Candidate shared vendor manifest precondition drift/);
    assert.deepEqual(inventory(productionRoot), productionSnapshot, 'Production helper refusal mutated root');
  } finally { fs.rmSync(root, { recursive: true, force: true }); }
  console.log('Shared vendor patch digest/preimage/postimage replay, one-byte drift and root isolation checks passed');
}

function providerIdentitySelfTest() {
  const fixture = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'deos-provider-identities-')));
  try {
    const vendor = path.join(fixture, 'vendor');
    fs.mkdirSync(vendor);
    for (const [, , root] of candidate2611ActiveLocalProviders) {
      const dir = path.join(vendor, root);
      fs.mkdirSync(dir);
      fs.writeFileSync(path.join(dir, 'Cargo.toml'), `[package]\nname = "${root}"\n`);
    }
    const registryManifest = (name, version) => `/registry/${name}-${version}/Cargo.toml`;
    const selected = [];
    const metadata = { packages: [], resolve: { nodes: [] } };
    const addPackage = (name, version, source, manifest, features, declared, inSelected = true) => {
      const pkgId = `${source ?? 'path'}#${name}@${version}`;
      if (inSelected)
        selected.push({ id: pkgId, name, version, source, manifest, features: [...features], parents: [] });
      metadata.packages.push({ id: pkgId, name, version, source, manifest_path: manifest,
        features: declared ?? Object.fromEntries(features.map(feature => [feature, []])) });
      metadata.resolve.nodes.push({ id: pkgId, features: [...features], deps: [] });
      return pkgId;
    };
    for (const [name, version, root, features] of candidate2611ActiveLocalProviders) {
      const manifest = path.join(vendor, root, 'Cargo.toml');
      addPackage(name, version, null, manifest, features,
        name === provider ? { dimpl: [], fips140: [], vendored: ['openssl/vendored'] } : undefined);
    }
    for (const [name, version, features] of candidate2611ActiveRegistryProviders)
      addPackage(name, version, registry, registryManifest(name, version), features);
    for (const [name, version, features] of candidate2611MetadataOnlyProviders)
      addPackage(name, version, registry, registryManifest(name, version), features, undefined, false);
    const str0mId = addPackage('str0m', '0.25.0', registry, registryManifest('str0m', '0.25.0'),
      ['openssl', 'vendored']);
    selected.find(pkg => pkg.name === provider).parents = [str0mId];
    const snapshot = structuredClone({ selected, metadata });
    assert.equal(assertCandidate2611ProviderIdentities(vendor, selected, metadata).length, 9);
    assert.deepEqual({ selected, metadata }, snapshot, 'Provider identity check mutated inputs');
    const reject = (mutate, pattern) => {
      const state = structuredClone({ selected, metadata });
      mutate(state);
      assert.throws(() => assertCandidate2611ProviderIdentities(vendor, state.selected, state.metadata), pattern);
    };
    const selectedPkg = (state, name, version) =>
      state.selected.find(pkg => pkg.name === name && pkg.version === version);
    const metadataPkg = (state, name, version) =>
      state.metadata.packages.find(pkg => pkg.name === name && pkg.version === version);
    const metadataNode = (state, name, version) =>
      state.metadata.resolve.nodes.find(node => node.id === metadataPkg(state, name, version).id);
    reject(state => { selectedPkg(state, 'crypto-bigint', '0.5.5').version = '0.5.6'; },
      /Missing or duplicate active local provider crypto-bigint@0\.5\.5/);
    reject(state => { metadataPkg(state, 'crypto-bigint', '0.5.5').version = '0.5.6'; },
      /Changed active local provider crypto-bigint@0\.5\.5 metadata version/);
    reject(state => { selectedPkg(state, 'hickory-proto', '0.26.4').version = '0.26.5'; },
      /Missing or duplicate active registry provider hickory-proto@0\.26\.4/);
    reject(state => {
      state.selected = state.selected.filter(pkg => !(pkg.name === 'lru' && pkg.version === '0.12.3'));
    }, /Missing or duplicate active local provider lru@0\.12\.3/);
    reject(state => {
      state.selected = state.selected.filter(pkg => !(pkg.name === 'lru' && pkg.version === '0.7.8'));
    }, /Missing or duplicate active local provider lru@0\.7\.8/);
    reject(state => { selectedPkg(state, 'webpki-roots', '0.25.4').source = registry; },
      /Changed active local provider webpki-roots@0\.25\.4 source/);
    reject(state => { metadataPkg(state, 'webpki-roots', '0.25.4').source = registry; },
      /Changed active local provider webpki-roots@0\.25\.4 metadata source/);
    reject(state => { selectedPkg(state, 'hickory-proto', '0.26.4').source = null; },
      /Changed active registry provider hickory-proto@0\.26\.4 source/);
    reject(state => { metadataPkg(state, 'memmap2', '0.9.3').source = null; },
      /Changed active registry provider memmap2@0\.9\.3 metadata source/);
    reject(state => {
      state.selected = state.selected.filter(pkg => !(pkg.name === 'memmap2' && pkg.version === '0.5.10'));
    }, /Missing or duplicate active local provider memmap2@0\.5\.10/);
    reject(state => {
      state.selected = state.selected.filter(pkg => !(pkg.name === 'hickory-proto' && pkg.version === '0.26.4'));
    }, /Missing or duplicate active registry provider hickory-proto@0\.26\.4/);
    reject(state => {
      state.metadata.packages = state.metadata.packages.filter(pkg =>
        !(pkg.name === 'memmap2' && pkg.version === '0.5.10'));
    }, /Missing or duplicate active local provider memmap2@0\.5\.10 metadata package/);
    reject(state => {
      state.metadata.resolve.nodes = state.metadata.resolve.nodes.filter(node =>
        node.id !== metadataPkg(state, 'lru', '0.7.8').id);
    }, /Missing or duplicate active local provider lru@0\.7\.8 metadata node/);
    reject(state => {
      const meta = metadataPkg(state, 'hickory-proto', '0.25.2');
      state.selected.push({ id: meta.id, name: meta.name, version: meta.version, source: registry,
        manifest: meta.manifest_path, features: ['futures-io', 'std', 'tokio'], parents: [] });
    }, /Metadata-only provider variant became active: hickory-proto@0\.25\.2/);
    reject(state => {
      state.metadata.packages = state.metadata.packages.filter(pkg =>
        !(pkg.name === 'lru' && pkg.version === '0.16.3'));
    }, /Missing or duplicate metadata-only provider variant lru@0\.16\.3/);
    reject(state => {
      metadataNode(state, 'hickory-proto', '0.25.2').features = ['std', 'tokio'];
    }, /Changed metadata-only provider variant hickory-proto@0\.25\.2 features/);
    reject(state => { selectedPkg(state, 'crypto-bigint', '0.5.5').name = 'crypto-bigint-alias'; },
      /Missing or duplicate active local provider crypto-bigint@0\.5\.5/);
    reject(state => {
      selectedPkg(state, 'lru', '0.7.8').manifest =
        `${vendor}/lru-0.7.8/../lru-0.7.8/Cargo.toml`;
    }, /Changed active local provider lru@0\.7\.8 canonical path/);
    reject(state => {
      const original = selectedPkg(state, 'crypto-bigint', '0.5.5');
      state.selected.push({ ...original, id: 'path#crypto-bigint-alias' });
    }, /Missing or duplicate active local provider crypto-bigint@0\.5\.5/);
    reject(state => {
      const original = metadataPkg(state, 'memmap2', '0.9.3');
      state.metadata.packages.push({ ...original, id: 'alias#memmap2@0.9.3',
        manifest_path: '/registry/memmap2-alias/Cargo.toml' });
    }, /Duplicate active registry provider memmap2@0\.9\.3 metadata identity/);
    fs.symlinkSync('hickory-proto', path.join(vendor, 'hickory-alias'));
    try {
      reject(state => {
        const alias = path.join(vendor, 'hickory-alias', 'Cargo.toml');
        selectedPkg(state, 'hickory-proto', '0.24.4').manifest = alias;
        metadataPkg(state, 'hickory-proto', '0.24.4').manifest_path = alias;
      }, /Changed active local provider hickory-proto@0\.24\.4 canonical path/);
    } finally { fs.unlinkSync(path.join(vendor, 'hickory-alias')); }
    const aliasDir = path.join(vendor, 'local-alias');
    fs.mkdirSync(aliasDir);
    fs.writeFileSync(path.join(aliasDir, 'Cargo.toml'), '[package]\nname = "local-alias"\n');
    try {
      reject(state => {
        state.selected.push({ id: 'path#local-alias', name: 'local-alias', version: '0.0.1', source: null,
          manifest: path.join(aliasDir, 'Cargo.toml'), features: [], parents: [] });
      }, /Unexpected active local provider count/);
    } finally { fs.rmSync(aliasDir, { recursive: true, force: true }); }
    reject(state => {
      selectedPkg(state, 'hickory-proto', '0.24.4').features = ['mdns', 'tokio', 'tokio-runtime'];
    }, /Changed active local provider hickory-proto@0\.24\.4 selected features/);
    reject(state => {
      metadataNode(state, 'lru', '0.12.3').features = ['default'];
    }, /Changed active local provider lru@0\.12\.3 metadata features/);
    reject(state => {
      selectedPkg(state, 'memmap2', '0.9.3').features = ['default'];
    }, /Changed active registry provider memmap2@0\.9\.3 selected features/);
    reject(state => {
      metadataNode(state, 'hickory-proto', '0.26.4').features = ['std'];
    }, /Changed active registry provider hickory-proto@0\.26\.4 metadata features/);
    reject(state => {
      state.selected.find(pkg => pkg.name === 'str0m').version = '0.23.1';
    }, /Selected str0m version drift/);
    const vendorAlias = path.join(fixture, 'vendor-alias');
    fs.symlinkSync('vendor', vendorAlias);
    try {
      assert.throws(() => assertCandidate2611ProviderIdentities(vendorAlias, selected, metadata),
        /Candidate provider vendor root must be a plain directory/);
    } finally { fs.unlinkSync(vendorAlias); }
    const webpkiRoot = path.join(vendor, 'webpki-roots');
    const webpkiReal = path.join(vendor, 'webpki-roots-real');
    fs.renameSync(webpkiRoot, webpkiReal);
    fs.symlinkSync('webpki-roots-real', webpkiRoot);
    try {
      assert.throws(() => assertCandidate2611ProviderIdentities(vendor, selected, metadata),
        /Candidate local provider root webpki-roots must be a plain directory/);
    } finally {
      fs.unlinkSync(webpkiRoot);
      fs.renameSync(webpkiReal, webpkiRoot);
    }
    assert.equal(assertCandidate2611ProviderIdentities(vendor, selected, metadata).length, 9);

    // Keep provider selection and workspace metadata intact while varying just the active tree.
    const sdk = path.join(fixture, 'sdk');
    const omni = path.join(sdk, 'cumulus/polkadot-omni-node');
    metadata.workspace_root = sdk;
    addPackage('polkadot-omni-node', '0.26.0', null, path.join(omni, 'Cargo.toml'), ['runtime-benchmarks']);
    for (const [name, version] of [['wasmtime', '36.0.24'], ['cranelift-codegen', '0.123.24']])
      addPackage(name, version, registry, registryManifest(name, version), []);
    const row = (pkg, depth) => {
      const location = pkg.source === null ? ` (${path.dirname(pkg.manifest)})` : '';
      return `${depth}${pkg.name} v${pkg.version}${location}|${pkg.features.join(',')}`;
    };
    const root = selected.find(pkg => pkg.name === 'polkadot-omni-node');
    metadata.workspace_members = [root.id];
    const ssl = selected.find(pkg => pkg.name === provider);
    const tree = [row(root, 0), ...selected.filter(pkg => pkg !== root && pkg !== ssl)
      .flatMap(pkg => pkg.name === 'str0m' ? [row(pkg, 1), row(ssl, 2)] : [row(pkg, 1)])].join('\n');
    const verify = (text, meta = metadata) => candidate2611ProviderGraph(JSON.stringify(meta), text, sdk, vendor, true);
    assert.equal(verify(tree).length, selected.length);
    const noBench = tree.replace('|runtime-benchmarks', '|');
    assert.throws(() => verify(noBench), /Missing Omni runtime-benchmarks/);
    assert.throws(() => verify(`${noBench}\n${row(root, 1)}`), /Omni root repeated as a dependency/);
    assert.throws(() => verify(tree.replace(/^1wasmtime .*$/m, '')), /Missing active wasmtime/);
    assert.throws(() => verify(tree.replace(/^1cranelift-codegen .*$/m, '')), /Missing active cranelift-codegen/);
    assert.throws(() => verify(`${tree}\n0wasmtime v36.0.24|`), /Expected one active Omni root/);
    assert.throws(() => verify(tree, { ...metadata, workspace_members: [] }), /not a workspace member/);
    const wrongRoot = structuredClone(metadata);
    wrongRoot.packages.find(pkg => pkg.id === root.id).version = '1.26.0';
    assert.throws(() => verify(tree.replace(' v0.26.0 ', ' v1.26.0 '), wrongRoot), /Unexpected Omni package version/);
    const misplaced = structuredClone(metadata);
    misplaced.packages.find(pkg => pkg.id === root.id).manifest_path = path.join(sdk, 'Cargo.toml');
    assert.throws(() => verify(tree.replace(omni, sdk), misplaced), /Wrong staged Omni manifest/);
    const stale = structuredClone(metadata);
    stale.packages.find(pkg => pkg.name === 'wasmtime').version = '36.0.19';
    assert.throws(() => verify(tree.replace('36.0.24', '36.0.19'), stale), /Unexpected active compiler: wasmtime/);
    const foreign = structuredClone(metadata);
    foreign.packages.find(pkg => pkg.name === 'cranelift-codegen').source = 'registry+https://other.invalid';
    assert.throws(() => verify(tree, foreign), /Unexpected compiler source: cranelift-codegen/);
  } finally { fs.rmSync(fixture, { recursive: true, force: true }); }
  console.log('Candidate 2611 seven active local provider identities, registry/metadata-only split, canonical paths, aliases and feature drift checks passed');
}

function selfTest() {
  providerIdentitySelfTest();
  sharedVendorPatchSelfTest();
  packageSourceSelfTest();
  composedSelfTest();
  const meta = { packages: [{ id: 'root', name: 'polkadot-omni-node' }, { id: 'a' }, { id: 'dev' }], resolve: { nodes: [
    { id: 'root', deps: [{ pkg: 'a', dep_kinds: [{ kind: 'build' }] }, { pkg: 'dev', dep_kinds: [{ kind: 'dev' }] }] },
    { id: 'a', deps: [] }, { id: 'dev', deps: [] },
  ] } };
  assert.deepEqual([...closure(meta).reached], ['root', 'a']);
  assert.notEqual(hash('before'), hash('after'));
  const compiler = [
    { name: 'polkadot-omni-node', features: ['runtime-benchmarks'] },
    { name: 'wasmtime', version: '36.0.20' },
    { name: 'wasmtime-internal-cranelift', version: '36.0.20' },
    { name: 'cranelift-codegen', version: '0.123.20' },
  ];
  assertCompilerProfile(compiler);
  for (const [index, version] of [[1, '36.0.7'], [2, '36.0.7'], [3, '0.123.7'], [3, '0.123.19']]) {
    assert.throws(() => assertCompilerProfile(compiler.map((pkg, i) => i === index ? { ...pkg, version } : pkg)), /Uncorrected compiler/);
  }
  assert.throws(() => assertCompilerProfile(compiler.slice(0, 3)), /Missing compiler family/);
  assert.throws(() => assertCompilerProfile(compiler.map((pkg, i) => i ? pkg : { ...pkg, features: [] })), /Missing Omni runtime-benchmarks/);
  assert.equal(parentSelections.length, 9);
  assert.equal(compositionSources.length, 5);
  assert.equal(compositionPatches.length, 4);
  assertComposedIdentity({ ...composedIdentity });
  for (const key of Object.keys(composedIdentity))
    assert.throws(() => assertComposedIdentity({ ...composedIdentity, [key]: hash('unreviewed') }), /Unexpected exploratory composition delta/);
  const parent = `\nname = "prost-build"\nversion = "0.13.2"\nsource = "${registry}"\nchecksum = "fixture"\ndependencies = [\n "heck 0.4.1",\n]\n\n`;
  const retained = parent.replace('heck 0.4.1', 'heck 0.5.0');
  const target = version => `[[package]]\nname = "heck"\nversion = "${version}"\nsource = "${registry}"\n\n`;
  const lock = 'version = 4\n\n[[package]]' + parent + target('0.4.1') + target('0.5.0');
  const manifest = { packages: [{ name: 'prost-build', version: '0.13.2', source: registry,
    dependencies: [{ name: 'heck', source: registry, req: '>=0.4, <=0.5', kind: null, target: null }] }] };
  const selection = [['prost-build', '0.13.2', 'heck', '0.4.1', '0.5.0', '>=0.4, <=0.5', hash(parent), hash(retained)]];
  const retain = (text, meta = manifest, rules = selection) => retainedParentLock(text, meta, rules);
  assert.equal(retain(lock), lock.replace(parent, retained));
  for (const bad of [lock.replace('prost-build', 'changed'), lock.replace('0.13.2', '0.13.3'),
    lock.replace(registry, 'registry+unreviewed'), lock.replace('checksum = "fixture"', 'checksum = "changed"'),
    lock.replace(' "heck 0.4.1",', ''), lock.replace(parent, parent + '[[package]]' + parent),
    lock.replace(target('0.5.0'), ''), lock.replace(target('0.5.0'), target('0.5.0').replace(registry, 'registry+unreviewed'))]) {
    assert.throws(() => retain(bad));
  }
  // Even a self-consistent old block fingerprint cannot authorize a missing edge.
  const missing = parent.replace(' "heck 0.4.1",', '');
  assert.throws(() => retain(lock.replace(parent, missing), manifest,
    [[...selection[0].slice(0, 6), hash(missing), hash(retained)]]), /Missing or duplicate retained edge/);
  assert.throws(() => retain(lock, { packages: [] }), /Missing retained parent manifest/);
  for (const field of ['req', 'source', 'kind', 'target']) {
    const changed = structuredClone(manifest);
    changed.packages[0].dependencies[0][field] = 'changed';
    assert.throws(() => retain(lock, changed));
  }
  assert.throws(() => retain(lock, manifest, [[...selection[0].slice(0, 7), hash('changed')]]), /Changed retained block/);
  assert.throws(() => assertProviderGraph('/fixture', []), /Missing or duplicate selected/);
  const fixture = fs.mkdtempSync(path.join(os.tmpdir(), 'deos-corrected-node-test-'));
  try {
    const sdk = path.join(fixture, 'sdk');
    const vendor = path.join(fixture, 'vendor');
    fs.mkdirSync(sdk); fs.mkdirSync(vendor);
    fs.writeFileSync(path.join(sdk, 'Cargo.toml'), '[workspace]\n[patch.crates-io]\n');
    fs.writeFileSync(path.join(sdk, 'Cargo.lock'), 'locked');
    const script = path.join(fixture, 'builder.sh');
    fs.writeFileSync(script, 'original');
    fs.mkdirSync(path.join(sdk, path.dirname(macro)), { recursive: true });
    fs.writeFileSync(path.join(sdk, macro), 'wrong source');
    assert.throws(() => patch(sdk, vendor), /Unexpected SDK macro/);
    for (const file of ['git-refs.txt', 'retained-parents.json', 'lock-delta.patch', 'baseline-metadata.json', 'candidate-metadata.json', 'baseline-tree.txt', 'candidate-tree.txt', 'baseline.lock']) fs.writeFileSync(path.join(fixture, file), '{}');
    for (const label of ['baseline', 'candidate']) save(path.join(fixture, `${label}-closure.json`), { packages: [] });
    freeze(fixture, script, script);
    verify(fixture);
    save(path.join(fixture, 'composed-closure.json'), { packages: [] });
    assert.throws(() => freeze(fixture, script, script), /candidate-era freeze forbidden/);
    fs.unlinkSync(path.join(fixture, 'composed-closure.json'));
    save(path.join(fixture, 'source-preflight.json'), {});
    assert.throws(() => freeze(fixture, script, script), /candidate-era freeze forbidden/);
    fs.unlinkSync(path.join(fixture, 'source-preflight.json'));
    const home = path.join(fixture, 'home');
    fs.mkdirSync(home);
    for (const env of [{ HOME: home + '/.' }, { CARGO_HOME: '.' }, { RUSTUP_HOME: 'alternate' }, { RUSTUP_TOOLCHAIN: 'stable' },
      { SKIP_WASM_BUILD: '' }, { RUSTFLAGS: '' }, { CARGO_ENCODED_RUSTFLAGS: '--cfg=feature=log' },
      { RUSTC: 'wrapper' }, { RUSTC_WRAPPER: '' }, { CARGO_PROFILE_PRODUCTION_LTO: 'off' },
      { CARGO_BUILD_RUSTFLAGS: '--cfg=feature=asm' }, { CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS: '--cfg=dimpl' },
      { CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER: 'wrapper' }, { WASM_BUILD_TOOLCHAIN: 'stable' }]) {
      assert.throws(() => sourceConfiguration(sdk, env, home), /Unsupported source/);
    }
    assert.throws(() => sourceConfiguration(sdk, {}, home), /Missing source Cargo config/);
    fs.mkdirSync(path.join(fixture, '.cargo'));
    fs.writeFileSync(path.join(fixture, '.cargo/config'), '[build]\nrustflags=[]');
    // The reviewed child config is absent; neither an ancestor nor a new home
    // may silently supply it. Both must fail rather than recording new policy.
    assert.throws(() => sourceConfiguration(sdk, {}, home), /Missing source Cargo config|Unreviewed source Cargo config/);
    fs.rmSync(path.join(fixture, '.cargo'), { recursive: true });
    const consumer = path.join(fixture, 'consumer');
    fs.mkdirSync(consumer);
    fs.writeFileSync(path.join(consumer, 'Cargo.toml'), 'manifest');
    fs.writeFileSync(path.join(consumer, 'build.rs'), 'generator');
    const seal = inventory(consumer);
    for (const file of ['build.rs', 'unknown-consumer.rs', 'generator-input.bin', 'Cargo.toml']) {
      const existed = fs.existsSync(path.join(consumer, file));
      const before = existed ? fs.readFileSync(path.join(consumer, file)) : null;
      fs.writeFileSync(path.join(consumer, file), 'changed');
      assert.notDeepEqual(inventory(consumer), seal, `Unsealed consumer input: ${file}`);
      if (existed) fs.writeFileSync(path.join(consumer, file), before); else fs.unlinkSync(path.join(consumer, file));
    }
    assert.deepEqual(inventory(consumer), seal);
    fs.appendFileSync(path.join(sdk, 'Cargo.toml'), '# changed');
    assert.throws(() => verify(fixture), /Changed prepared sdk/);
    fs.writeFileSync(path.join(sdk, 'Cargo.toml'), '[workspace]\n[patch.crates-io]\n');
    verify(fixture);
    const candidate = path.join(fixture, 'candidate-2611');
    fs.mkdirSync(path.join(candidate, 'polkadot/node/primitives/src'), { recursive: true });
    fs.writeFileSync(path.join(candidate, 'Cargo.toml'), '[workspace]\n');
    fs.writeFileSync(path.join(candidate, 'Cargo.lock'), `version = 4\n\n[[package]]\nname = "${provider}"\nversion = "0.7.0"\nsource = "${registry}"\nchecksum = "${provider2611Archive}"\ndependencies = [\n "libc",\n]\n`);
    fs.writeFileSync(path.join(candidate, 'README.md'), 'fixture source\n');
    fs.writeFileSync(path.join(candidate, 'polkadot/node/primitives/Cargo.toml'), '[package]\nname = "fixture-member"\n');
    fs.symlinkSync('README.md', path.join(candidate, 'internal-link'));
    const nodeSource = path.join(candidate, candidate2611NodeVersionSource);
    fs.writeFileSync(nodeSource, 'pub const NODE_VERSION: &\'static str = "1.26.0";\n');
    const candidateGit = args => {
      const result = spawnSync('git', ['-c', 'protocol.allow=never', '--no-optional-locks', ...args], {
        cwd: candidate, encoding: 'utf8', env: { ...process.env, GIT_AUTHOR_NAME: 'fixture', GIT_AUTHOR_EMAIL: 'fixture@example.invalid',
          GIT_COMMITTER_NAME: 'fixture', GIT_COMMITTER_EMAIL: 'fixture@example.invalid',
          GIT_AUTHOR_DATE: '2000-01-01T00:00:00Z', GIT_COMMITTER_DATE: '2000-01-01T00:00:00Z' } });
      assert.equal(result.status, 0, result.stderr);
      return result.stdout;
    };
    candidateGit(['init', '-q']);
    candidateGit(['add', 'Cargo.toml', 'Cargo.lock', 'README.md', 'polkadot/node/primitives/Cargo.toml',
      'internal-link', candidate2611NodeVersionSource]);
    candidateGit(['-c', 'commit.gpgsign=false', 'commit', '-q', '-m', 'fixture']);
    candidateGit(['-c', 'tag.gpgSign=false', 'tag', '-a', '-m', 'fixture tag', 'polkadot-stable2611']);
    const candidateIdentity = {
      tag: 'polkadot-stable2611', tagObject: candidateGit(['rev-parse', '--verify', 'refs/tags/polkadot-stable2611']).trim(),
      commit: candidateGit(['rev-parse', 'HEAD']).trim(), tree: candidateGit(['rev-parse', 'HEAD^{tree}']).trim(),
      manifest: digest(path.join(candidate, 'Cargo.toml')), lock: digest(path.join(candidate, 'Cargo.lock')), nodeVersion: '1.26.0',
    };
    const candidateIndex = path.join(candidate, '.git/index');
    const candidateBefore = { files: inventory(candidate), index: fs.existsSync(candidateIndex) ? digest(candidateIndex) : null };
    assert.deepEqual(candidate2611SourceCheck(candidate, candidateIdentity), candidateIdentity);
    assert.deepEqual(inventory(candidate), candidateBefore.files, 'Candidate source check mutated source tree');
    assert.equal(fs.existsSync(candidateIndex) ? digest(candidateIndex) : null, candidateBefore.index, 'Candidate source check mutated git index');
    assert.throws(() => candidate2611SourceCheck(candidate), /Candidate SDK commit drift/);
    for (const field of Object.keys(candidateIdentity)) {
      assert.throws(() => candidate2611SourceIdentity(candidate,
        { ...candidateIdentity, [field]: field === 'nodeVersion' ? '1.26.1' : hash('unreviewed') }), /Candidate SDK .* drift/);
    }
    for (const [file, changed, pattern] of [
      [path.join(candidate, 'Cargo.toml'), '[workspace]\n# drift\n', /Candidate SDK manifest drift/],
      [path.join(candidate, 'Cargo.lock'), 'version = 4\n# drift\n', /Candidate SDK lock drift/],
      [nodeSource, 'pub const NODE_VERSION: &\'static str = "1.26.1";\n', /Candidate SDK node version drift/],
    ]) {
      const bytes = fs.readFileSync(file, 'utf8');
      fs.writeFileSync(file, changed);
      assert.throws(() => candidate2611SourceIdentity(candidate, candidateIdentity), pattern);
      fs.writeFileSync(file, bytes);
    }
    const nonPinned = path.join(candidate, 'README.md');
    const nonPinnedBytes = fs.readFileSync(nonPinned, 'utf8');
    fs.writeFileSync(nonPinned, 'unstaged drift\n');
    assert.throws(() => candidate2611SourceIdentity(candidate, candidateIdentity), /Candidate SDK worktree drift/);
    candidateGit(['add', 'README.md']);
    assert.throws(() => candidate2611SourceIdentity(candidate, candidateIdentity), /Candidate SDK worktree drift/);
    fs.writeFileSync(nonPinned, nonPinnedBytes);
    candidateGit(['add', 'README.md']);
    candidateGit(['-c', 'tag.gpgSign=false', 'tag', '-f', 'polkadot-stable2611', 'HEAD']);
    assert.equal(candidateGit(['cat-file', '-t', 'refs/tags/polkadot-stable2611']).trim(), 'commit');
    assert.throws(() => candidate2611SourceIdentity(candidate, candidateIdentity), /Candidate SDK tag type drift/);
    candidateGit(['update-ref', 'refs/tags/polkadot-stable2611', candidateIdentity.tagObject]);
    candidateGit(['-c', 'tag.gpgSign=false', 'tag', '-f', '-a', '-m', 'different fixture tag', 'polkadot-stable2611', 'HEAD']);
    assert.notEqual(candidateGit(['rev-parse', '--verify', 'refs/tags/polkadot-stable2611']).trim(), candidateIdentity.tagObject);
    assert.equal(candidateGit(['rev-parse', '--verify', 'refs/tags/polkadot-stable2611^{commit}']).trim(), candidateIdentity.commit);
    assert.throws(() => candidate2611SourceIdentity(candidate, candidateIdentity), /Candidate SDK tag object drift/);
    candidateGit(['update-ref', 'refs/tags/polkadot-stable2611', candidateIdentity.tagObject]);
    assert.deepEqual(candidate2611SourceIdentity(candidate, candidateIdentity), candidateIdentity);
    const candidateExclude = path.join(candidate, '.git/info/exclude');
    const candidateExcludeBytes = fs.readFileSync(candidateExclude);
    for (const [name, ignored] of [['untracked-extra', false], ['ignored-extra', true]]) {
      const extra = path.join(candidate, name);
      if (ignored) fs.writeFileSync(candidateExclude, candidateExcludeBytes + `${name}\n`);
      fs.writeFileSync(extra, 'extra\n');
      const withExtra = inventory(candidate);
      const withExtraIndex = fs.existsSync(candidateIndex) ? digest(candidateIndex) : null;
      try {
        assert.throws(() => candidate2611SourceCheck(candidate, candidateIdentity), /Candidate SDK worktree drift/);
        assert.deepEqual(inventory(candidate), withExtra, `Candidate source check mutated tree for ${name}`);
        assert.equal(fs.existsSync(candidateIndex) ? digest(candidateIndex) : null, withExtraIndex,
          `Candidate source check mutated git index for ${name}`);
      } finally {
        fs.unlinkSync(extra);
        if (ignored) fs.writeFileSync(candidateExclude, candidateExcludeBytes);
      }
    }
    assert.deepEqual(candidate2611SourceCheck(candidate, candidateIdentity), candidateIdentity);
    const candidateGraph = path.join(fixture, 'candidate-graph-2611');
    const stagedSdk = path.join(candidateGraph, 'sdk');
    const stagedProvider = path.join(candidateGraph, 'vendor', provider2611Dir);
    const sharedVendor = candidate2611SharedVendor;
    fs.mkdirSync(candidateGraph, { recursive: true });
    fs.cpSync(candidate, stagedSdk, { recursive: true, verbatimSymlinks: true, filter: source => {
      const relative = path.relative(candidate, source);
      return relative !== '.git' && !relative.startsWith(`.git${path.sep}`);
    } });
    fs.cpSync(sharedVendor, stagedProvider, { recursive: true, verbatimSymlinks: true });
    const candidateManifest = fs.readFileSync(path.join(candidate, 'Cargo.toml'), 'utf8');
    const candidateLock = fs.readFileSync(path.join(candidate, 'Cargo.lock'), 'utf8');
    const stagedManifest = '[workspace]\n\n[patch.crates-io]\nstr0m-openssl = { path = "../vendor/str0m-openssl-0.7.0" }\n';
    assert.equal(candidate2611PatchedManifest(candidateManifest), stagedManifest);
    assert.equal(candidate2611PatchedManifest('[workspace]\n[patch.crates-io]\n'),
      '[workspace]\n[patch.crates-io]\nstr0m-openssl = { path = "../vendor/str0m-openssl-0.7.0" }\n');
    assert.throws(() => candidate2611PatchedManifest('[patch.crates-io]\nstr0m-openssl = { path = "x" }\n'),
      /already patches provider/);
    const manifestFile = path.join(stagedSdk, 'Cargo.toml');
    const lockFile = path.join(stagedSdk, 'Cargo.lock');
    fs.writeFileSync(manifestFile, stagedManifest);
    const stagedLock = candidateLock.replace(`source = "${registry}"\nchecksum = "${provider2611Archive}"\n`, '');
    assert.notEqual(stagedLock, candidateLock);
    fs.writeFileSync(lockFile, stagedLock);
    const stagedBefore = inventory(candidateGraph);
    const sharedBefore = inventory(sharedVendor);
    const stagedInputs = candidate2611StagedGraphInputs(candidateGraph, candidate, candidateIdentity);
    assert.equal(stagedInputs.sdk, stagedSdk);
    assert.equal(stagedInputs.vendor, path.join(candidateGraph, 'vendor'));
    assert.equal(stagedInputs.providerDir, stagedProvider);
    assert.equal(stagedInputs.sharedVendor, sharedVendor);
    assert.deepEqual(inventory(candidateGraph), stagedBefore, 'Staged graph input check mutated graph');
    assert.deepEqual(inventory(sharedVendor), sharedBefore, 'Staged graph input check mutated shared vendor');
    for (const [name, ignored] of [['staged-untracked-extra', false], ['staged-ignored-extra', true]]) {
      if (ignored) fs.writeFileSync(candidateExclude, candidateExcludeBytes + `${name}\n`);
      const pristineExtra = path.join(candidate, name);
      const stagedExtra = path.join(stagedSdk, name);
      fs.writeFileSync(pristineExtra, 'identical extra\n');
      fs.writeFileSync(stagedExtra, 'identical extra\n');
      try {
        assert.throws(() => candidate2611StagedGraphInputs(candidateGraph, candidate, candidateIdentity),
          /Candidate SDK worktree drift/);
      } finally {
        fs.unlinkSync(pristineExtra);
        fs.unlinkSync(stagedExtra);
        if (ignored) fs.writeFileSync(candidateExclude, candidateExcludeBytes);
      }
    }
    assert.deepEqual(inventory(candidateGraph), stagedBefore, 'Staged extra checks left graph state');
    assert.deepEqual(inventory(candidate), candidateBefore.files, 'Staged extra checks left pristine state');
    assert.throws(() => candidate2611StagedGraphInputs(candidateGraph, candidate,
      { ...candidateIdentity, commit: hash('drift') }), /Candidate SDK commit drift/);
    assert.throws(() => candidate2611StagedGraphInputs(`${candidateGraph}/sdk/..`, candidate, candidateIdentity),
      /Candidate graph root must be canonical/);
    const stagedMemberManifest = path.join(stagedSdk, 'polkadot/node/primitives/Cargo.toml');
    const stagedMemberManifestBytes = fs.readFileSync(stagedMemberManifest);
    fs.writeFileSync(stagedMemberManifest, '[package]\nname = "changed-member"\n');
    assert.throws(() => candidate2611StagedGraphInputs(candidateGraph, candidate, candidateIdentity),
      /Staged candidate sdk differs from pristine source/);
    fs.writeFileSync(stagedMemberManifest, stagedMemberManifestBytes);
    const stagedReadme = path.join(stagedSdk, 'README.md');
    const stagedReadmeBytes = fs.readFileSync(stagedReadme);
    fs.appendFileSync(stagedReadme, 'drift\n');
    assert.throws(() => candidate2611StagedGraphInputs(candidateGraph, candidate, candidateIdentity),
      /Staged candidate sdk differs from pristine source/);
    fs.writeFileSync(stagedReadme, stagedReadmeBytes);
    const stagedLink = path.join(stagedSdk, 'internal-link');
    fs.unlinkSync(stagedLink);
    fs.writeFileSync(stagedLink, stagedReadmeBytes);
    assert.throws(() => candidate2611StagedGraphInputs(candidateGraph, candidate, candidateIdentity),
      /Staged candidate sdk differs from pristine source/);
    fs.unlinkSync(stagedLink);
    fs.symlinkSync('README.md', stagedLink);
    const stagedGit = path.join(stagedSdk, '.git');
    fs.mkdirSync(stagedGit);
    assert.throws(() => candidate2611StagedGraphInputs(candidateGraph, candidate, candidateIdentity),
      /Staged candidate sdk must not contain \.git/);
    fs.rmdirSync(stagedGit);
    assert.equal(candidate2611StagedGraphInputs(candidateGraph, candidate, candidateIdentity).sdk, stagedSdk);
    for (const [changed, pattern] of [
      [`${stagedManifest}# extra\n`, /Candidate graph manifest differs beyond intended provider patch/],
      [stagedManifest.replace(provider2611Dir, provider), /Candidate graph manifest differs beyond intended provider patch/],
      [candidateManifest, /Candidate graph manifest differs beyond intended provider patch/],
    ]) {
      fs.writeFileSync(manifestFile, changed);
      assert.throws(() => candidate2611StagedGraphInputs(candidateGraph, candidate, candidateIdentity), pattern);
      fs.writeFileSync(manifestFile, stagedManifest);
    }
    for (const [changed, pattern] of [
      [stagedLock.replace(' "libc",', ' "openssl",'), /Unrelated provider lock delta/],
      [candidateLock, /already carries source or checksum/],
      [`${stagedLock}\n[[package]]\nname = "extra"\nversion = "1"\n`, /Unrelated provider lock delta/],
    ]) {
      fs.writeFileSync(lockFile, changed);
      assert.throws(() => candidate2611StagedGraphInputs(candidateGraph, candidate, candidateIdentity), pattern);
      fs.writeFileSync(lockFile, stagedLock);
    }
    const stagedNote = path.join(stagedProvider, 'SECURITY-BACKPORT.md');
    const stagedNoteBytes = fs.readFileSync(stagedNote);
    fs.appendFileSync(stagedNote, 'drift\n');
    assert.throws(() => candidate2611StagedGraphInputs(candidateGraph, candidate, candidateIdentity),
      /Candidate provider vendor differs from shared vendor/);
    fs.writeFileSync(stagedNote, stagedNoteBytes);
    fs.renameSync(stagedSdk, `${stagedSdk}.real`);
    fs.symlinkSync(`${stagedSdk}.real`, stagedSdk);
    assert.throws(() => candidate2611StagedGraphInputs(candidateGraph, candidate, candidateIdentity),
      /Staged candidate sdk must be a plain directory/);
    fs.unlinkSync(stagedSdk);
    fs.renameSync(`${stagedSdk}.real`, stagedSdk);
    fs.renameSync(stagedProvider, `${stagedProvider}.real`);
    fs.symlinkSync(sharedVendor, stagedProvider);
    assert.throws(() => candidate2611StagedGraphInputs(candidateGraph, candidate, candidateIdentity),
      /Staged candidate provider vendor must be a plain directory/);
    fs.unlinkSync(stagedProvider);
    fs.renameSync(`${stagedProvider}.real`, stagedProvider);
    const syntheticProviderMetadata = {
      workspace_root: stagedSdk,
      packages: [
        { id: 'root', name: 'polkadot-omni-node', version: '1', source: null, manifest_path: path.join(stagedSdk, 'Cargo.toml') },
        { id: 'str0m', name: 'str0m', version: '0.25.0', source: registry, manifest_path: '/registry/str0m/Cargo.toml',
          features: { openssl: [], vendored: [] } },
        { id: 'ssl', name: provider, version: '0.7.0', source: null, manifest_path: path.join(stagedProvider, 'Cargo.toml'),
          features: { dimpl: [], fips140: [], vendored: ['openssl/vendored'] } },
      ],
      resolve: { nodes: [
        { id: 'str0m', features: ['openssl', 'vendored'], deps: [] },
        { id: 'ssl', features: ['vendored'], deps: [] },
      ] },
    };
    const syntheticTree = `0polkadot-omni-node v1 (${stagedSdk})|\n1str0m v0.25.0 (/registry/str0m)|openssl,vendored\n2${provider} v0.7.0 (${stagedProvider})|vendored\n`;
    const synthetic = candidate2611ProviderGraph(JSON.stringify(syntheticProviderMetadata), syntheticTree, stagedSdk,
      path.join(candidateGraph, 'vendor'));
    assert(synthetic.some(pkg => pkg.name === provider && pkg.version === '0.7.0'));
    assert.throws(() => candidate2611ProviderGraph(
      JSON.stringify({ ...syntheticProviderMetadata, workspace_root: '/wrong' }), syntheticTree, stagedSdk,
      path.join(candidateGraph, 'vendor')), /Candidate graph metadata workspace drift/);
    const wrongFeatures = structuredClone(syntheticProviderMetadata);
    wrongFeatures.resolve.nodes[1].features = ['dimpl'];
    assert.throws(() => candidate2611ProviderGraph(JSON.stringify(wrongFeatures), syntheticTree, stagedSdk,
      path.join(candidateGraph, 'vendor')), /Provider metadata must select Ossl vendored/);
    const wrongVersion = structuredClone(syntheticProviderMetadata);
    wrongVersion.packages[2].version = '0.6.0';
    wrongVersion.resolve.nodes[1].id = 'ssl';
    const wrongVersionTree = syntheticTree.replace(`${provider} v0.7.0`, `${provider} v0.6.0`);
    assert.throws(() => candidate2611ProviderGraph(JSON.stringify(wrongVersion), wrongVersionTree, stagedSdk,
      path.join(candidateGraph, 'vendor')), /Selected provider version drift/);
    assert.deepEqual(inventory(candidateGraph), stagedBefore, 'Staged graph tests left state');
    assert.deepEqual(inventory(sharedVendor), sharedBefore, 'Shared vendor tests left state');
    // Reusable materialization derives both lock variants from fixed inputs in
    // a new exclusive destination without touching pristine/shared sources.
    const tinyProviderOnlyPin = hash(stagedLock);
    const materializationPins = { providerOnlyLock: tinyProviderOnlyPin, family: candidate2611FamilyPins };
    const materializedGraph = path.join(fixture, 'materialized-2611');
    const materialized = candidate2611MaterializeGraph(candidate, materializedGraph, candidateIdentity,
      false, materializationPins);
    assert.equal(materialized.wasmtimeFamily, false);
    assert.equal(materialized.graphRoot, materializedGraph);
    assert.equal(materialized.sdk, path.join(materializedGraph, 'sdk'));
    assert.equal(materialized.vendor, path.join(materializedGraph, 'vendor'));
    assert.equal(materialized.providerDir, path.join(materializedGraph, 'vendor', provider2611Dir));
    assert.equal(fs.readFileSync(path.join(materializedGraph, 'sdk/Cargo.toml'), 'utf8'), stagedManifest);
    assert.equal(fs.readFileSync(path.join(materializedGraph, 'sdk/Cargo.lock'), 'utf8'), stagedLock);
    assert.deepEqual(materialized.snapshots.graph, inventory(materializedGraph));
    assert.deepEqual(inventory(candidate), candidateBefore.files, 'Materialization mutated pristine source');
    assert.deepEqual(inventory(sharedVendor), sharedBefore, 'Materialization mutated shared vendor');
    const existingDestination = path.join(fixture, 'existing-materialized-2611');
    fs.mkdirSync(existingDestination);
    fs.writeFileSync(path.join(existingDestination, 'keep'), 'existing');
    assert.throws(() => candidate2611MaterializeGraph(candidate, existingDestination, candidateIdentity,
      false, materializationPins), /Refusing existing candidate graph destination/);
    assert.equal(fs.readFileSync(path.join(existingDestination, 'keep'), 'utf8'), 'existing');
    const existingFile = path.join(fixture, 'existing-materialized-file');
    fs.writeFileSync(existingFile, 'keep');
    assert.throws(() => candidate2611MaterializeGraph(candidate, existingFile, candidateIdentity,
      false, materializationPins), /Refusing existing candidate graph destination/);
    assert.equal(fs.readFileSync(existingFile, 'utf8'), 'keep');
    assert.throws(() => candidate2611MaterializeGraph(candidate, 'relative-materialized', candidateIdentity,
      false, materializationPins), /normalized absolute path/);
    const nestedPristine = path.join(candidate, 'nested-materialized-2611');
    assert.throws(() => candidate2611MaterializeGraph(candidate, nestedPristine, candidateIdentity,
      false, materializationPins), /must not nest with inputs/);
    assert(!fs.lstatSync(nestedPristine, { throwIfNoEntry: false }));
    const nestedShared = path.join(sharedVendor, 'nested-materialized-2611');
    assert.throws(() => candidate2611MaterializeGraph(candidate, nestedShared, candidateIdentity,
      false, materializationPins), /must not nest with inputs/);
    assert(!fs.lstatSync(nestedShared, { throwIfNoEntry: false }));
    assert.deepEqual(inventory(candidate), candidateBefore.files, 'Refused materialization mutated pristine source');
    assert.deepEqual(inventory(sharedVendor), sharedBefore, 'Refused materialization mutated shared vendor');
    fs.appendFileSync(script, 'changed');
    assert.throws(() => verify(fixture), /Changed script/);
    fs.writeFileSync(script, 'original');
    fs.appendFileSync(path.join(fixture, 'candidate-metadata.json'), 'changed');
    assert.throws(() => verify(fixture), /Changed proof/);
    fs.writeFileSync(path.join(sdk, 'Cargo.toml'), [
      'anyhow = { version = "1.0.81", default-features = false }',
      'memmap2 = { version = "0.9.3" }', 'rustix = { version = "1.0.3" }',
      'tokio = { version = "1.45.0" }', 'tracing-subscriber = { version = "=0.3.19" }',
    ].join('\n'));
    composeMinimums(fixture);
    assert(fs.readFileSync(path.join(sdk, 'Cargo.toml'), 'utf8').includes('version = "=0.3.20"'));
    assert.throws(() => composeMinimums(fixture), /Changed manifest minimum/);
    assert.throws(() => assertCompositionSources(fixture));
    for (const [dir] of compositionSources) copyPackageSource(fileURLToPath(new URL(`../template/vendor/${dir}/`, import.meta.url)), path.join(vendor, dir));
    assertCompositionSources(fixture);
    const hickory = path.join(vendor, 'hickory-proto');
    fs.mkdirSync(path.join(hickory, 'src/target'));
    for (const name of ['src/lib.rs', 'Cargo.toml', 'build.rs', 'generator-input.bin', 'src/target/payload']) {
      const file = path.join(hickory, name), before = fs.existsSync(file) ? fs.readFileSync(file) : null;
      fs.writeFileSync(file, 'unaccepted source');
      assert.throws(() => assertCompositionSources(fixture), /Changed composed source: hickory-proto/);
      if (before) fs.writeFileSync(file, before); else fs.unlinkSync(file);
    }
    assertCompositionSources(fixture);
    fs.appendFileSync(path.join(vendor, 'lru-0.7.8/src/lib.rs'), '// drift');
    assert.throws(() => assertCompositionSources(fixture), /Changed composed source/);
    fs.writeFileSync(path.join(sdk, 'Cargo.toml'), '[workspace]\n[patch.crates-io]\n');
    const providerDir = path.join(vendor, provider);
    fs.cpSync(new URL('../template/vendor/str0m-openssl/', import.meta.url), providerDir, { recursive: true });
    assertProviderSource(vendor);
    patchProvider(sdk, vendor);
    assert.throws(() => patchProvider(sdk, vendor), /Duplicate provider patch/);
    fs.appendFileSync(path.join(providerDir, 'src/dtls_ossl.rs'), '// drift');
    assert.throws(() => assertProviderSource(vendor), /Changed reviewed provider source/);
    const id = name => `fixture#${name}`;
    const chosen = [
      { id: id(provider), name: provider, version: '0.6.0', source: null, manifest: path.join(fixture, `vendor/${provider}/Cargo.toml`), features: ['vendored'], parents: [id('str0m')] },
      { id: id('str0m'), name: 'str0m', version: '0.23.1', features: ['openssl', 'vendored'], parents: [id('litep2p')] },
      { id: id('litep2p'), name: 'litep2p', version: '0.15.3', features: ['webrtc'], parents: [id('sc-network')] },
      { id: id('sc-network'), name: 'sc-network', version: '0.60.0', parents: [] },
    ];
    assertProviderGraph(fixture, chosen);
    assert.throws(() => assertProviderGraph(fixture, chosen.map((pkg, i) => i ? pkg : {
      ...pkg, manifest: path.join(fixture, `vendor/${provider}-0.7.0/Cargo.toml`),
    })), /Selected provider path drift/);
    // Exercise the 2611 provider transition with compact synthetic locks. The
    // expected digest is pinned to the independently constructed baseline.
    const v2611 = '0.7.0';
    const checksum2611 = provider2611Archive;
    const providerHeader2611 = `[[package]]\nname = "${provider}"\nversion = "${v2611}"\n`;
    const baseline2611 = `version = 4\n\n[[package]]\nname = "str0m"\nversion = "0.23.1"\nsource = "${registry}"\nchecksum = "str0m-fixture"\ndependencies = [\n "str0m-openssl",\n]\n\n${providerHeader2611}source = "${registry}"\nchecksum = "${checksum2611}"\ndependencies = [\n "libc",\n]\n\n[[package]]\nname = "libc"\nversion = "0.2.180"\nsource = "${registry}"\nchecksum = "libc-fixture"\n`;
    const patched2611 = baseline2611.replace(
      `${providerHeader2611}source = "${registry}"\nchecksum = "${checksum2611}"\n`, providerHeader2611);
    assert.notEqual(patched2611, baseline2611);
    const baseline2611Digest = 'e6596457032c870197551684677d7171256c4fc92bb6fa7e9252b14dcfe827d4';
    assert.equal(hash(baseline2611), baseline2611Digest);
    assert.equal(restoreProviderLock(patched2611, v2611, checksum2611, baseline2611Digest), baseline2611);
    assert.throws(() => restoreProviderLock(patched2611, '0.6.0', checksum2611, baseline2611Digest),
      /Missing or duplicate provider lock/);
    assert.throws(() => restoreProviderLock(patched2611.replace(`name = "${provider}"\nversion = "${v2611}"`,
      `name = "str0m-wrong"\nversion = "${v2611}"`), v2611, checksum2611, baseline2611Digest),
      /Missing or duplicate provider lock/);
    assert.throws(() => restoreProviderLock(patched2611 + `\n${providerHeader2611}dependencies = []\n`,
      v2611, checksum2611, baseline2611Digest), /Missing or duplicate provider lock/);
    assert.throws(() => restoreProviderLock(patched2611, v2611, hash('wrong-checksum'), baseline2611Digest),
      /Unrelated provider lock delta/);
    assert.throws(() => restoreProviderLock(patched2611.replace(providerHeader2611,
      `${providerHeader2611}source = "registry+https://wrong.invalid"\n`), v2611, checksum2611, baseline2611Digest),
      /already carries source or checksum/);
    assert.throws(() => restoreProviderLock(patched2611.replace(providerHeader2611,
      `${providerHeader2611}checksum = "wrong"\n`), v2611, checksum2611, baseline2611Digest),
      /already carries source or checksum/);
    assert.throws(() => restoreProviderLock(patched2611.replace(' "libc",', ' "openssl",'),
      v2611, checksum2611, baseline2611Digest), /Unrelated provider lock delta/);
    assert.throws(() => restoreProviderLock(patched2611.replace(' "str0m-openssl",', ' "str0m-openssl 0.6.0",'),
      v2611, checksum2611, baseline2611Digest), /Unrelated provider lock delta/);
    const patched2611Digest = hash(patched2611);
    assert.equal(candidate2611ProviderOnlyLockBaseline(baseline2611, patched2611Digest), patched2611);
    assert.throws(() => candidate2611ProviderOnlyLockBaseline(patched2611, patched2611Digest),
      /Missing or duplicate 0.7.0 provider lock source\/checksum/);
    assert.throws(() => candidate2611ProviderOnlyLockBaseline(baseline2611.replace(
      `${providerHeader2611}source = "${registry}"\n`, providerHeader2611), patched2611Digest),
      /Missing or duplicate 0.7.0 provider lock source\/checksum/);
    assert.throws(() => candidate2611ProviderOnlyLockBaseline(baseline2611.replace(
      provider2611Archive, hash('wrong-provider-checksum')), patched2611Digest),
      /Missing or duplicate 0.7.0 provider lock source\/checksum/);
    assert.throws(() => candidate2611ProviderOnlyLockBaseline(baseline2611.replace(' "libc",', ' "openssl",'),
      patched2611Digest), /Unexpected candidate provider-only lock delta/);
    const legacyProvider = path.join(fixture, 'legacy-provider');
    fs.mkdirSync(path.join(legacyProvider, 'sdk'), { recursive: true });
    fs.writeFileSync(path.join(legacyProvider, 'sdk/Cargo.lock'), patched2611);
    assert.throws(() => providerLock(legacyProvider), /Missing or duplicate provider lock/);
    // Exercise the separate provider-plus-Wasmtime-family lock check with
    // compact synthetic locks; exact digests pin both graph identities.
    const familyProvider = `[[package]]\nname = "${provider}"\nversion = "${v2611}"\ndependencies = [\n "libc",\n]\n\n`;
    const familyParent = `[[package]]\nname = "fixture-parent"\nversion = "1.0.0"\nsource = "${registry}"\nchecksum = "parent-fixture"\ndependencies = [\n "cranelift-codegen",\n "wasmtime",\n]\n\n`;
    const familyFixtureChecksum = (name, side) => hash(`fixture-${side}-${name}`);
    const familyBlocks = old => candidate2611WasmtimeFamily.map(([name, oldVersion, newVersion]) => {
      const version = old ? oldVersion : newVersion;
      const checksum = familyFixtureChecksum(name, old ? 'old' : 'new');
      const dependencies = name === 'wasmtime' ? 'dependencies = [\n "wasmtime-environ",\n]\n\n'
        : name === 'cranelift-codegen' ? 'dependencies = [\n "cranelift-bforest",\n]\n\n' : '\n';
      return `[[package]]\nname = "${name}"\nversion = "${version}"\nsource = "${registry}"\nchecksum = "${checksum}"\n${dependencies}`;
    }).join('');
    const familyBaselineLock = `version = 4\n\n${familyProvider}${familyParent}${familyBlocks(true)}`;
    const familyUpdatedLock = `version = 4\n\n${familyProvider}${familyParent}${familyBlocks(false)}`;
    const familySourceLock = `version = 4\n\n${familyBlocks(false)}`;
    const familyBaselineDigest = '9504353c20425783168704f290e237b6af409928f601b5bdc8e1a471053a2718';
    const familyUpdatedDigest = '387ecb46635ff92710d6507ec69c783a92d24c8ee8944f2b2cc904eb7aa05377';
    const familyTupleDigest = hash(JSON.stringify(candidate2611WasmtimeFamily.map(([name, oldVersion, newVersion]) =>
      [name, oldVersion, familyFixtureChecksum(name, 'old'), newVersion, familyFixtureChecksum(name, 'new')])));
    const familyDerive = (baseline = familyBaselineLock, source = familySourceLock,
      expectedTuples = familyTupleDigest, expectedFamily = familyUpdatedDigest) =>
      candidate2611DeriveWasmtimeFamilyLock(baseline, source, expectedTuples, expectedFamily);
    const familyCheck = (text, expectedFamily = hash(text), source = familySourceLock) =>
      candidate2611ProviderFamilyLockCheck(text, familyBaselineLock, source, expectedFamily,
        familyBaselineDigest, familyTupleDigest);
    assert.equal(hash(familyBaselineLock), familyBaselineDigest);
    assert.equal(hash(familyUpdatedLock), familyUpdatedDigest);
    assert.equal(familyDerive(), familyUpdatedLock);
    assert.equal(familyCheck(familyUpdatedLock, familyUpdatedDigest), familyBaselineLock);
    assert.throws(() => projectWasmtimeFamilyLock(familyBaselineLock,
      hash(familyUpdatedLock)), /Unexpected candidate Wasmtime family tuples/);
    assert.throws(() => projectWasmtimeFamilyLock(familyBaselineLock),
      /requires a caller expected output SHA-256/);
    assert.throws(() => projectWasmtimeFamilyLock(familyBaselineLock, 'not-a-digest'),
      /expected output must be a SHA-256 digest/);
    assert.throws(() => projectWasmtimeFamilyLock(Buffer.from(familyBaselineLock),
      hash(familyUpdatedLock)), /baseline must be a string/);
    const familyPristineLock = familyBaselineLock.replace(familyProvider,
      `[[package]]\nname = "${provider}"\nversion = "${v2611}"\nsource = "${registry}"\nchecksum = "${checksum2611}"\ndependencies = [\n "libc",\n]\n\n`);
    assert.notEqual(familyPristineLock, familyBaselineLock);
    assert.equal(candidate2611ProviderOnlyLockBaseline(familyPristineLock, familyBaselineDigest), familyBaselineLock);
    const familyPristineDigest = hash(familyPristineLock);
    const familyPins = { text: familyUpdatedDigest, baseline: familyBaselineDigest, tuples: familyTupleDigest,
      source: familySourceLock };
    candidate2611RestoreStagedLock(familyUpdatedLock, familyPristineLock, familyPristineDigest, true, familyPins);
    assert.throws(() => candidate2611RestoreStagedLock(familyUpdatedLock, familyPristineLock,
      familyPristineDigest, false, familyPins), /Unrelated provider lock delta/);
    assert.throws(() => candidate2611RestoreStagedLock(familyBaselineLock, familyPristineLock,
      familyPristineDigest, true, familyPins), /Unexpected candidate Wasmtime family lock delta/);
    assert.throws(() => candidate2611RestoreStagedLock(familyUpdatedLock, familyPristineLock,
      hash('wrong-pristine'), true, familyPins), /Unrelated provider lock delta/);
    assert.throws(() => candidate2611RestoreStagedLock(familyUpdatedLock, familyPristineLock,
      familyPristineDigest, true, { ...familyPins, baseline: hash('wrong-baseline') }),
      /Unexpected candidate provider-only lock delta/);
    const familyCandidate = path.join(fixture, 'candidate-2611-family');
    fs.mkdirSync(path.join(familyCandidate, 'polkadot/node/primitives/src'), { recursive: true });
    fs.writeFileSync(path.join(familyCandidate, 'Cargo.toml'), '[workspace]\n');
    fs.writeFileSync(path.join(familyCandidate, 'Cargo.lock'), familyPristineLock);
    fs.writeFileSync(path.join(familyCandidate, 'README.md'), 'fixture family source\n');
    fs.writeFileSync(path.join(familyCandidate, 'polkadot/node/primitives/Cargo.toml'),
      '[package]\nname = "fixture-member"\n');
    fs.writeFileSync(path.join(familyCandidate, candidate2611NodeVersionSource),
      'pub const NODE_VERSION: &\'static str = "1.26.0";\n');
    const familyGit = args => {
      const result = spawnSync('git', ['-c', 'protocol.allow=never', '--no-optional-locks', ...args], {
        cwd: familyCandidate, encoding: 'utf8', env: { ...process.env, GIT_AUTHOR_NAME: 'fixture',
          GIT_AUTHOR_EMAIL: 'fixture@example.invalid', GIT_COMMITTER_NAME: 'fixture',
          GIT_COMMITTER_EMAIL: 'fixture@example.invalid',
          GIT_AUTHOR_DATE: '2000-01-01T00:00:00Z', GIT_COMMITTER_DATE: '2000-01-01T00:00:00Z' } });
      assert.equal(result.status, 0, result.stderr);
      return result.stdout;
    };
    familyGit(['init', '-q']);
    familyGit(['add', 'Cargo.toml', 'Cargo.lock', 'README.md', 'polkadot/node/primitives/Cargo.toml',
      candidate2611NodeVersionSource]);
    familyGit(['-c', 'commit.gpgsign=false', 'commit', '-q', '-m', 'fixture']);
    familyGit(['-c', 'tag.gpgSign=false', 'tag', '-a', '-m', 'fixture tag', 'polkadot-stable2611']);
    const familyIdentity = {
      tag: 'polkadot-stable2611',
      tagObject: familyGit(['rev-parse', '--verify', 'refs/tags/polkadot-stable2611']).trim(),
      commit: familyGit(['rev-parse', 'HEAD']).trim(),
      tree: familyGit(['rev-parse', 'HEAD^{tree}']).trim(),
      manifest: digest(path.join(familyCandidate, 'Cargo.toml')),
      lock: digest(path.join(familyCandidate, 'Cargo.lock')),
      nodeVersion: '1.26.0',
    };
    const familyBefore = inventory(familyCandidate);
    const familyMaterializedGraph = path.join(fixture, 'materialized-2611-family');
    const familyMaterialized = candidate2611MaterializeGraph(familyCandidate, familyMaterializedGraph,
      familyIdentity, true, { providerOnlyLock: familyBaselineDigest, family: familyPins });
    assert.equal(familyMaterialized.wasmtimeFamily, true);
    assert.equal(fs.readFileSync(path.join(familyMaterializedGraph, 'sdk/Cargo.lock'), 'utf8'), familyUpdatedLock);
    assert.equal(fs.readFileSync(path.join(familyMaterializedGraph, 'sdk/Cargo.toml'), 'utf8'),
      candidate2611PatchedManifest('[workspace]\n'));
    assert.deepEqual(inventory(familyCandidate), familyBefore, 'Family materialization mutated pristine source');
    // Compose family materialization with the shared-vendor patch and exact
    // seven package-root selection in an isolated disposable graph.
    const sharedSelectionSource = path.join(fixture, 'shared-vendor-2611');
    fs.mkdirSync(sharedSelectionSource);
    for (const name of candidate2611SharedVendorPackageRoots) {
      const root = path.join(sharedSelectionSource, name);
      if (name === provider2611Dir) {
        fs.cpSync(candidate2611SharedVendor, root, { recursive: true, verbatimSymlinks: true });
      } else {
        fs.mkdirSync(path.join(root, 'src/target'), { recursive: true });
        fs.mkdirSync(path.join(root, 'target'), { recursive: true });
        fs.mkdirSync(path.join(root, '.git'), { recursive: true });
        fs.writeFileSync(path.join(root, 'Cargo.toml'), `name = "${name}"\n`);
        fs.writeFileSync(path.join(root, 'src/lib.rs'), `// ${name}\n`);
        fs.chmodSync(path.join(root, 'src/lib.rs'), 0o755);
        fs.writeFileSync(path.join(root, 'src/target/kept.rs'), 'kept nested source\n');
        fs.writeFileSync(path.join(root, 'target/ignored-output'), 'ignored package output\n');
        fs.writeFileSync(path.join(root, '.git/config'), 'ignored vcs metadata\n');
      }
    }
    const providerFixtureRoot = path.join(sharedSelectionSource, provider2611Dir);
    fs.mkdirSync(path.join(providerFixtureRoot, 'target'), { recursive: true });
    fs.mkdirSync(path.join(providerFixtureRoot, '.git'), { recursive: true });
    fs.writeFileSync(path.join(providerFixtureRoot, 'target/ignored-output'), 'ignored provider output\n');
    fs.writeFileSync(path.join(providerFixtureRoot, '.git/config'), 'ignored provider metadata\n');
    const sharedSelectionEntries = candidate2611SharedVendorPackageRoots.map(name =>
      [name, packageSourceInventory(path.join(sharedSelectionSource, name))]);
    assert(sharedSelectionEntries.some(([name, entries]) => name === 'crypto-bigint' &&
      entries.some(([relative]) => relative === path.join('src', 'target', 'kept.rs'))));
    assert(!sharedSelectionEntries.some(([, entries]) => entries.some(([relative]) =>
      relative === 'target' || relative === '.git' || relative.startsWith(`target${path.sep}`) ||
      relative.startsWith(`.git${path.sep}`))));
    const sharedSelectionDigest = hash(JSON.stringify(sharedSelectionEntries));
    const sharedSelection = { source: sharedSelectionSource,
      roots: candidate2611SharedVendorPackageRoots, digest: sharedSelectionDigest };
    const sharedSelectionBefore = inventory(sharedSelectionSource);
    const familyStagedManifest = candidate2611PatchedManifest(
      fs.readFileSync(path.join(familyCandidate, 'Cargo.toml'), 'utf8'));
    const fullFixturePatch = (file, before, after) => {
      const beforeLines = (before.endsWith('\n') ? before.slice(0, -1) : before).split('\n');
      const afterLines = (after.endsWith('\n') ? after.slice(0, -1) : after).split('\n');
      return [`diff --git a/${file} b/${file}`, `--- a/${file}`, `+++ b/${file}`,
        `@@ -1,${beforeLines.length} +1,${afterLines.length} @@`,
        ...beforeLines.map(line => `-${line}`), ...afterLines.map(line => `+${line}`)].join('\n') + '\n';
    };
    const fixturePostManifest = `${familyStagedManifest}# shared vendor fixture\n`;
    const fixturePostLock = `${familyUpdatedLock}# shared vendor fixture\n`;
    const fixturePatchText = fullFixturePatch('sdk/Cargo.lock', familyUpdatedLock, fixturePostLock) +
      fullFixturePatch('sdk/Cargo.toml', familyStagedManifest, fixturePostManifest);
    const fixturePatchFile = path.join(fixture, 'shared-vendor-2611-fixture.patch');
    fs.writeFileSync(fixturePatchFile, fixturePatchText);
    const fixturePatchSpec = {
      patchFile: fixturePatchFile, patchSha256: hash(fixturePatchText),
      pre: { manifest: hash(familyStagedManifest), lock: hash(familyUpdatedLock) },
      post: { manifest: hash(fixturePostManifest), lock: hash(fixturePostLock) },
    };
    const sharedMaterializedGraph = path.join(fixture, 'materialized-2611-shared-vendor');
    const sharedMaterialized = candidate2611MaterializeSharedVendorGraph(familyCandidate, sharedMaterializedGraph,
      familyIdentity, { providerOnlyLock: familyBaselineDigest, family: familyPins },
      sharedSelection, fixturePatchSpec);
    assert.equal(sharedMaterialized.wasmtimeFamily, true);
    assert.equal(sharedMaterialized.graphRoot, sharedMaterializedGraph);
    assert.equal(sharedMaterialized.sdk, path.join(sharedMaterializedGraph, 'sdk'));
    assert.equal(sharedMaterialized.vendor, path.join(sharedMaterializedGraph, 'vendor'));
    assert.equal(sharedMaterialized.providerDir, path.join(sharedMaterializedGraph, 'vendor', provider2611Dir));
    assert.deepEqual(sharedMaterialized.sharedVendorRoots, [...candidate2611SharedVendorPackageRoots]);
    assert.equal(sharedMaterialized.sharedVendorDigest, sharedSelectionDigest);
    assert.equal(fs.readFileSync(path.join(sharedMaterializedGraph, 'sdk/Cargo.toml'), 'utf8'), fixturePostManifest);
    assert.equal(fs.readFileSync(path.join(sharedMaterializedGraph, 'sdk/Cargo.lock'), 'utf8'), fixturePostLock);
    assert.deepEqual(fs.readdirSync(sharedMaterializedGraph).sort(), ['sdk', 'vendor']);
    assert.deepEqual(fs.readdirSync(path.join(sharedMaterializedGraph, 'vendor')).sort(),
      [...candidate2611SharedVendorPackageRoots].sort());
    for (const [name, entries] of sharedSelectionEntries) {
      const root = path.join(sharedMaterializedGraph, 'vendor', name);
      assert.deepEqual(inventory(root), entries, `Shared vendor root copy mismatch: ${name}`);
      assert(!fs.existsSync(path.join(root, 'target')));
      assert(!fs.existsSync(path.join(root, '.git')));
    }
    assert(fs.existsSync(path.join(sharedMaterializedGraph, 'vendor/crypto-bigint/src/target/kept.rs')));
    assert.deepEqual(inventory(familyCandidate), familyBefore, 'Shared materialization mutated pristine source');
    assert.deepEqual(inventory(sharedSelectionSource), sharedSelectionBefore,
      'Shared materialization mutated shared package roots');
    // Exercise the read-only shared-vendor staged graph verifier against the
    // same isolated materialized fixture without invoking Cargo.
    const sharedReadPins = { providerOnlyLock: familyBaselineDigest, family: familyPins };
    const checkSharedRead = () => candidate2611SharedVendorStagedGraphInputs(sharedMaterializedGraph,
      familyCandidate, familyIdentity, true, sharedReadPins, sharedSelection, fixturePatchSpec);
    const sharedReadBefore = {
      graph: inventory(sharedMaterializedGraph), pristine: inventory(familyCandidate),
      selection: candidate2611SharedVendorInventories(sharedSelection),
    };
    const sharedRead = checkSharedRead();
    assert.equal(sharedRead.sdk, path.join(sharedMaterializedGraph, 'sdk'));
    assert.equal(sharedRead.vendor, path.join(sharedMaterializedGraph, 'vendor'));
    assert.deepEqual(sharedRead.sharedEntries, sharedSelectionEntries);
    assert.deepEqual(sharedRead.snapshots.graph, sharedReadBefore.graph);
    assert.deepEqual(sharedMaterialized.snapshots, sharedRead.snapshots,
      'Materialization must return the final seven-root stage, not the provider-only intermediate');
    assert.equal(sharedMaterialized.sharedVendor, sharedRead.sharedVendor);
    assert.equal(sharedMaterialized.stageInventorySha256, hash(JSON.stringify(sharedReadBefore.graph)));
    assert.equal(candidate2611StageLabel(sharedRead),
      ` shared-vendor-roots=7 stage-inventory-sha256=${sharedMaterialized.stageInventorySha256}`);
    assert.throws(() => candidate2611StageLabel(materialized), /Missing verified seven-root stage identity/);
    assert.deepEqual({ graph: inventory(sharedMaterializedGraph), pristine: inventory(familyCandidate),
      selection: candidate2611SharedVendorInventories(sharedSelection) }, sharedReadBefore,
    'Shared vendor read-only check mutated inputs');
    assert.throws(() => candidate2611SharedVendorStagedGraphInputs(sharedMaterializedGraph,
      familyCandidate, familyIdentity, false, sharedReadPins, sharedSelection, fixturePatchSpec),
    /Candidate shared-vendor graph requires --candidate-wasmtime-36-0-24/);
    assert.throws(() => candidate2611SharedVendorStagedGraphInputs(sharedMaterializedGraph,
      familyCandidate, familyIdentity, true, sharedReadPins,
      { ...sharedSelection, digest: hash('wrong-selection') }, fixturePatchSpec),
    /Shared 2611 vendor selection digest drift/);
    const sharedReadManifestFile = path.join(sharedMaterializedGraph, 'sdk/Cargo.toml');
    const sharedReadManifestBytes = fs.readFileSync(sharedReadManifestFile);
    fs.appendFileSync(sharedReadManifestFile, '# drift\n');
    assert.throws(checkSharedRead, /Candidate shared vendor manifest postimage drift/);
    fs.writeFileSync(sharedReadManifestFile, sharedReadManifestBytes);
    const sharedReadLockFile = path.join(sharedMaterializedGraph, 'sdk/Cargo.lock');
    const sharedReadLockBytes = fs.readFileSync(sharedReadLockFile);
    fs.appendFileSync(sharedReadLockFile, '# drift\n');
    assert.throws(checkSharedRead, /Candidate shared vendor lock postimage drift/);
    fs.writeFileSync(sharedReadLockFile, sharedReadLockBytes);
    const sharedReadSdkNote = path.join(sharedMaterializedGraph, 'sdk/README.md');
    const sharedReadSdkNoteBytes = fs.readFileSync(sharedReadSdkNote);
    fs.appendFileSync(sharedReadSdkNote, 'drift\n');
    assert.throws(checkSharedRead,
      /Candidate shared vendor sdk inventory differs from pristine source beyond root Cargo\.toml\/Cargo\.lock postimages/);
    fs.writeFileSync(sharedReadSdkNote, sharedReadSdkNoteBytes);
    const sharedReadVendorSource = path.join(sharedMaterializedGraph, 'vendor/crypto-bigint/src/lib.rs');
    const sharedReadVendorBytes = fs.readFileSync(sharedReadVendorSource);
    fs.appendFileSync(sharedReadVendorSource, '// drift\n');
    assert.throws(checkSharedRead, /Candidate shared vendor package root source drift: crypto-bigint/);
    fs.writeFileSync(sharedReadVendorSource, sharedReadVendorBytes);
    const sharedReadStray = path.join(sharedMaterializedGraph, 'stray');
    fs.writeFileSync(sharedReadStray, 'stray\n');
    assert.throws(checkSharedRead, /Candidate shared vendor graph has stray root paths/);
    fs.unlinkSync(sharedReadStray);
    const sharedReadExtraRoot = path.join(sharedMaterializedGraph, 'vendor', 'extra-root');
    fs.mkdirSync(sharedReadExtraRoot);
    assert.throws(checkSharedRead, /Candidate shared vendor graph must contain exactly seven package roots/);
    fs.rmdirSync(sharedReadExtraRoot);
    assert.throws(() => candidate2611ProviderGraph(JSON.stringify(syntheticProviderMetadata), syntheticTree,
      stagedSdk, path.join(candidateGraph, 'vendor'), true),
    /Candidate local provider root crypto-bigint must be a plain directory/);
    const sharedPostCheck = () => candidate2611GraphPostCheck(sharedRead, sharedRead.snapshots,
      familyIdentity, true, sharedSelection);
    // Pre-existing package-root target/.git in the shared source are excluded
    // from package-source inventories and accepted by the graph post-check.
    assert(fs.lstatSync(path.join(sharedSelectionSource, 'crypto-bigint/target')).isDirectory());
    assert(fs.lstatSync(path.join(sharedSelectionSource, 'crypto-bigint/.git')).isDirectory());
    sharedPostCheck();
    // A selected generator is outside the post-patch sdk/vendor snapshot. The stage and
    // lock stay identical even when its files change during the read-only post-check.
    const cache = path.join(fixture, 'candidate-cargo');
    const makeConsumer = version => {
      const root = path.join(cache, 'registry/src/index.crates.io-1949cf8c6b5b557f', `generator-${version}`);
      fs.mkdirSync(root, { recursive: true });
      fs.writeFileSync(path.join(root, 'Cargo.toml'), `[package]\nname = "generator"\nversion = "${version}"\n`);
      fs.writeFileSync(path.join(root, 'build.rs'), 'fn main() {}\n');
      return { id: `${registry}#generator@${version}`, source: registry, name: 'generator', version,
        manifest: path.join(root, 'Cargo.toml'), features: ['default'] };
    };
    const external = makeConsumer('1.0.0');
    const other = makeConsumer('2.0.0');
    const local = { source: null, manifest: path.join(sharedRead.sdk, 'Cargo.toml') };
    const active = [local, external, other];
    const checkConsumers = (packages = active, post = sharedPostCheck) =>
      candidate2611CheckedConsumers(sharedRead, packages, cache, post);
    const drift = path.join(path.dirname(external.manifest), 'build.rs');
    const changeGenerator = () => fs.appendFileSync(drift, '// changed\n');
    const original = fs.readFileSync(drift);
    const bound = checkConsumers();
    const expectedRows = [external, other].map(pkg => [pkg.id, [
      `index.crates.io-1949cf8c6b5b557f/generator-${pkg.version}`, ['default'],
      hash(JSON.stringify(inventory(path.dirname(pkg.manifest)))),
    ]]);
    assert.equal(bound, hash(JSON.stringify([sharedRead.stageInventorySha256, expectedRows])));
    assert.equal(checkConsumers([...active].reverse()), bound);
    const oneVersion = checkConsumers([local, external]);
    assert.notEqual(oneVersion, bound);
    assert.throws(() => checkConsumers(active, changeGenerator), /External consumer changed/);
    sharedPostCheck(); // The stage alone still verifies despite external drift.
    assert.notEqual(checkConsumers(), bound);
    fs.writeFileSync(drift, original);
    const generated = path.join(path.dirname(other.manifest), 'generator-input.bin');
    fs.writeFileSync(generated, Buffer.from([0, 1, 2]));
    assert.notEqual(checkConsumers(), bound);
    assert.equal(checkConsumers([local, external]), oneVersion, 'Unselected version affected binding');
    fs.unlinkSync(generated);
    assert.equal(checkConsumers(), bound);
    assert.notEqual(checkConsumers([local, external, { ...other, features: [] }]), bound);
    assert.throws(() => checkConsumers([local]), /Missing external consumers/);
    assert.throws(() => checkConsumers([external, external]), /Duplicate external consumer/);
    assert.throws(() => checkConsumers([{ ...external, manifest: other.manifest }]), /package path drift/);
    assert.throws(() => checkConsumers([{ ...external, id: other.id }]), /consumer ID drift/);
    assert.throws(() => checkConsumers([{ ...external, source: null }]), /outside checked stage/);
    assert.throws(() => checkConsumers([{ ...external, manifest: local.manifest }]), /outside Cargo registry/);
    const alias = path.join(cache, 'registry/src/alias');
    fs.symlinkSync('index.crates.io-1949cf8c6b5b557f', alias);
    assert.throws(() => checkConsumers([{ ...external, manifest: path.join(alias, 'generator-1.0.0/Cargo.toml') }]),
      /Noncanonical consumer manifest/);
    assert.throws(() => checkConsumers([{ ...external, source: 'git+file:///other' }]), /consumer registry/);
    // A nested src/target source input remains sealed and must refuse drift.
    const postCheckNested = path.join(sharedSelectionSource, 'crypto-bigint/src/target/kept.rs');
    const postCheckNestedBytes = fs.readFileSync(postCheckNested);
    fs.appendFileSync(postCheckNested, '// post-check drift\n');
    assert.throws(sharedPostCheck, /Shared 2611 vendor selection digest drift/);
    fs.writeFileSync(postCheckNested, postCheckNestedBytes);
    sharedPostCheck();
    // Generated output appearing in the staged graph must be refused.
    const postCheckGeneratedDir = path.join(sharedMaterializedGraph, 'sdk/target');
    fs.mkdirSync(postCheckGeneratedDir, { recursive: true });
    fs.writeFileSync(path.join(postCheckGeneratedDir, 'generated-output'), 'generated\n');
    assert.throws(sharedPostCheck, /Candidate graph inputs changed during graph check/);
    fs.rmSync(postCheckGeneratedDir, { recursive: true, force: true });
    sharedPostCheck();
    assert.deepEqual({ graph: inventory(sharedMaterializedGraph), pristine: inventory(familyCandidate),
      selection: candidate2611SharedVendorInventories(sharedSelection) }, sharedReadBefore,
    'Shared vendor read-only refusal mutated inputs');
    const nestedSource = path.join(sharedSelectionSource, 'crypto-bigint/src/target/kept.rs');
    const nestedBytes = fs.readFileSync(nestedSource);
    fs.appendFileSync(nestedSource, 'drift\n');
    const nestedGraph = path.join(fixture, 'materialized-2611-shared-vendor-nested-drift');
    assert.throws(() => candidate2611MaterializeSharedVendorGraph(familyCandidate, nestedGraph,
      familyIdentity, { providerOnlyLock: familyBaselineDigest, family: familyPins },
      sharedSelection, fixturePatchSpec), /Shared 2611 vendor selection digest drift/);
    assert(!fs.lstatSync(nestedGraph, { throwIfNoEntry: false }));
    fs.writeFileSync(nestedSource, nestedBytes);
    const ignoredTarget = path.join(sharedSelectionSource, 'crypto-bigint/target/ignored-output');
    fs.writeFileSync(ignoredTarget, 'changed ignored package output\n');
    const rootIgnoredGraph = path.join(fixture, 'materialized-2611-shared-vendor-root-output');
    const rootIgnored = candidate2611MaterializeSharedVendorGraph(familyCandidate, rootIgnoredGraph,
      familyIdentity, { providerOnlyLock: familyBaselineDigest, family: familyPins },
      sharedSelection, fixturePatchSpec);
    assert.equal(rootIgnored.sharedVendorDigest, sharedSelectionDigest);
    assert.equal(rootIgnored.stageInventorySha256, sharedRead.stageInventorySha256,
      'Absolute destination and excluded package output must not affect the stage identity');
    assert(!fs.existsSync(path.join(rootIgnoredGraph, 'vendor/crypto-bigint/target')));
    const wrongPostGraph = path.join(fixture, 'materialized-2611-shared-vendor-wrong-post');
    const wrongPostSpec = { ...fixturePatchSpec, post: { ...fixturePatchSpec.post, lock: hash('wrong-post') } };
    assert.throws(() => candidate2611MaterializeSharedVendorGraph(familyCandidate, wrongPostGraph,
      familyIdentity, { providerOnlyLock: familyBaselineDigest, family: familyPins },
      sharedSelection, wrongPostSpec), /Candidate shared vendor lock postcondition drift/);
    assert(!fs.lstatSync(wrongPostGraph, { throwIfNoEntry: false }));
    const wrongPreGraph = path.join(fixture, 'materialized-2611-shared-vendor-wrong-pre');
    const wrongPreSpec = { ...fixturePatchSpec, pre: { ...fixturePatchSpec.pre, manifest: hash('wrong-pre') } };
    assert.throws(() => candidate2611MaterializeSharedVendorGraph(familyCandidate, wrongPreGraph,
      familyIdentity, { providerOnlyLock: familyBaselineDigest, family: familyPins },
      sharedSelection, wrongPreSpec), /Candidate shared vendor manifest precondition drift/);
    assert(!fs.lstatSync(wrongPreGraph, { throwIfNoEntry: false }));
    const strayPatchText = fixturePatchText + [
      'diff --git a/sdk/stray-output b/sdk/stray-output',
      'new file mode 100644',
      '--- /dev/null',
      '+++ b/sdk/stray-output',
      '@@ -0,0 +1 @@',
      '+stale intermediate output',
      '',
    ].join('\n');
    const strayPatchFile = path.join(fixture, 'shared-vendor-2611-stray.patch');
    fs.writeFileSync(strayPatchFile, strayPatchText);
    const straySpec = { ...fixturePatchSpec, patchFile: strayPatchFile, patchSha256: hash(strayPatchText) };
    const strayGraph = path.join(fixture, 'materialized-2611-shared-vendor-stray');
    assert.throws(() => candidate2611MaterializeSharedVendorGraph(familyCandidate, strayGraph,
      familyIdentity, { providerOnlyLock: familyBaselineDigest, family: familyPins },
      sharedSelection, straySpec), /Materialized shared vendor graph contains stray paths or stale output/);
    assert(!fs.lstatSync(strayGraph, { throwIfNoEntry: false }));
    const productionSharedEntries = candidate2611SharedVendorInventories();
    assert.equal(productionSharedEntries.length, 7);
    assert.equal(productionSharedEntries.reduce((count, [, entries]) => count + entries.length, 0), 339);
    assert.equal(hash(JSON.stringify(productionSharedEntries)), candidate2611SharedVendorInventoryDigest);
    const familySourceBlocks = familySourceLock.split('[[package]]');
    const familySourceIndex = familySourceBlocks.findIndex(block => block.includes('name = "cranelift-isle"'));
    assert(familySourceIndex > 0);
    const familySourceMissing = familySourceBlocks.filter((_, index) => index !== familySourceIndex).join('[[package]]');
    const familySourceDuplicate = [...familySourceBlocks, familySourceBlocks[familySourceIndex]].join('[[package]]');
    for (const source of [familySourceMissing, familySourceDuplicate]) {
      assert.throws(() => familyDerive(familyBaselineLock, source),
        /Missing or duplicate candidate family source: cranelift-isle@0\.123\.24/);
      assert.throws(() => familyCheck(familyUpdatedLock, familyUpdatedDigest, source),
        /Missing or duplicate candidate family source: cranelift-isle@0\.123\.24/);
      assert.throws(() => candidate2611RestoreStagedLock(familyUpdatedLock, familyPristineLock,
        familyPristineDigest, true, { ...familyPins, source }),
        /Missing or duplicate candidate family source: cranelift-isle@0\.123\.24/);
    }
    const familySourceExtra = `${familySourceLock}[[package]]\nname = "wasmtime-extra"\nversion = "36.0.24"\nsource = "${registry}"\nchecksum = "extra"\n\n`;
    assert.throws(() => familyDerive(familyBaselineLock, familySourceExtra),
      /Unexpected candidate Wasmtime family source membership/);
    assert.throws(() => familyCheck(familyUpdatedLock, familyUpdatedDigest, familySourceExtra),
      /Unexpected candidate Wasmtime family source membership/);
    assert.throws(() => candidate2611RestoreStagedLock(familyUpdatedLock, familyPristineLock,
      familyPristineDigest, true, { ...familyPins, source: familySourceExtra }),
      /Unexpected candidate Wasmtime family source membership/);
    const familySourceRegistryDrift = familySourceLock.replace(
      `name = "cranelift-isle"\nversion = "0.123.24"\nsource = "${registry}"`,
      'name = "cranelift-isle"\nversion = "0.123.24"\nsource = "registry+https://wrong.invalid"');
    assert.notEqual(familySourceRegistryDrift, familySourceLock);
    assert.throws(() => familyDerive(familyBaselineLock, familySourceRegistryDrift),
      /Changed candidate family source registry: cranelift-isle@0\.123\.24/);
    assert.throws(() => familyCheck(familyUpdatedLock.replace(
      familyFixtureChecksum('wasmtime', 'new'), hash('wrong-family-checksum')), familyUpdatedDigest),
      /Unexpected candidate Wasmtime family lock delta/);
    const familyParentDrift = familyUpdatedLock.replace(' "cranelift-codegen",\n', ' "cranelift-codegen 0.123.24",\n');
    assert.notEqual(familyParentDrift, familyUpdatedLock);
    assert.throws(() => familyCheck(familyParentDrift), /Unexpected candidate Wasmtime family lock delta/);
    const familyUnrelatedDrift = familyUpdatedLock.replace(' "libc",\n', ' "openssl",\n');
    assert.notEqual(familyUnrelatedDrift, familyUpdatedLock);
    assert.throws(() => familyCheck(familyUnrelatedDrift), /Unexpected candidate Wasmtime family lock delta/);
    const familyExtraLock = `${familyUpdatedLock}[[package]]\nname = "wasmtime-extra"\nversion = "36.0.24"\nsource = "${registry}"\nchecksum = "extra"\n\n`;
    assert.throws(() => familyCheck(familyExtraLock), /Unexpected candidate Wasmtime family lock delta/);
    assert.throws(() => familyDerive(`${familyBaselineLock}[[package]]\nname = "wasmtime-extra"\nversion = "36.0.24"\nsource = "${registry}"\nchecksum = "extra"\n\n`),
      /Unexpected candidate Wasmtime family membership/);
    const familySourceDrift = familyBaselineLock.replace(
      `name = "cranelift-isle"\nversion = "0.123.19"\nsource = "${registry}"`,
      'name = "cranelift-isle"\nversion = "0.123.19"\nsource = "registry+https://wrong.invalid"');
    assert.notEqual(familySourceDrift, familyBaselineLock);
    assert.throws(() => familyDerive(familySourceDrift), /Changed candidate family source: cranelift-isle/);
    const familyVersionDrift = familyBaselineLock.replace(
      `name = "cranelift-isle"\nversion = "0.123.19"`,
      `name = "cranelift-isle"\nversion = "0.123.23"`);
    assert.notEqual(familyVersionDrift, familyBaselineLock);
    assert.throws(() => familyDerive(familyVersionDrift), /Missing or duplicate candidate family version: cranelift-isle/);
    const familyChecksumDrift = familyBaselineLock.replace(
      `checksum = "${familyFixtureChecksum('cranelift-isle', 'old')}"\n`, '');
    assert.notEqual(familyChecksumDrift, familyBaselineLock);
    assert.throws(() => familyDerive(familyChecksumDrift), /Missing or duplicate candidate family checksum: cranelift-isle/);
    const familySourceChecksumDrift = familySourceLock.replace(
      familyFixtureChecksum('cranelift-isle', 'new'), 'wrong-cranelift-isle-source-checksum');
    assert.notEqual(familySourceChecksumDrift, familySourceLock);
    assert.throws(() => familyDerive(familyBaselineLock, familySourceChecksumDrift),
      /Unexpected candidate Wasmtime family tuples/);
    fs.writeFileSync(path.join(fixture, 'baseline-metadata.json'), JSON.stringify({ packages: [
      { name: provider, version: '0.6.0', source: registry, id: `${registry}#${provider}@0.6.0`, manifest_path: '/registry/str0m-openssl/Cargo.toml' },
    ] }));
    assert.throws(() => assertRetainedGraph(fixture, { packages: [
      { name: provider, id: id(provider), source: null, manifest_path: chosen[0].manifest },
    ], resolve: { nodes: [] } }, chosen), /Unrelated host graph delta/);
    assert.throws(() => assertProviderGraph(fixture, [...chosen, chosen[0]]), /duplicate selected/);
    assert.throws(() => assertProviderGraph(fixture, chosen.map((pkg, i) => i ? pkg : { ...pkg, source: registry })), /Unpatched registry provider/);
    assert.throws(() => assertProviderGraph(fixture, chosen.map((pkg, i) => i ? pkg : { ...pkg, features: ['dimpl', 'vendored'] })), /not dimpl/);
    const vendor2611 = path.join(fixture, 'vendor-2611');
    const id2611 = name => `fixture-2611#${name}`;
    const manifest2611 = path.join(vendor2611, `${provider}-0.7.0`, 'Cargo.toml');
    const metadata2611 = {
      packages: [{ id: id2611(provider), name: provider, version: '0.7.0', source: null,
        manifest_path: manifest2611, features: { dimpl: [], fips140: [], vendored: ['openssl/vendored'] } }],
      resolve: { nodes: [{ id: id2611(provider), features: ['vendored'], deps: [] }] },
    };
    const graph2611 = features => [
      { id: id2611(provider), name: provider, version: '0.7.0', source: null, manifest: manifest2611, features, parents: [id2611('str0m')] },
      { id: id2611('str0m'), name: 'str0m', version: '0.25.0', features: ['openssl', 'vendored'], parents: [] },
    ];
    const chosen2611 = graph2611(['vendored']);
    assertProviderGraph2611(vendor2611, chosen2611, metadata2611);
    assertProviderGraph2611(vendor2611, graph2611(['default', 'vendored']), metadata2611);
    assert.throws(() => assertProviderGraph2611(vendor2611, [...chosen2611, chosen2611[0]], metadata2611), /duplicate selected/);
    assert.throws(() => assertProviderGraph2611(vendor2611,
      chosen2611.map((pkg, i) => i ? pkg : { ...pkg, version: '0.6.0' }), metadata2611), /Selected provider version drift/);
    assert.throws(() => assertProviderGraph2611(vendor2611,
      chosen2611.map((pkg, i) => i ? pkg : { ...pkg, source: registry }), metadata2611), /Unpatched registry provider/);
    assert.throws(() => assertProviderGraph2611(fixture, chosen2611, metadata2611), /Selected provider path drift/);
    assert.throws(() => assertProviderGraph2611(vendor2611,
      chosen2611.map((pkg, i) => i ? pkg : { ...pkg, manifest: path.join(vendor2611, provider, 'Cargo.toml') }),
      metadata2611), /Selected provider path drift/);
    assert.throws(() => assertProviderGraph2611(vendor2611,
      chosen2611.map((pkg, i) => i ? pkg : { ...pkg, manifest: path.join(vendor2611, `${provider}-0.6.0/Cargo.toml`) }),
      metadata2611), /Selected provider path drift/);
    assert.throws(() => assertProviderGraph2611(vendor2611, graph2611(['default']), metadata2611),
      /Provider active features disagree with Cargo metadata/);
    assert.throws(() => assertProviderGraph2611(vendor2611, graph2611(['dimpl', 'vendored']), metadata2611),
      /Provider active features disagree with Cargo metadata/);
    const activeDrift = structuredClone(metadata2611);
    activeDrift.resolve.nodes[0].features = ['dimpl'];
    assert.throws(() => assertProviderGraph2611(vendor2611, chosen2611, activeDrift),
      /Provider metadata must select Ossl vendored, not dimpl/);
    const declaredDefault = structuredClone(metadata2611);
    declaredDefault.packages[0].features.default = [];
    assert.throws(() => assertProviderGraph2611(vendor2611, graph2611(['default', 'vendored']), declaredDefault),
      /Provider active features disagree with Cargo metadata/);
    const defaultActive = structuredClone(declaredDefault);
    defaultActive.resolve.nodes[0].features = ['default', 'vendored'];
    assert.throws(() => assertProviderGraph2611(vendor2611, graph2611(['default', 'vendored']), defaultActive),
      /Provider metadata must select Ossl vendored, not dimpl/);
    const metadataPathDrift = structuredClone(metadata2611);
    metadataPathDrift.packages[0].manifest_path = path.join(vendor2611, 'other/Cargo.toml');
    assert.throws(() => assertProviderGraph2611(vendor2611, chosen2611, metadataPathDrift), /Provider metadata manifest drift/);
    const metadataVersionDrift = structuredClone(metadata2611);
    metadataVersionDrift.packages[0].version = '0.6.0';
    assert.throws(() => assertProviderGraph2611(vendor2611, chosen2611, metadataVersionDrift), /Provider metadata version drift/);
    const metadataSourceDrift = structuredClone(metadata2611);
    metadataSourceDrift.packages[0].source = registry;
    assert.throws(() => assertProviderGraph2611(vendor2611, chosen2611, metadataSourceDrift), /Provider metadata source drift/);
    assert.throws(() => assertProviderGraph2611(vendor2611, chosen2611, { ...metadata2611, packages: [] }),
      /Missing or duplicate provider metadata package/);
    assert.throws(() => assertProviderGraph2611(vendor2611, chosen2611, { ...metadata2611, resolve: { nodes: [] } }),
      /Missing or duplicate provider metadata node/);
    assert.throws(() => assertProviderGraph2611(vendor2611,
      chosen2611.map((pkg, i) => i ? { ...pkg, version: '0.23.1' } : pkg), metadata2611), /Selected str0m version drift/);
    assert.throws(() => assertProviderGraph2611(vendor2611,
      chosen2611.map((pkg, i) => i ? pkg : { ...pkg, parents: [] }), metadata2611), /Provider must be selected by str0m/);
    const treeMeta = { packages: [{ id: 'root', name: 'polkadot-omni-node', version: '1', manifest_path: '/sdk/Cargo.toml' },
      { id: 'a', name: 'a', version: '1', source: 'registry+fixture', manifest_path: '/registry/a/Cargo.toml' },
      { id: 'unused', name: 'unused', version: '1', manifest_path: '/sdk/unused/Cargo.toml' }] };
    const actual = treeClosure(treeMeta, '0polkadot-omni-node v1 (/sdk)|default\n1a v1 (proc-macro) (/registry/a)|x\n1a v1|y (*)\n');
    assert.deepEqual([...actual.reached], ['root', 'a']);
    assert.deepEqual(actual.nodes.get('a').features, ['x', 'y']);
    assert.equal(actual.nodes.get('root').deps[0].pkg, 'a');
  } finally { fs.rmSync(fixture, { recursive: true, force: true }); }
  console.log('Source precondition, exact parent retention/requirements, tree/features, freeze and script/source/graph invalidation self-tests passed');
}

const referenceFile = new URL('./inputs/canonical-linux-reference.json', import.meta.url);
function referenceSource(work, sourceOnly = false) {
  const accepted = read(referenceFile);
  if (sourceOnly) {
    assert.equal(accepted.recipe.sourceVendorInventory, composedIdentity.vendor, 'Source-only recipe identity drift');
    assert.equal(inventory(path.join(work, 'vendor')).length, accepted.recipe.sourceVendorFiles, 'Source-only recipe file count drift');
  }
  assert.equal(digest(path.join(work, 'sdk/Cargo.toml')), accepted.source.manifestSha256, 'Reference manifest drift');
  assert.equal(digest(path.join(work, 'sdk/Cargo.lock')), accepted.source.lockSha256, 'Reference lock drift');
  assert.equal(hash(JSON.stringify(inventory(path.join(work, 'sdk')))), accepted.source.sdkInventory, 'Reference SDK drift');
  assert.equal(hash(JSON.stringify(inventory(path.join(work, 'vendor')))), sourceOnly ? accepted.recipe.sourceVendorInventory : accepted.source.vendorInventory, 'Reference vendor drift');
  const git = spawnSync('git', ['-c', 'protocol.allow=never', '-C', path.join(work, 'sdk'), 'rev-parse', 'HEAD', 'HEAD^{tree}'], { encoding: 'utf8' });
  assert.equal(git.status, 0);
  assert.equal(git.stdout, `${accepted.source.commit}\n${accepted.source.tree}\n`, 'Reference source ancestry drift');
  const refs = spawnSync('git', ['-c', 'protocol.allow=never', '-C', path.join(work, 'sdk'), 'show-ref'], { encoding: 'utf8' });
  assert.equal(refs.status, 0);
  assert.equal(hash(refs.stdout), '9e87b8c31c3e368f29d200f22260a2a16cc22043d2b1d19e08bcaa780e90826e', 'Reference source version refs drift');
  return accepted;
}
function referenceBuildProof(work, accepted) {
  regularCanonical(path.join(work, 'prepared.json'));
  assert.equal(digest(path.join(work, 'prepared.json')), accepted.source.preparedSha256, 'Reference prepared proof drift');
  for (const [name, expected] of Object.entries(accepted.buildReceipts)) {
    regularCanonical(path.join(work, 'attempts/0001', name));
    assert.equal(digest(path.join(work, 'attempts/0001', name)), expected, `Reference build proof drift: ${name}`);
  }
  assert.equal(fs.readFileSync(path.join(work, 'attempts/0001/exit-status'), 'utf8'), '0\n');
  const frozen = read(path.join(work, 'prepared.json'));
  assert.deepEqual(frozen.identity, originalComposedIdentity, 'Reference compiler/source/profile proof drift');
  assert.deepEqual(frozen.role, sourceRole, 'Reference role drift');
}
function referenceArtifact(work, binary) {
  const accepted = referenceSource(work);
  assert.equal(Date.now() < Date.parse(accepted.expires), true, 'Reference review expired');
  assert.equal(process.platform, 'linux');
  assert.equal(process.arch, 'x64');
  regularCanonical(binary);
  assert.equal(digest(binary), accepted.subject.sha256, 'Reference ELF drift');
  assert.equal(fs.statSync(binary).size, accepted.subject.sizeBytes);
  referenceBuildProof(work, accepted);
  console.log('Accepted exact local Linux reference artifact/source/build tuple; broader delivery remains unqualified');
}
function ownedDirectory(dir) {
  assert(path.isAbsolute(dir) && fs.realpathSync(dir) === dir, `Canonical owned directory required: ${dir}`);
  const stat = fs.lstatSync(dir);
  assert(stat.isDirectory() && stat.uid === process.getuid() && !(stat.mode & 0o022), `Exclusive owned directory required: ${dir}`);
}
function cliTree(root) {
  ownedDirectory(root);
  const sha = crypto.createHash('sha256');
  const walk = relative => {
    const full = path.join(root, relative), stat = fs.lstatSync(full);
    assert.equal(stat.uid, process.getuid(), 'Unowned CLI input');
    let record;
    if (stat.isSymbolicLink()) {
      assert(fs.realpathSync(full).startsWith(root + path.sep), 'External CLI symlink');
      record = [relative, 'link', fs.readlinkSync(full)];
    } else if (stat.isDirectory()) {
      assert(!(stat.mode & 0o022), 'Writable shared CLI directory');
      record = [relative, 'directory'];
    } else {
      regularCanonical(full);
      record = [relative, 'file', stat.mode & 0o111, digest(full)];
    }
    sha.update(JSON.stringify(record) + '\n');
    if (stat.isDirectory()) for (const name of fs.readdirSync(full).sort()) walk(path.posix.join(relative, name));
  };
  walk('');
  return sha.digest('hex');
}
function referenceBundleFiles(accepted) {
  return {
    'acceptance.json': digest(referenceFile),
    'bin/node': accepted.launch.node,
    'bin/polkadot-omni-node-deos': accepted.subject.sha256,
    'guest.wasm': accepted.launch.guestSha256,
    'chain_spec.json': accepted.launch.specSha256,
    'proofs/prepared.json': accepted.source.preparedSha256,
    ...Object.fromEntries(Object.entries(accepted.buildReceipts).map(([name, sha]) => [`proofs/attempts/0001/${name}`, sha])),
    ...Object.fromEntries(accepted.notices.map(notice => [`bin/notices/${notice.file}`, notice.sha256])),
  };
}
function checkReferenceBundle(root) {
  ownedDirectory(root);
  const accepted = read(referenceFile);
  assert.equal(process.platform, 'linux'); assert.equal(process.arch, 'x64');
  assert(Date.now() < Date.parse(accepted.expires), 'Reference acceptance expired');
  for (const [name, expected] of Object.entries(referenceBundleFiles(accepted))) {
    const file = path.join(root, name);
    regularCanonical(file);
    assert.equal(digest(file), expected, `Reference bundle input drift: ${name}`);
  }
  assert.equal(fs.statSync(path.join(root, 'bin/polkadot-omni-node-deos')).size, accepted.subject.sizeBytes);
  assert.equal(cliTree(path.join(root, 'cli')), accepted.launch.tree, 'Reference bundle CLI tree drift');
  for (const name of ['node', 'polkadot-omni-node-deos']) fs.accessSync(path.join(root, 'bin', name), fs.constants.X_OK);
  referenceBuildProof(path.join(root, 'proofs'), accepted);
  const spec = read(path.join(root, 'chain_spec.json'));
  assert.equal(hash(Buffer.from(spec.genesis.raw.top['0x3a636f6465'].slice(2), 'hex')), accepted.launch.guestSha256, 'Reference bundle CODE drift');
  regularCanonical(path.join(root, 'bundle-provenance.json'));
  const provenance = read(path.join(root, 'bundle-provenance.json'));
  assert.equal(provenance.schema, 1);
  assert.equal(provenance.kind, 'operator-supplied-accepted-reference-inputs');
  assert.equal(provenance.acceptanceSha256, digest(referenceFile));
  assert.deepEqual(provenance.verifiedFiles, referenceBundleFiles(accepted));
  assert.equal(provenance.cliTreeSha256, accepted.launch.tree);
  console.log(`Verified operator-supplied accepted inputs only (not clean-room or a new build): ${root}`);
  return accepted;
}
function newBundleRoot(root) {
  assert(path.isAbsolute(root) && path.normalize(root) === root, 'Plain absolute new bundle path required');
  ownedDirectory(path.dirname(root));
  assert(!fs.lstatSync(root, { throwIfNoEntry: false }), 'Refusing existing bundle/output');
  fs.mkdirSync(root, { mode: 0o700 });
}
function copyBundleFile(source, target) {
  regularCanonical(source);
  fs.mkdirSync(path.dirname(target), { recursive: true, mode: 0o700 });
  fs.copyFileSync(source, target, fs.constants.COPYFILE_EXCL | fs.constants.COPYFILE_FICLONE);
}
function exportReferenceBundle(root) {
  const accepted = read(referenceFile);
  const supplied = {
    build: process.env.DEOS_OMNI_NODE_BUILD_DIR, image: process.env.DEOS_OMNI_NODE_PATH,
    node: process.env.DEOS_REFERENCE_NODE_PATH, cli: process.env.DEOS_REFERENCE_CLI_ROOT,
    guest: process.env.DEOS_REFERENCE_GUEST_PATH, spec: process.env.DEOS_REFERENCE_SPEC_PATH,
  };
  assert(Object.values(supplied).every(value => typeof value === 'string' && path.isAbsolute(value)), 'Every explicit operator bundle input is required');
  // The export consumes the accepted ORIGINAL source/build proofs, not a new
  // reconstruction or a manufactured historical prepared receipt.
  referenceArtifact(supplied.build, supplied.image);
  const sources = {
    'acceptance.json': fileURLToPath(referenceFile), 'bin/node': supplied.node,
    'bin/polkadot-omni-node-deos': supplied.image, 'guest.wasm': supplied.guest, 'chain_spec.json': supplied.spec,
    'proofs/prepared.json': path.join(supplied.build, 'prepared.json'),
    ...Object.fromEntries(Object.keys(accepted.buildReceipts).map(name => [`proofs/attempts/0001/${name}`, path.join(supplied.build, 'attempts/0001', name)])),
    ...Object.fromEntries(accepted.notices.map(notice => [`bin/notices/${notice.file}`, fileURLToPath(new URL('../notices/' + notice.file, import.meta.url))])),
  };
  for (const [name, expected] of Object.entries(referenceBundleFiles(accepted))) {
    regularCanonical(sources[name]);
    assert.equal(digest(sources[name]), expected, `Supplied bundle input drift: ${name}`);
  }
  assert.equal(cliTree(supplied.cli), accepted.launch.tree, 'Supplied CLI tree drift');
  newBundleRoot(root);
  for (const [name, file] of Object.entries(sources)) copyBundleFile(file, path.join(root, name));
  fs.cpSync(supplied.cli, path.join(root, 'cli'), { recursive: true, verbatimSymlinks: true, errorOnExist: true, force: false });
  save(path.join(root, 'bundle-provenance.json'), {
    schema: 1, kind: 'operator-supplied-accepted-reference-inputs', acceptanceSha256: digest(referenceFile),
    sources: supplied, cleanRoom: false, verifiedFiles: referenceBundleFiles(accepted), cliTreeSha256: accepted.launch.tree,
    qualification: 'Explicit supplied accepted image and original receipts; no new build, producer attestation, historical receipt regeneration or future-ELF approval',
  });
  checkReferenceBundle(root);
}
function importReferenceBundle(bundle, root) {
  const accepted = checkReferenceBundle(bundle);
  newBundleRoot(root);
  for (const name of [...Object.keys(referenceBundleFiles(accepted)), 'bundle-provenance.json']) copyBundleFile(path.join(bundle, name), path.join(root, name));
  fs.cpSync(path.join(bundle, 'cli'), path.join(root, 'cli'), { recursive: true, verbatimSymlinks: true, errorOnExist: true, force: false });
  checkReferenceBundle(root);
  save(path.join(root, 'bin/.deos-omni-node.json'), {
    schema_version: 2, sdk_release: accepted.source.tag, selected_sha256: accepted.subject.sha256,
    upstream_omni_sha256: '2066854bdaf9a2cdfb4a331f9684953e4a8000a1aa96bb684e112f50fbc91c4e',
    role: accepted.role, acceptance_sha256: digest(referenceFile),
  });
  copyBundleFile(path.join(root, 'acceptance.json'), path.join(root, 'bin/.deos-omni-node-acceptance.json'));
  fs.symlinkSync('../cli/dist/cli.js', path.join(root, 'bin/zombienet'));
  console.log('Staged exact operational inputs; acquire the pinned SDK bundle separately through 01 before 05. No node/CLI execution or network acceptance.');
}
function referenceBundleSelfTest(bundle, parent) {
  checkReferenceBundle(bundle);
  ownedDirectory(parent);
  const root = fs.mkdtempSync(path.join(parent, 'bundle-boundaries-'));
  const fixture = path.join(root, 'inputs');
  fs.cpSync(bundle, fixture, { recursive: true, verbatimSymlinks: true });
  const results = [];
  const run = (name, expected) => {
    const result = spawnSync(process.execPath, [fileURLToPath(import.meta.url), 'check-reference-bundle', fixture], {
      env: process.env, encoding: 'utf8', timeout: 30_000, maxBuffer: 1024 * 1024,
    });
    fs.writeFileSync(path.join(root, name + '.log'), (result.stdout ?? '') + (result.stderr ?? ''));
    assert(!result.error, `${name}: ${result.error}`);
    assert.equal(result.status, expected, name);
    results.push({ name, status: result.status, targetExecution: false });
  };
  run('positive', 0);
  const files = Object.keys(referenceBundleFiles(read(referenceFile)));
  files.push('cli/package.json');
  for (const [index, name] of files.entries()) {
    const file = path.join(fixture, name), size = fs.statSync(file).size;
    fs.appendFileSync(file, 'mutation'); run(`mutated-${index}`, 1); fs.truncateSync(file, size);
    fs.renameSync(file, file + '.saved'); run(`missing-${index}`, 1); fs.renameSync(file + '.saved', file);
  }
  for (const name of ['proofs/prepared.json', 'bin/node', 'guest.wasm', 'chain_spec.json']) {
    const file = path.join(fixture, name);
    fs.renameSync(file, file + '.saved');
    for (const kind of ['directory', 'symlink', 'fifo']) {
      if (kind === 'directory') fs.mkdirSync(file);
      else if (kind === 'symlink') fs.symlinkSync(file + '.saved', file);
      else assert.equal(spawnSync('mkfifo', [file]).status, 0);
      run(`${path.basename(name)}-${kind}`, 1);
      if (kind === 'directory') fs.rmdirSync(file); else fs.unlinkSync(file);
    }
    fs.renameSync(file + '.saved', file);
  }
  const specFile = path.join(fixture, 'chain_spec.json'), specBytes = fs.readFileSync(specFile);
  const changedCode = JSON.parse(specBytes);
  changedCode.genesis.raw.top['0x3a636f6465'] = '0x00';
  fs.writeFileSync(specFile, JSON.stringify(changedCode));
  run('changed-runtime-code', 1);
  fs.writeFileSync(specFile, specBytes);
  run('restored-positive', 0);
  save(path.join(root, 'results.json'), results);
  console.log(`Exact operator bundle positive/missing/mutated/nonregular checks passed without ELF/CLI execution: ${root}`);
}
function referenceProofSelfTest() {
  const accepted = read(referenceFile);
  const fixture = fs.mkdtempSync(path.join(os.tmpdir(), 'deos-reference-build-proof-'));
  try {
    fs.mkdirSync(path.join(fixture, 'attempts/0001'), { recursive: true });
    const prepared = { identity: originalComposedIdentity, role: sourceRole };
    const file = path.join(fixture, 'prepared.json');
    fs.writeFileSync(file, JSON.stringify(prepared));
    // Synthetic receipts qualify only the verifier boundary, never an ELF.
    accepted.source.preparedSha256 = digest(file);
    for (const name of Object.keys(accepted.buildReceipts)) {
      const receipt = path.join(fixture, 'attempts/0001', name);
      fs.writeFileSync(receipt, name === 'exit-status' ? '0\n' : name === 'frozen-inputs.json' ? JSON.stringify(prepared) : 'fixture');
      accepted.buildReceipts[name] = digest(receipt);
    }
    const check = () => referenceBuildProof(fixture, accepted);
    check();
    for (const changed of [file, ...Object.keys(accepted.buildReceipts).map(name => path.join(fixture, 'attempts/0001', name))]) {
      const bytes = fs.readFileSync(changed);
      fs.appendFileSync(changed, 'mutation'); assert.throws(check);
      fs.unlinkSync(changed); assert.throws(check);
      fs.writeFileSync(changed, bytes);
    }
    for (const key of Object.keys(sourceRole)) {
      fs.writeFileSync(file, JSON.stringify({ ...prepared, role: { ...sourceRole, [key]: 'unsupported' } }));
      accepted.source.preparedSha256 = digest(file);
      assert.throws(check, /role drift/);
    }
    fs.writeFileSync(file, JSON.stringify({ ...prepared, identity: composedIdentity }));
    accepted.source.preparedSha256 = digest(file);
    assert.throws(check, /Reference compiler\/source\/profile proof drift/);
  } finally { fs.rmSync(fixture, { recursive: true, force: true }); }
  console.log('Reference source/build receipt missing/mutation and compiler/profile/target/feature role boundaries passed (synthetic only)');
}

// Node runtimes without import.meta.main would otherwise silently skip direct
// CLI dispatch and exit successfully. Fail closed with a pinned-runtime hint.
if (typeof import.meta.main !== 'boolean') {
  throw new Error('build-corrected-node.mjs requires a Node.js runtime exposing boolean import.meta.main; run it with the pinned Node.js 22.23.5 from .node-version');
}

if (import.meta.main) {
  const [mode, ...args] = process.argv.slice(2);
  if (mode === 'export-reference-bundle') exportReferenceBundle(args[0]);
  else if (mode === 'check-reference-bundle') checkReferenceBundle(args[0]);
  else if (mode === 'reference-bundle-self-test') referenceBundleSelfTest(...args);
  else if (mode === 'import-reference-bundle') importReferenceBundle(...args);
  else if (mode === 'reference-source') referenceSource(args[0], true);
  else if (mode === 'copy-package-source') copyPackageSource(...args);
  else if (mode === 'reference-artifact') referenceArtifact(...args);
  else if (mode === 'patch') patch(...args);
  else if (mode === 'patch-provider') patchProvider(...args);
  else if (mode === 'retain-parents') retainParents(...args);
  else if (mode === 'compose-patches') composePatches(...args);
  else if (mode === 'compose-minimums') composeMinimums(...args);
  else if (mode === 'compose-retain') composeRetain(...args);
  else if (mode === 'compose-report') composeReport(...args);
  else if (mode === 'graph') graph(...args);
  else if (mode === 'source-preflight') sourcePreflight(...args);
  else if (mode === 'candidate-2611-source-check') {
    let optIn = false;
    let sharedVendor = false;
    const operands = [];
    for (const arg of args) {
      if (arg === '--candidate-wasmtime-36-0-24') {
        assert(!optIn, '--candidate-wasmtime-36-0-24 requires one occurrence');
        optIn = true;
      } else if (arg === '--candidate-shared-vendor') {
        assert(!sharedVendor, '--candidate-shared-vendor requires one occurrence');
        sharedVendor = true;
      } else {
        assert(!arg.startsWith('--'), `Unknown candidate-2611-source-check flag: ${arg}`);
        operands.push(arg);
      }
    }
    assert(operands.length === 1 || operands.length === 2,
      'candidate-2611-source-check requires one canonical source directory and optional staged graph root');
    if (operands.length === 1) {
      assert(!optIn, '--candidate-wasmtime-36-0-24 requires --candidate-graph-root');
      assert(!sharedVendor,
        '--candidate-shared-vendor requires --candidate-graph-root and --candidate-wasmtime-36-0-24');
      const identity = candidate2611SourceCheck(operands[0]);
      console.log(`Read-only candidate polkadot-stable2611 source check passed; no receipt, preparation or build: ${operands[0]} commit=${identity.commit} tree=${identity.tree} manifest=${identity.manifest} lock=${identity.lock} node=${identity.nodeVersion}`);
    } else {
      assert(!sharedVendor || optIn,
        '--candidate-shared-vendor requires --candidate-graph-root and --candidate-wasmtime-36-0-24');
      const result = candidate2611GraphCheck(operands[0], operands[1], candidate2611Source, optIn, sharedVendor);
      console.log(`Read-only candidate polkadot-stable2611 staged graph check passed; no receipt, preparation, compilation or build: ${operands[0]} graph=${operands[1]} commit=${result.identity.commit} tree=${result.identity.tree} manifest=${result.identity.manifest} lock=${result.identity.lock} node=${result.identity.nodeVersion} packages=${result.selectedCount} provider=${provider}@0.7.0${optIn ? ' wasmtime-family=36.0.24' : ''}${sharedVendor ? `${candidate2611StageLabel(result)} external-consumers-sha256=${result.consumerSha256}` : ''}`);
    }
  }
  else if (mode === 'materialize-candidate-2611') {
    let optIn = false;
    let sharedVendor = false;
    const operands = [];
    for (const arg of args) {
      if (arg === '--candidate-wasmtime-36-0-24') {
        assert(!optIn, '--candidate-wasmtime-36-0-24 requires one occurrence');
        optIn = true;
      } else if (arg === '--candidate-shared-vendor') {
        assert(!sharedVendor, '--candidate-shared-vendor requires one occurrence');
        sharedVendor = true;
      } else {
        assert(!arg.startsWith('--'), `Unknown materialize-candidate-2611 flag: ${arg}`);
        operands.push(arg);
      }
    }
    assert(operands.length === 2,
      'materialize-candidate-2611 requires one canonical pristine source directory and one new graph destination');
    assert(!sharedVendor || optIn,
      '--candidate-shared-vendor requires --candidate-wasmtime-36-0-24');
    const result = sharedVendor
      ? candidate2611MaterializeSharedVendorGraph(operands[0], operands[1], candidate2611Source)
      : candidate2611MaterializeGraph(operands[0], operands[1], candidate2611Source, optIn);
    console.log(`Materialized candidate polkadot-stable2611${sharedVendor ? ' shared-vendor' : ''} graph; no compilation, receipt, prepared/build admission or acceptance: source=${operands[0]} graph=${result.graphRoot} commit=${result.identity.commit} tree=${result.identity.tree} provider=${provider}@0.7.0${optIn ? ' wasmtime-family=36.0.24' : ''}${sharedVendor ? candidate2611StageLabel(result) : ''}`);
  }
  else if (mode === 'freeze') freeze(...args);
  else if (mode === 'freeze-existing') freezeComposed(...args);
  else if (mode === 'verify') verify(...args);
  else if (mode === 'environment') environment(...args);
  else if (mode === 'self-test') { referenceProofSelfTest(); selfTest(); }
  else throw Error('Internal support mode required');
}
