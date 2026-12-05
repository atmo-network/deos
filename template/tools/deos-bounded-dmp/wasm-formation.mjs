// Diagnostic genesis inputs only. Never substitute code or queue values into exported storage.
import assert from 'node:assert/strict';
import fs from 'node:fs';

const [action, work, wasm] = process.argv.slice(2);
const load = name => JSON.parse(fs.readFileSync(`${work}/${name}.json`));
const guest = '0x' + fs.readFileSync(wasm).toString('hex');
const arms = [['last-slot', 2000, 33], ['full', 2000, 34], ['other-destination', 2001, 34]];
const peers = Array.from({length: 34}, (_, i) => 1000 + i);
const replacement = action === 'prepare-replacement';
const deposit = action === 'prepare-deposit';
const direct = action === 'prepare-direct' || deposit;
const discovery = action === 'prepare-discovery' || replacement || direct;
if (action === 'prepare' || action === 'prepare-body' || discovery) {
  const base = load('origin');
  assert.equal(base.id, 'rococo_local_testnet');
  const g = base.genesis.runtimeGenesis;
  assert.deepEqual(Object.keys(g).sort(), ['code', 'patch']);
  assert.notEqual(g.code, guest);
  g.code = guest;
  const cfg = g.patch.configuration.config;
  assert.equal(cfg.scheduler_params.max_validators_per_core, 1);
  cfg.scheduler_params.max_validators_per_core = 2;
  // Make both inherited limits nonbinding: 32 MiB / 512 KiB = 64; allow all 34 channels.
  cfg.max_downward_message_size = 512 * 1024;
  cfg.hrmp_max_parachain_outbound_channels = 34;
  assert.equal(g.patch.paras, undefined);
  assert.equal(g.patch.hrmp, undefined);
  const ids = [2000, 2001, ...peers];
  if (deposit) {
    // Diagnostic genesis only. These are not new reference network deposit settings.
    assert.equal(cfg.hrmp_sender_deposit, 0);
    assert.equal(cfg.hrmp_recipient_deposit, 0);
    ids.push(2002);
    // SS58 encodings of the SCALE sovereign accounts ("para" + LE id, zero-padded).
    g.patch.balances.balances.push(
      ['5Ec4AhPUwPeyTFyuhGuBbD224mY85LKLMSqSSo33JYWCazU4', 10_000_000_000_000],
      ['5Ec4AhPVLdmLVVqXLXrdyaJAG2rxN4BaYsH5i1NAV8a93XWr', 10_000_000_000_000],
    );
  }
  if (action !== 'prepare') {
    // For discovery, preopen notices generate demand at both ends; use safe V5 at initialization.
    assert.equal(g.patch.xcmPallet, undefined);
    g.patch.xcmPallet = {safeXcmVersion: discovery ? 5 : null, supportedVersion:
      (direct ? ids.filter(id => id !== 2000) : replacement ? [2000, 1033] : discovery ? [] : ids).map(id => [{parents: 0, interior: {X1: [{Parachain: id}]}}, 5])};
  }
  g.patch.paras = {paras: ids.map(id => [id, {
    genesis_head: '0x01', validation_code: '0x01', parachain: false,
  }])};
  const preopens = (sender, n) => peers.slice(0, n).map(peer => [sender, peer, 8, 65536]);
  let cases = arms.map(([name, sender, n]) => [name, preopens(sender, n)]);
  if (action !== 'prepare') {
    cases = [32, 33].map(n => [
      `${discovery ? 'discovery' : 'depth'}-${n}`,
      [...preopens(2000, n), ...preopens(2001, discovery ? 3 : 33)],
    ]);
    if (discovery) cases.push(['scheduled-33', [...preopens(2000, 33), ...preopens(2001, 3)]], ['discovery-empty', []]);
    else cases.unshift(['empty', []]);
  }
  if (replacement || direct) cases = cases.filter(([name]) => name === 'scheduled-33');
  for (const [name, channels] of cases) {
    // The full-queue inclusion control differs from discovery-33 only by para 2000's genesis kind.
    g.patch.paras.paras[0][1].parachain = name === 'scheduled-33';
    g.patch.hrmp = {preopenHrmpChannels: channels};
    fs.writeFileSync(`${work}/${name}.json`, JSON.stringify(base), {flag: 'wx'});
    if (deposit) {
      // The paid arm differs from the non-system zero control only in these two settings.
      cfg.hrmp_sender_deposit = 700_000_000_000;
      cfg.hrmp_recipient_deposit = 900_000_000_000;
      fs.writeFileSync(`${work}/paid.json`, JSON.stringify(base), {flag: 'wx'});
    }
  }
} else if (action === 'verify-deposit') {
  const keys = ['hrmp_sender_deposit', 'hrmp_recipient_deposit'];
  const zeroInput = load('scheduled-33'), paidInput = load('paid');
  const config = spec => spec.genesis.runtimeGenesis.patch.configuration.config;
  keys.forEach((key, i) => {
    assert.equal(config(paidInput)[key], [700_000_000_000, 900_000_000_000][i]);
    assert.equal(config(zeroInput)[key], 0);
    config(paidInput)[key] = 0;
  });
  assert.deepEqual(paidInput, zeroInput);
  const a = load('scheduled-33.raw').genesis.raw, b = load('paid.raw').genesis.raw;
  assert.deepEqual(b.childrenDefault, a.childrenDefault);
  assert.deepEqual(Object.keys(b.top).sort(), Object.keys(a.top).sort());
  assert.equal(a.top['0x3a636f6465'], guest);
  // Configuration::ActiveConfig is the only changed raw storage row.
  const changed = Object.keys(a.top).filter(k => a.top[k] !== b.top[k]);
  assert.deepEqual(changed, ['0x06de3d8a54d27e44a9d5ce189618f22db4b49d95320d9021994c850f25b8e385']);
  console.log('paid and zero non-system genesis differ only in Configuration::ActiveConfig');
} else if (action === 'verify') {
  // SCALE layouts from polkadot-runtime-parachains 30.0.0: one page per message, u64 page index.
  const dmp = '0x63f78c98723ddc9073523ef3beefda0c';
  const page = dmp + '34d894ec6fadffc214525dde845b9027';
  const meta = dmp + '7f844f1b092b14ba86a0f98c46129443';
  const compactId = id => {
    const b = Buffer.alloc(2);
    b.writeUInt16LE(id * 4 + 1);
    return b.toString('hex');
  };
  for (const [name, sender, n] of arms.filter(([name]) => name !== 'full')) {
    const {top, childrenDefault} = load(name + '.raw').genesis.raw;
    assert.deepEqual(childrenDefault, {});
    assert.equal(top['0x3a636f6465'], guest);
    const expected = new Map(), expectedLengths = new Map([[sender, n]]);
    peers.slice(0, n).forEach((peer, i) => {
      // Block 0, compact byte length, version 5, one instruction, then its fields.
      expected.set(sender + '/' + i, '0x0000000014050408' + compactId(peer));
      expected.set(peer + '/0', '0x0000000028050407' + compactId(sender) + '0200040020');
      expectedLengths.set(peer, 1);
    });
    for (const [key, value] of Object.entries(top)) {
      if (key.startsWith(page)) {
        const suffix = Buffer.from(key.slice(page.length), 'hex');
        assert.equal(suffix.length, 36); // Blake2_128Concat(u32), Twox64Concat(u64)
        const slot = suffix.readUInt32LE(16) + '/' + suffix.readBigUInt64LE(28);
        assert.equal(value, expected.get(slot), name + ' page ' + slot);
        expected.delete(slot);
      } else if (key.startsWith(meta)) {
        const suffix = Buffer.from(key.slice(meta.length), 'hex');
        assert.equal(suffix.length, 12);
        const id = suffix.readUInt32LE(8), bounds = Buffer.from(value.slice(2), 'hex');
        assert.equal(bounds.length, 16);
        assert.equal(bounds.readBigUInt64LE(), 0n);
        assert.equal(Number(bounds.readBigUInt64LE(8)), expectedLengths.get(id));
        expectedLengths.delete(id);
      }
    }
    assert.equal(expected.size, 0);
    assert.equal(expectedLengths.size, 0);
    console.log(`${name}: verified :code, ${2*n} ordered notification pages and ${n+1} queue ranges`);
  }
} else {
  throw Error('unknown action');
}
