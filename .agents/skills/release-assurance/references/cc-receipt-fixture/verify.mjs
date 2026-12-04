// Host-side rules for this pinned synthetic subject only. No subject code is executed here.
import fs from 'node:fs';
import path from 'node:path';
import { createHash } from 'node:crypto';
import { execFileSync as exec } from 'node:child_process';
import assert from 'node:assert/strict';
import { tools } from './roles.mjs';
export const sha = (b) => createHash('sha256').update(b).digest('hex'),
  digest = (v) => sha(JSON.stringify(v));
export const read = fs.readFileSync,
  json = (f) => JSON.parse(read(f));
const target = 'x86_64-unknown-linux-gnu',
  pkg = 'path+file:///work/project#receipt-fixture@0.0.0';
const one = (xs, msg) => {
  assert.equal(xs.length, 1, msg);
  return xs[0];
};
export function records(work) {
  return fs
    .readdirSync(work + '/log')
    .sort()
    .map((id) => ({ id, start: read(`${work}/log/${id}/start`), end: read(`${work}/log/${id}/end`) }));
}
export function verify(work, launch, raw, runExit) {
  const inside = (f) => {
    assert(f.startsWith('/work/') && path.normalize(f) === f);
    return work + f.slice(5);
  };
  const seen = new Set(),
    calls = raw.map(({ id, start, end }) => {
      assert(end, 'MISSING_TERMINAL');
      const s = JSON.parse(start),
        e = JSON.parse(end);
      assert(s.attempt === launch.attempt && e.attempt === launch.attempt, 'FOREIGN_ATTEMPT');
      assert(!seen.has(id) && id === s.id && id === e.id, 'invocation mismatch');
      seen.add(id);
      assert.equal(e.startSha, sha(start));
      assert.equal(s.pin, tools[s.role][1]);
      assert.equal(s.bin, tools[s.role][0]);
      assert(BigInt(e.t) >= BigInt(s.t));
      assert.equal(e.signal, null);
      assert.equal(e.error, null);
      assert(Number.isInteger(e.status));
      // Only the two deliberately unsupported probe forms may return nonzero.
      const probe =
        s.role === 'cc' &&
        (s.argv.includes('-?') ||
          (s.argv.includes('-fno-such-fixture-option') && s.argv.at(-1).endsWith('/flag_check.c')));
      if (!probe && e.status !== 0) throw Error('REQUIRED_EXIT ' + s.role + ' ' + e.status);
      if (probe) assert.notEqual(e.status, 0);
      return { ...s, e };
    });
  const take = (role) => calls.filter((s) => s.role === role),
    child = (p, r) => calls.filter((s) => s.parent === p.id && s.role === r);
  for (const c of calls.filter((s) => s.parent)) {
    const p = one(
      calls.filter((s) => s.id === c.parent),
      'parent',
    );
    assert(BigInt(p.t) <= BigInt(c.t) && BigInt(p.e.t) >= BigInt(c.e.t));
  }
  assert.equal(runExit, 0);
  const cargo = read(work + '/cargo.jsonl', 'utf8')
    .trimEnd()
    .split('\n')
    .map((l) => JSON.parse(l));
  assert.deepEqual(
    cargo.filter((m) => m.reason === 'build-finished'),
    [{ reason: 'build-finished', success: true }],
  );
  const artifact = one(
    cargo.filter(
      (m) =>
        m.reason === 'compiler-artifact' &&
        m.package_id === pkg &&
        m.target.name === 'sample' &&
        m.target.kind.join() === 'bin' &&
        m.executable,
    ),
    'unique root executable',
  );
  assert.equal(artifact.profile.opt_level, '3');
  assert(!artifact.profile.test && !artifact.profile.debug_assertions && !artifact.fresh);
  assert.equal(artifact.executable, `/work/target/${target}/release/sample`);
  const subject = read(inside(artifact.executable)),
    elf = sha(subject);
  assert.equal(read(work + '/value', 'utf8'), '14\n');
  const unit = one(
      cargo.filter((m) => m.reason === 'build-script-executed' && m.package_id === pkg),
      'unit',
    ),
    out = unit.out_dir;
  assert.equal(
    read(inside(out + '/unit.txt'), 'utf8'),
    `HOST=${target}\nTARGET=${target}\nOUT_DIR=${out}\nOPT_LEVEL=3\nCARGO_PKG_NAME=receipt-fixture\nCC_x86_64_unknown_linux_gnu=/work/tools/cc\nAR_x86_64_unknown_linux_gnu=/work/tools/ar\n`,
  );
  const cargoRlib = one(
    one(
      cargo.filter(
        (m) => m.reason === 'compiler-artifact' && m.package_id === pkg && m.target.name === 'bridge',
      ),
      'lib artifact',
    ).filenames.filter((f) => f.endsWith('.rlib')),
    'rlib',
  );
  const ld = one(
    take('ld.lld').filter((c) => c.e.produced?.sha === elf),
    'one final link',
  );
  const args = Buffer.from(one(ld.rsp, 'lld response').bytes, 'base64').toString().trimEnd().split('\n');
  const rlib = one(
    args.filter((a) => a.startsWith(path.dirname(cargoRlib) + '/deps/libbridge-') && a.endsWith('.rlib')),
    'linked bridge',
  );
  assert.deepEqual(read(inside(rlib)), read(inside(cargoRlib)));
  const products = ['sample.c', 'bonus.S', 'unused.c'].map((f) =>
    one(
      take('cc').filter((c) => c.argv.at(-1) === f),
      'product ' + f,
    ),
  );
  assert(
    products.some((a, i) =>
      products.slice(i + 1).some((b) => BigInt(a.t) < BigInt(b.e.t) && BigInt(b.t) < BigInt(a.e.t)),
    ),
    'no parallel overlap',
  );
  const obj = products.map((c) => c.e.produced.file),
    members = obj.map((f) => path.basename(f));
  assert.equal(new Set(members).size, 3);
  const archive = path.dirname(obj[0]) + '/libinputs.a',
    ar = take('ar');
  const index = one(
    ar.filter((c) => c.argv[0] === 's' && c.argv[1] === archive),
    'MISSING_REQUIRED_AR_INDEX',
  );
  const batches = ar
    .filter((c) => c.argv[0] === 'cq' && c.argv[1] === archive)
    .sort((a, b) => (BigInt(a.t) < BigInt(b.t) ? -1 : 1));
  assert(batches.length >= 2);
  assert.deepEqual(
    batches.flatMap((c) => c.argv.slice(2)),
    obj,
  );
  assert.equal(ar.length, batches.length + 1);
  for (let i = 0; i < batches.length; i++)
    assert(BigInt(batches[i].e.t) <= BigInt((batches[i + 1] ?? index).t));
  for (const c of [...ar, ...products]) assert.deepEqual(c.unit, { pkg: 'receipt-fixture', out, target });
  assert.deepEqual(
    exec('ar', ['t', inside(archive)], { encoding: 'utf8' })
      .trim()
      .split('\n'),
    members,
  );
  const extract = read(inside(out + '/extracted.tsv'), 'utf8')
      .trimEnd()
      .split('\n')
      .map((s) => s.split('\t')),
    map = read(inside(out + '/link.map'), 'utf8');
  for (const [i, c] of products.entries()) {
    const front = child(c, 'cc1'),
      assembler = one(child(c, 'as'), 'MISSING_REQUIRED_AS');
    assert.equal(front.length, i === 1 ? 1 : 2, 'missing required cc1');
    assert.equal(assembler.e.produced.file, obj[i]);
    const object = read(inside(obj[i]));
    assert.equal(c.e.produced.sha, sha(object));
    assert.equal(assembler.e.produced.sha, sha(object));
    const rsp = one(c.rsp, 'cc response');
    assert.equal(c.argv[rsp.index], '@' + out + '/config.rsp');
    assert.equal(Buffer.from(rsp.bytes, 'base64').toString(), '-DSAMPLE=5\n-USAMPLE\n-DSAMPLE=7\n');
    assert(!fs.existsSync(inside(rsp.file)));
    for (const a of [archive, rlib]) assert.deepEqual(exec('ar', ['p', inside(a), members[i]]), object);
    const member = `${rlib}(${members[i]})`,
      sym = ['receipt_retained', 'receipt_bonus', 'receipt_unextracted'][i];
    assert.equal(extract.filter(([, m, s]) => m === member && s === sym).length, i === 2 ? 0 : 1);
    if (i === 2) {
      assert(!extract.some(([, m]) => m === member));
      assert(!map.includes(member + ':'));
    } else assert(map.includes(member + ':(' + (i === 0 ? '.text.' : '.rodata.') + sym + ')'));
  }
  assert(read(inside(obj[0].replace(/\.o$/, '.i')), 'utf8').includes('return 7;'));
  assert(read(inside(obj[1].replace(/\.o$/, '.s')), 'utf8').includes('.long 7'));
  assert(exec('objdump', ['-h', inside(obj[0])], { encoding: 'utf8' }).includes('.text.receipt_discarded'));
  assert(!map.includes(':(.text.receipt_discarded)'));
  const symbols = exec('nm', ['--defined-only', inside(artifact.executable)], { encoding: 'utf8' });
  assert(
    / T receipt_retained$/m.test(symbols) &&
      / R receipt_bonus$/m.test(symbols) &&
      !symbols.includes('receipt_discarded') &&
      !symbols.includes('receipt_unextracted'),
  );
  const link = one(
      take('collect2').filter((c) => c.id === ld.parent),
      'collect2',
    ),
    driver = one(
      take('link-driver').filter((c) => c.id === link.parent),
      'link driver',
    );
  for (const c of [link, driver]) assert.deepEqual(c.e.produced, ld.e.produced);
  assert.deepEqual(read(inside(ld.e.produced.file)), subject);
  for (const a of [
    rlib,
    ld.e.produced.file,
    '--why-extract=' + out + '/extracted.tsv',
    '-Map=' + out + '/link.map',
  ])
    assert(args.includes(a));
  assert.deepEqual(
    Buffer.from(one(driver.rsp, 'driver response').bytes, 'base64'),
    read(inside(out + '/link.rsp')),
  );
  // A missing entire host-link subtree must not disappear from the role census.
  const linkSubjects = cargo.filter(m => m.reason === 'compiler-artifact' && m.target.kind.includes('custom-build'))
    .map(m => sha(read(inside(one(m.filenames, 'build-script executable'))))).concat(elf);
  assert.deepEqual(take('link-driver').map(c => c.e.produced.sha).sort(), linkSubjects.sort());
  for (const driver of take('link-driver')) {
    const collect = one(child(driver, 'collect2'), 'driver must finish collect2');
    const linker = one(child(collect, 'ld.lld'), 'collect2 must finish LLD');
    assert.deepEqual(linker.e.produced, driver.e.produced);
    assert.deepEqual(collect.e.produced, driver.e.produced);
  }
  const probes = take('cc').filter((c) => !products.includes(c));
  assert(probes.some((c) => c.argv.includes('-?')) && probes.some((c) => c.argv.includes('-E')));
  for (const flag of ['-fPIC', '-fno-such-fixture-option']) {
    const probe = one(probes.filter(c => c.argv.at(-1).endsWith('/flag_check.c') &&
      (flag === '-fPIC' ? !c.argv.includes('-fno-such-fixture-option') : c.argv.includes(flag))), flag);
    assert.equal(probe.e.status === 0, flag === '-fPIC');
  }
  for (const c of probes) {
    if (c.argv.includes('-E')) one(child(c, 'cc1'), 'family probe cc1');
    else if (c.e.status === 0) {
      assert(c.argv.includes('-fPIC') && c.argv.at(-1).endsWith('/flag_check.c'));
      one(child(c, 'cc1'), 'flag probe cc1');
      one(child(c, 'as'), 'flag probe as');
    }
  }
  const roles = Object.fromEntries(Object.keys(tools).map((r) => [r, take(r).length]));
  assert(Object.values(roles).every((n) => n > 0));
  const evidence = [
    artifact.executable,
    ld.e.produced.file,
    cargoRlib,
    rlib,
    archive,
    ...obj,
    obj[0].replace(/\.o$/, '.i'),
    obj[1].replace(/\.o$/, '.s'),
    out + '/extracted.tsv',
    out + '/link.map',
    out + '/unit.txt',
    '/work/cargo.jsonl',
    '/work/value',
    '/work/caps',
  ].map((f) => [f, sha(read(inside(f)))]);
  const manifest = {
    schema: 1,
    attempt: launch.attempt,
    records: raw.map((r) => [r.id, sha(r.start), sha(r.end)]),
    roles,
    evidence,
  };
  return {
    manifest,
    receipt: {
      schema: 1,
      purpose: 'synthetic-cc-receipt-only',
      complete: true,
      attempt: launch.attempt,
      launchSha256: digest(launch),
      exitSha256: digest({cid: launch.cid, status: runExit}),
      basisSha256: launch.basis,
      manifestSha256: digest(manifest),
      elfSha256: elf,
      elfSize: subject.length,
    },
  };
}
