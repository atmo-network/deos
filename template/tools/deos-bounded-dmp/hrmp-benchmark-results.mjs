// Check the selected bencher output, not fitted slopes across categorical case numbers.
import assert from 'node:assert/strict';
import fs from 'node:fs';

const [file, pallet, cases, mode] = process.argv.slice(2);
const rows = JSON.parse(fs.readFileSync(file));
const expected = cases.split(',');
assert.deepEqual(rows.map(r => r.benchmark).sort(), [...expected].sort());
const lookup = new Map(rows.map(r => [r.benchmark, r]));
for (const row of rows) {
  assert.equal(row.pallet, pallet);
  assert.equal(row.instance, 'Hrmp');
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

if (mode === 'whitelist' || mode === 'discovery-occupancy') {
  const setups = mode === 'whitelist' ? ['original'] : ['original', 'matched_empty', 'update', 'append'];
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
  const metrics = sample => ['proof_size', 'reads', 'repeat_reads', 'writes', 'repeat_writes'].map(key => {
    const x = sample[key];
    assert(Number.isSafeInteger(x) && x >= 0, key);
    return x;
  });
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
