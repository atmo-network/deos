// Only invoked by explicit tool routes in this disposable fixture.
import fs from 'node:fs';
import path from 'node:path';
import { createHash, randomUUID } from 'node:crypto';
import { spawnSync } from 'node:child_process';
import { tools } from './roles.mjs';
const role = process.argv[2],
  args = process.argv.slice(3),
  [bin, pin] = tools[role];
const hash = (b) => createHash('sha256').update(b).digest('hex');
if (hash(fs.readFileSync(bin)) !== pin) throw Error('tool drift: ' + role);
const attempt = process.env.ATTEMPT,
  id = randomUUID(),
  dir = '/work/log/' + id;
fs.mkdirSync(dir);
const argv = [
  ...(['cc', 'link-driver'].includes(role) ? ['-B/work/tools/'] : []),
  ...(role === 'link-driver' ? ['-fuse-ld=lld'] : role === 'ld.lld' ? ['-flavor', 'gnu'] : []),
  ...args,
];
const rsp = argv.flatMap((arg, index) => {
  const f = arg.startsWith('-Wl,@') ? arg.slice(5) : arg.startsWith('@') ? arg.slice(1) : null;
  return f === null ? [] : [{ index, file: f, bytes: fs.readFileSync(f).toString('base64') }];
});
const expanded = argv.flatMap((a, i) => {
  const r = rsp.find((r) => r.index === i);
  return r ? Buffer.from(r.bytes, 'base64').toString().trimEnd().split('\n') : [a];
});
const output = expanded[expanded.lastIndexOf('-o') + 1];
const unit = {
  pkg: process.env.CARGO_PKG_NAME ?? null,
  out: process.env.OUT_DIR ?? null,
  target: process.env.TARGET ?? null,
};
const start = {
  attempt,
  id,
  parent: process.env.FIXTURE_PARENT ?? null,
  role,
  bin,
  pin,
  unit,
  cwd: process.cwd(),
  argv,
  rsp,
  t: process.hrtime.bigint().toString(),
};
const put = (f, v) => fs.writeFileSync(dir + '/' + f, JSON.stringify(v) + '\n', { flag: 'wx' });
put('start', start);
// Dedicated failure-control container: make the real required index operation fail.
if (
  process.env.FAIL_INDEX === '1' &&
  role === 'ar' &&
  args[0] === 's' &&
  args.at(-1).endsWith('/libinputs.a')
)
  fs.renameSync(args.at(-1), args.at(-1) + '.withheld');
const result = spawnSync(bin, argv, { stdio: 'inherit', env: { ...process.env, FIXTURE_PARENT: id } });
const produced =
  expanded.includes('-o') &&
  result.status === 0 &&
  output &&
  fs.existsSync(output) &&
  fs.statSync(output).isFile()
    ? { file: path.resolve(output), sha: hash(fs.readFileSync(output)) }
    : null;
put('end', {
  attempt,
  id,
  startSha: hash(fs.readFileSync(dir + '/start')),
  t: process.hrtime.bigint().toString(),
  status: result.status,
  signal: result.signal,
  error: result.error?.code ?? null,
  produced,
});
if (result.signal) process.kill(process.pid, result.signal);
else process.exitCode = result.status ?? 125;
