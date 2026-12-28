import fs from 'node:fs';
import assert from 'node:assert/strict';

const [originPath, guestPath, outPath] = process.argv.slice(2);
const spec = JSON.parse(fs.readFileSync(originPath));
const guest = '0x' + fs.readFileSync(guestPath).toString('hex');
assert.equal(spec.id, 'rococo_local_testnet');
const g = spec.genesis.runtimeGenesis;
assert.deepEqual(Object.keys(g).sort(), ['code', 'patch']);
assert.notEqual(g.code, guest);
g.code = guest;
const cfg = g.patch.configuration.config;
cfg.scheduler_params.max_validators_per_core = 2;
cfg.max_head_data_size = 512;
cfg.hrmp_max_parachain_inbound_channels = 4;
cfg.hrmp_max_parachain_outbound_channels = 4;
cfg.hrmp_channel_max_capacity = 8;
cfg.hrmp_channel_max_total_size = 4096;
cfg.hrmp_channel_max_message_size = 4096;
const ids = [1000, 1001, 1002, 1003, 2000];
g.patch.paras = {
  paras: ids.map(id => [id, {
    genesis_head: '0x01',
    validation_code: '0x01',
    parachain: false,
  }]),
};
g.patch.xcmPallet = {
  safeXcmVersion: null,
  supportedVersion: ids.map(id => [
    { parents: 0, interior: { X1: [{ Parachain: id }] } },
    5,
  ]),
};
fs.writeFileSync(outPath, JSON.stringify(spec), { flag: 'wx' });
