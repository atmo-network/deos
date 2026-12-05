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

if (mode === 'deposit') {
  const name = 'controlled_notification_deposit';
  assert.deepEqual(expected, [name]);
  const endpoints = ['open_last_slot', 'open_full', 'accept_last_slot', 'accept_full'];
  const emit = (label, row, start) => {
    const groups = samples => {
      const byIndex = new Map();
      for (const sample of samples) {
        const s = sample.components[0]?.[1];
        assert.deepEqual(sample.components, [['s', s]]);
        assert(!byIndex.has(s), 'duplicate deposit endpoint');
        byIndex.set(s, sample);
      }
      assert.deepEqual([...byIndex.keys()].sort((a, b) => a - b), [start, start + 1, start + 2, start + 3]);
      return byIndex;
    };
    const db = groups(row.db_results);
    const time = groups(row.time_results);
    for (const [i, endpoint] of endpoints.entries()) {
      console.log([label, endpoint, ...metrics(db.get(start + i)), metric(time.get(start + i), 'extrinsic_time')].join(','));
    }
  };
  console.log('deposit,endpoint,proof_bytes,reads,repeat_reads,writes,repeat_writes,uncalibrated_time_ns');
  emit('zero', lookup.get(name), 0);
  emit('paid', checkedRows(paidFile).get(name), 4);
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
  if (mode === 'discovery-limit') setups.push('limit_empty', 'limit_update', 'limit_append', 'limit_miss');
  const matrix = lookup.get('controlled_notification_whitelist');
  const indices = Array.from({length: setups.length * 16}, (_, i) => i);
  const byIndex = samples => {
    const map = new Map();
    for (const sample of samples) {
      const s = sample.components[0]?.[1];
      assert.deepEqual(sample.components, [['s', s]]);
      assert(!map.has(s), 'duplicate categorical result');
      map.set(s, sample);
    }
    assert.deepEqual([...map.keys()].sort((a, b) => a - b), indices);
    return map;
  };
  byIndex(matrix.time_results); // Timing is not an attribution metric.
  const samples = byIndex(matrix.db_results);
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
