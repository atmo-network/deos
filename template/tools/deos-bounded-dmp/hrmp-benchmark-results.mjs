// Check the selected bencher output, not fitted slopes across categorical case numbers.
import assert from 'node:assert/strict';
import fs from 'node:fs';

const [file, pallet, cases, mode, paidFile] = process.argv.slice(2);
const expected = cases.split(',');
function checkedRows(input) {
  const rows = JSON.parse(fs.readFileSync(input));
  assert.deepEqual(rows.map(r => r.benchmark).sort(), [...expected].sort());
  for (const row of rows) {
    assert.equal(row.pallet, pallet);
    assert.equal(row.instance, 'Hrmp');
  }
  return new Map(rows.map(r => [r.benchmark, r]));
}
const metricKeys = ['proof_size', 'reads', 'repeat_reads', 'writes', 'repeat_writes'];
function metric(sample, key) {
  const x = sample[key];
  assert(Number.isSafeInteger(x) && x >= 0, key);
  return x;
}
const metrics = sample => metricKeys.map(key => metric(sample, key));
const lookup = checkedRows(file);
const limitSetups = ['limit_empty', 'limit_update', 'limit_append', 'limit_miss'];
function byIndex(samples, start, count) {
  const map = new Map();
  for (const sample of samples) {
    const s = sample.components[0]?.[1];
    assert.deepEqual(sample.components, [['s', s]]);
    assert(!map.has(s), 'duplicate categorical result');
    map.set(s, sample);
  }
  assert.deepEqual([...map.keys()].sort((a, b) => a - b), Array.from({length: count}, (_, i) => start + i));
  return map;
}

const timingCanary = mode === 'deposit-timing-canary';
const depositStarts = new Map([['deposit', 0], ['deposit-limit', 8], ['deposit-width', 40], ['deposit-timing-canary', 40]]);
if (depositStarts.has(mode)) {
  const name = 'controlled_notification_deposit';
  assert.deepEqual(expected, [name]);
  const endpoints = ['open_last_slot', 'open_full', 'accept_last_slot', 'accept_full'];
  const start = depositStarts.get(mode);
  const combined = start !== 0;
  const setups = start === 40
    ? limitSetups.map(name => name.replace(/^limit_/, 'wide_'))
    : combined ? limitSetups : ['original'];
  const count = endpoints.length * setups.length;
  const emit = (label, row, first) => {
    const db = byIndex(row.db_results, first, count);
    const time = byIndex(row.time_results, first, count);
    for (const [j, setup] of setups.entries()) {
      for (const [i, endpoint] of endpoints.entries()) {
        const index = first + j * endpoints.length + i;
        const dbMetrics = metrics(db.get(index));
        const elapsed = metric(time.get(index), 'extrinsic_time');
        const detail = [];
        if (timingCanary) {
          const timeProof = metric(time.get(index), 'proof_size');
          assert(dbMetrics[0] > 0, 'DB proof recording must remain active');
          assert.equal(timeProof, 0, 'timing pass contains recorded proof');
          assert(elapsed > 0, 'nonpositive extrinsic time');
          detail.push(timeProof);
        }
        console.log([label, ...(combined ? [setup] : []), endpoint, ...dbMetrics, elapsed, ...detail].join(','));
      }
    }
  };
  console.log(`deposit,${combined ? 'setup,' : ''}endpoint,proof_bytes,reads,repeat_reads,writes,repeat_writes,uncalibrated_time_ns${timingCanary ? ',timing_proof_bytes' : ''}`);
  emit('zero', lookup.get(name), start);
  emit('paid', checkedRows(paidFile).get(name), start + count);
  process.exit(0);
}
const endpoints = expected.slice(0, 4);
for (const name of endpoints) {
  const row = lookup.get(name);
  for (const samples of [row.db_results, row.time_results]) {
    assert.equal(samples.length, 1);
    assert.deepEqual(samples[0].components, []);
  }
  console.log(`verified ${row.pallet}::${name} (separate DB and time passes; not calibrated)`);
}

if (['whitelist', 'discovery-occupancy', 'discovery-limit'].includes(mode)) {
  const setups = ['original'];
  if (mode !== 'whitelist') setups.push('matched_empty', 'update', 'append');
  if (mode === 'discovery-limit') setups.push(...limitSetups);
  const matrix = lookup.get('controlled_notification_whitelist');
  const count = setups.length * 16;
  byIndex(matrix.time_results, 0, count); // Timing is not an attribution metric.
  const samples = byIndex(matrix.db_results, 0, count);
  const labels = ['neither', 'discovery', 'fallback', 'both'];
  const prefix = setups.length === 1 ? [] : ['setup'];
  console.log([...prefix, 'endpoint', 'removed', 'proof_bytes', 'reads', 'repeat_reads', 'writes', 'repeat_writes'].join(','));
  for (const [i, name] of endpoints.entries()) {
    const base = metrics(lookup.get(name).db_results[0]);
    assert.deepEqual(metrics(samples.get(4 * i)), base, name + ': unchanged whitelist differs from original endpoint');
    for (const [group, setup] of setups.entries()) {
      for (const [mask, label] of labels.entries()) {
        const index = group * 16 + 4 * i + mask;
        console.log([...(prefix.length ? [setup] : []), name, label, ...metrics(samples.get(index))].join(','));
      }
    }
  }
}
