// Local operator/Podman is the trust root. No network, repository or operator home in a container.
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import crypto from 'node:crypto';
import assert from 'node:assert/strict';
import { execFileSync as exec, spawnSync } from 'node:child_process';
import { read, json, sha, digest, verify, records } from './verify.mjs';
import { tools } from './roles.mjs';
const src = path.dirname(fileURLToPath(import.meta.url)),
  base = fs.realpathSync(process.argv[2]),
  vendor = fs.realpathSync(process.argv[3]),
  tc = fs.realpathSync(process.env.RUST_TOOLCHAIN_DIR),
  node = fs.realpathSync(process.execPath);
const image = '1f1453fb64adc905678ae5cbd13e2c99b48c9513ba7726b3126b4b0090700e2d',
  hostname = 'receipt-fixture';
assert.deepEqual(fs.readdirSync(base), []);
const save = (f, o) => fs.writeFileSync(f, JSON.stringify(o) + '\n', { flag: 'wx' });
function tree(d) {
  const entries = [];
  function walk(p) {
    for (const e of fs.readdirSync(p, { withFileTypes: true }).sort((a, b) => (a.name < b.name ? -1 : 1))) {
      const f = path.join(p, e.name);
      if (e.isDirectory()) walk(f);
      else {
        assert(e.isFile(), f);
        entries.push([path.relative(d, f), fs.statSync(f).mode & 511, sha(read(f))]);
      }
    }
  }
  walk(d);
  return digest(entries);
}
const mounts = [
  [src, '/fixture', false],
  [vendor, '/vendor', false],
  [tc, '/tc', false],
  [node, '/node', false],
];
function basis() {
  const rustc = sha(read(tc + '/bin/rustc')),
    cargo = sha(read(tc + '/bin/cargo')),
    nodeSha = sha(read(node));
  assert.equal(rustc, 'ef6d716e5d1c6c93def277c0afa037c21e7a74f7de3aed4ee0700646c3301b1d');
  assert.equal(cargo, 'b7561ebe947acf816451536f19871ea4810f6be3f82fd252feab6ca7be8396f5');
  assert.equal(nodeSha, '2f822d544601dfff107f57d945b649d15c5bf6302595735a6bd9cdc7ee9669bd');
  assert.equal(
    json(vendor + '/cc-1.2.58/.cargo-checksum.json').package,
    'e1e928d4b69e3077709075a938a05ffbedfa53a84c8f766efbf8220bb1ff60e1',
  );
  return {
    image,
    hostname,
    mounts,
    fixture: tree(src),
    vendor: tree(vendor),
    tools,
    rustc,
    cargo,
    nodeSha,
    profile: 'no-network/readonly/rootless/empty-work/cargo-release',
  };
}
const contract = basis(),
  bid = digest(contract);
save(base + '/basis.json', contract);
function attempt(name, fail) {
  const dir = base + '/' + name,
    work = dir + '/work',
    attempt = crypto.randomUUID();
  fs.mkdirSync(work, { recursive: true });
  assert.deepEqual(fs.readdirSync(work), []);
  assert.equal(digest(basis()), bid);
  const spec = [...mounts, [work, '/work', true]],
    env = ['ATTEMPT=' + attempt, 'FAIL_INDEX=' + (fail ? '1' : '0')];
  const pod = (...args) => exec('podman', args, { encoding: 'utf8' }).trim();
  assert.equal(pod('info', '--format', '{{.Host.Security.Rootless}}'), 'true');
  const cid = pod(
    'create',
    '--pull=never',
    '--hostname',
    hostname,
    '--read-only',
    '--network',
    'none',
    '--cap-drop=ALL',
    '--security-opt',
    'label=disable',
    '--tmpfs',
    '/tmp:rw,nosuid,nodev',
    ...spec.flatMap(([s, d, rw]) => ['-v', s + ':' + d + ':' + (rw ? 'rw' : 'ro')]),
    ...env.flatMap((v) => ['-e', v]),
    image,
    'bash',
    '/fixture/inside.sh',
  );
  try {
    const ins = JSON.parse(pod('inspect', cid))[0];
    assert.equal(ins.Id, cid);
    assert.equal(ins.State.Status, 'created');
    assert.equal(ins.Image, image);
    assert.equal(ins.Config.Hostname, hostname);
    assert.equal(ins.HostConfig.NetworkMode, 'none');
    assert.equal(ins.HostConfig.ReadonlyRootfs, true);
    assert.equal(ins.HostConfig.Privileged, false);
    assert.deepEqual(ins.HostConfig.CapAdd, []);
    assert(ins.Config.CreateCommand.includes('--cap-drop=ALL'));
    assert(ins.BoundingCaps === null || ins.BoundingCaps.length === 0);
    assert.equal(ins.Path, 'bash');
    assert.deepEqual(ins.Args, ['/fixture/inside.sh']);
    for (const e of env) assert(ins.Config.Env.includes(e));
    assert.deepEqual(
      ins.Mounts.map((m) => [m.Type, m.Source, m.Destination, m.RW]).sort(),
      spec.map((m) => ['bind', ...m]).sort(),
    );
    save(dir + '/inspect.json', ins);
    const launch = {
      attempt,
      cid,
      basis: bid,
      mounts: spec,
      inspectSha256: sha(read(dir + '/inspect.json')),
      mode: fail ? 'required-index-failure' : 'positive',
    };
    save(dir + '/launch.json', launch);
    const run = spawnSync('podman', ['start', '-a', cid], { encoding: 'utf8' });
    assert(!run.error && !run.signal);
    const finish = JSON.parse(pod('inspect', cid))[0];
    assert.equal(finish.State.Status, 'exited');
    assert.equal(run.status, finish.State.ExitCode);
    assert.equal(finish.Id, cid);
    assert.equal(digest(basis()), bid);
    save(dir + '/exit.json', { cid, status: run.status });
    const rows = records(work);
    if (fail) {
      assert.notEqual(run.status, 0);
      assert.throws(() => verify(work, launch, rows, run.status), /REQUIRED_EXIT ar [1-9]/);
      const ends = rows
        .map((r) => [JSON.parse(r.start), JSON.parse(r.end)])
        .filter(([s, e]) => s.role === 'ar' && s.argv[0] === 's' && e.status > 0);
      assert.equal(ends.length, 1);
      console.log('REFUSED real ar s exit', ends[0][1].status, 'Cargo/container exit', run.status);
      return;
    }
    const { receipt, manifest } = verify(work, launch, rows, run.status);
    save(dir + '/manifest.json', manifest);
    save(dir + '/receipt.json', receipt);
    assert.equal(json(dir + '/receipt.json').manifestSha256, digest(json(dir + '/manifest.json')));
    assert.equal(launch.inspectSha256, sha(read(dir + '/inspect.json')));
    assert.equal(receipt.exitSha256, digest(json(dir + '/exit.json')));
    assert.deepEqual(
      json(dir + '/receipt.json'),
      verify(work, json(dir + '/launch.json'), records(work), run.status).receipt,
    );
    console.log(
      name,
      JSON.stringify(receipt),
      'receiptFileSha256',
      sha(read(dir + '/receipt.json')),
      JSON.stringify(manifest.roles),
    );
    return { work, launch, rows, receipt };
  } finally {
    pod('rm', cid);
  }
}
const a = attempt('A', false),
  b = attempt('B', false);
assert.notEqual(a.launch.cid, b.launch.cid);
assert.notEqual(a.launch.attempt, b.launch.attempt);
assert.notEqual(a.receipt.manifestSha256, b.receipt.manifestSha256);
assert.deepEqual(
  read(a.work + '/target/x86_64-unknown-linux-gnu/release/sample'),
  read(b.work + '/target/x86_64-unknown-linux-gnu/release/sample'),
);
const idx = (x) =>
  x.rows.findIndex((r) => {
    const s = JSON.parse(r.start);
    return s.role === 'ar' && s.argv[0] === 's';
  });
let i = idx(a),
  j = idx(b);
assert(i >= 0 && j >= 0);
assert.throws(
  () =>
    verify(
      a.work,
      a.launch,
      a.rows.map((r, k) => (k === i ? { ...r, end: null } : r)),
      0,
    ),
  /MISSING_TERMINAL/,
);
console.log('REFUSED missing required terminal alone');
assert.throws(
  () =>
    verify(
      a.work,
      a.launch,
      a.rows.map((r, k) => (k === i ? { ...r, end: b.rows[j].end } : r)),
      0,
    ),
  /FOREIGN_ATTEMPT/,
);
console.log('REFUSED genuine foreign terminal alone');
// Re-run semantic verification before comparison to a previously sealed digest. No rewriting the originals.
assert.throws(
  () =>
    verify(
      a.work,
      a.launch,
      a.rows.filter((_, k) => k !== i),
      0,
    ),
  /MISSING_REQUIRED_AR_INDEX/,
);
console.log('REFUSED missing complete mandatory index invocation');
assert.throws(
  () =>
    verify(
      a.work,
      a.launch,
      a.rows.map((r, k) => (k === i ? b.rows[j] : r)),
      0,
    ),
  /FOREIGN_ATTEMPT/,
);
console.log('REFUSED genuine foreign index invocation, identical ELF');
attempt('failed-index', true);
console.log('PASS fixture-only receipt rules');
