/*
Domain: Actors cost projection validation
Owns: Fail-closed fixtures for independent runtime cost owners and actual Action receipts.
Excludes: Metadata generation, chain transport, fee policy, and historical event indexing.
Zone: Client conformance; uses PAPI with an in-memory provider, not a network.
*/
import { deos } from '@polkadot-api/descriptors';
import {
  getDynamicBuilder,
  getLookupFn,
} from '@polkadot-api/metadata-builders';
import {
  Blake2256,
  decAnyMetadata,
  unifyMetadata,
} from '@polkadot-api/substrate-bindings';
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { readFile } from 'node:fs/promises';
import test from 'node:test';
import { createClient } from 'polkadot-api';

import { readActorsTestMetadata } from './actors-test-metadata.mjs';

import { readActorCost } from '../src/lib/adapters/blockchain/actor-cost.ts';
import {
  ACTORS_COST_VECTORS,
  parseActorCostVectors,
} from '../src/lib/automation/cost-vectors.ts';
import {
  ACTORS_COST_RUNTIME_API,
  ACTORS_COST_RUNTIME_API_VERSION,
  projectActorActionFeeReceipt,
  projectActorCostQuote,
} from '../src/lib/automation/cost.ts';

const metadataBytes = new Uint8Array(
  await readFile(new URL('../.papi/metadata/deos.scale', import.meta.url)),
);
const costVectorArtifact = JSON.parse(
  await readFile(
    new URL('../src/lib/automation/actors-cost-vectors.json', import.meta.url),
    'utf8',
  ),
);

const hash = (byte) => new Uint8Array(32).fill(byte);
const weight = (refTime, proofSize) => ({
  ref_time: BigInt(refTime),
  proof_size: BigInt(proofSize),
});

function activeUserQuote() {
  return {
    success: true,
    value: {
      actor_type: { type: 'User', value: undefined },
      creation_fee: 20n,
      prospective_trigger_fee: {
        trigger_family: { type: 'Manual', value: undefined },
        maximum_weight: weight(113_494_000, 9_635),
        fee: 114n,
        production_weight_identity: hash(1),
      },
      prospective_pipeline_fee: {
        pipeline_machine_fee: 1_000n,
        total_fee: 1_000n,
        strategy: { type: 'UpfrontBounded', value: undefined },
        admission_identity: hash(2),
        production_weight_identity: hash(3),
      },
      maximum_next_action_fee: {
        maximum_effect_weight: weight(280_000_000, 13_000),
        maximum_effect_fee: 280n,
        production_weight_identity: hash(4),
      },
      actor_state_hold: {
        exempt: false,
        base_per_component: 10n,
        per_encoded_byte: 1n,
        breakdown: {
          identity: 11n,
          contract_head: 12n,
          contract_body: 0n,
          detector: 13n,
          run: 0n,
          declarative_lifecycle: 0n,
        },
        total: 36n,
      },
    },
  };
}

test('metadata exposes one versioned Actor cost quote with canonical input', () => {
  assert.equal(ACTORS_COST_RUNTIME_API, 'ActorCostApi_actor_cost_quote');
  const metadata = unifyMetadata(decAnyMetadata(metadataBytes));
  const apis = metadata.apis.filter(
    (candidate) => candidate.name === 'ActorCostApi',
  );
  assert.equal(apis.length, 1);
  assert.equal(apis[0].version, ACTORS_COST_RUNTIME_API_VERSION);
  const methods = apis[0].methods.filter(
    (candidate) => candidate.name === 'actor_cost_quote',
  );
  assert.equal(methods.length, 1);
  assert.deepEqual(
    methods[0].inputs.map((input) => input.name),
    ['actor_id'],
  );
});

function holdSchema(bytes) {
  const metadata = unifyMetadata(decAnyMetadata(bytes));
  const api = metadata.apis.find((entry) => entry.name === 'ActorCostApi');
  const method = api.methods.find((entry) => entry.name === 'actor_cost_quote');
  const ok = metadata.lookup[method.output].def.value.find(
    (v) => v.name === 'Ok',
  );
  const field = (id, name) =>
    metadata.lookup[id].def.value.find((f) => f.name === name).type;
  const hold = field(ok.fields[0].type, 'actor_state_hold');
  const breakdown = field(hold, 'breakdown');
  const storage = metadata.pallets
    .find((p) => p.name === 'Actors')
    .storage.items.find((item) => item.name === 'ActorStateHolds');
  assert.equal(storage.type.tag, 'map');
  assert.equal(field(storage.type.value.value, 'breakdown'), breakdown);
  const fields = metadata.lookup[breakdown].def.value;
  for (const component of fields) {
    assert.equal(metadata.lookup[component.type].def.value.tag, 'u128');
  }
  return {
    names: fields.map((f) => f.name),
    codec: getDynamicBuilder(getLookupFn(metadata)).buildDefinition(hold),
  };
}

test('hold storage and quote share a type; a stale decoder can mistake a component for the total', async () => {
  const manifest = JSON.parse(
    await readFile(
      new URL(
        '../src/lib/automation/actors-abi-manifest.json',
        import.meta.url,
      ),
      'utf8',
    ),
  );
  const pinned = holdSchema(metadataBytes);
  const entry = manifest.types.find(
    (node) => node.path.at(-1) === 'ActorStateHoldBreakdown',
  );
  assert.deepEqual(
    pinned.names,
    entry.def.value.map((f) => f.name),
  );
  const selected = holdSchema(await readActorsTestMetadata());
  assert.deepEqual(
    pinned.names,
    Object.keys(activeUserQuote().value.actor_state_hold.breakdown),
  );
  const changed = selected.names.length !== pinned.names.length;
  assert.deepEqual(
    selected.names,
    changed ? [...pinned.names, 'declarative_lifecycle'] : pinned.names,
  );
  // Equal amounts show why the arithmetic check alone cannot certify the codec.
  for (const amount of changed ? [0n, 7n, 36n] : [0n]) {
    const quote = activeUserQuote();
    const hold = quote.value.actor_state_hold;
    if (changed) hold.breakdown.declarative_lifecycle = amount;
    hold.total += amount;
    const encoded = selected.codec.enc(hold);
    const decoded = selected.codec.dec(encoded);
    assert.deepEqual(selected.codec.enc(decoded), encoded);
    assert.deepEqual(decoded, hold);
    quote.value.actor_state_hold = decoded;
    if (changed) {
      assert.throws(
        () => projectActorCostQuote(quote),
        /Unsupported Actor state hold component/,
      );
      const stale = pinned.codec.dec(encoded);
      assert.equal(stale.total, amount);
      assert.equal(encoded.length - pinned.codec.enc(stale).length, 16);
      quote.value.actor_state_hold = stale;
      if (amount === 36n) {
        assert.equal(projectActorCostQuote(quote).stateHold.total, 36n);
        assert.equal(decoded.total, 72n);
      } else {
        assert.throws(() => projectActorCostQuote(quote), /named components/);
      }
    } else {
      assert.equal(projectActorCostQuote(quote).stateHold.total, 36n);
    }
  }
});

const hex = (bytes) => `0x${Buffer.from(bytes).toString('hex')}`;

// One synthetic finalized header; only transport and the metadata cache are fixtures.
function costClient(bytes, output) {
  // Zero parent, compact block zero, two zero roots and an empty digest.
  const header = new Uint8Array(32 + 1 + 32 + 32 + 1);
  const at = hex(Blake2256(header));
  const calls = [];
  const provider = (receive) => ({
    disconnect() {},
    send({ id, method, params }) {
      const reply = (result) => receive({ jsonrpc: '2.0', id, result });
      const event = (result) =>
        receive({
          jsonrpc: '2.0',
          method: 'chainHead_v1_followEvent',
          params: { subscription: 'head', result },
        });
      queueMicrotask(() => {
        switch (method) {
          case 'chainHead_v1_follow':
            reply('head');
            event({ event: 'initialized', finalizedBlockHashes: [at] });
            return event({ event: 'bestBlockChanged', bestBlockHash: at });
          case 'chainHead_v1_header':
            return reply(hex(header));
          case 'chainHead_v1_storage':
            assert.deepEqual(params[2], [
              { key: '0x3a636f6465', type: 'hash' },
            ]);
            reply({ result: 'started', operationId: id, discardedItems: 0 });
            event({
              event: 'operationStorageItems',
              operationId: id,
              items: [{ key: '0x3a636f6465', hash: hex(hash(9)) }],
            });
            return event({ event: 'operationStorageDone', operationId: id });
          case 'chainHead_v1_call':
            calls.push(params);
            reply({ result: 'started', operationId: id });
            return event({
              event: 'operationCallDone',
              operationId: id,
              output,
            });
          case 'chainHead_v1_unfollow':
          case 'chainHead_v1_stopOperation':
            return;
          default:
            assert.fail(`Unexpected request: ${method}`);
        }
      });
    },
  });
  return {
    client: createClient(provider, { getMetadata: async () => bytes }),
    at,
    calls,
  };
}

test(
  'typed Actor cost uses the finalized runtime codec',
  { timeout: 5000 },
  async () => {
    assert.deepEqual(await deos.getMetadata(), metadataBytes);
    const bytes = await readActorsTestMetadata();
    const codec = getDynamicBuilder(
      getLookupFn(unifyMetadata(decAnyMetadata(bytes))),
    ).buildRuntimeCall('ActorCostApi', 'actor_cost_quote').value;
    const quote = activeUserQuote();
    const value = quote.value;
    for (const owner of [
      value.prospective_trigger_fee,
      value.prospective_pipeline_fee,
      value.maximum_next_action_fee,
    ]) {
      owner.production_weight_identity = hex(owner.production_weight_identity);
    }
    value.prospective_pipeline_fee.admission_identity = hex(hash(2));
    const changed = holdSchema(bytes).names.includes('declarative_lifecycle');
    if (changed) {
      value.actor_state_hold.breakdown.declarative_lifecycle = 36n;
      value.actor_state_hold.total = 72n;
    }
    const { client, at, calls } = costClient(bytes, hex(codec.enc(quote)));
    try {
      assert.equal((await client.getFinalizedBlock()).hash, at);
      const api = client.getTypedApi(deos);
      const decoded = await api.apis.ActorCostApi.actor_cost_quote(7n, { at });
      assert.deepEqual(decoded.value.actor_state_hold, value.actor_state_hold);
      assert.deepEqual(calls, [
        ['head', at, ACTORS_COST_RUNTIME_API, '0x0700000000000000'],
      ]);
      const result = await readActorCost(api, at, 7);
      if (changed) {
        // The uniform six-component record is supported now; only unknown components refuse.
        assert.equal(
          result.projection?.stateHold.components.declarativeLifecycle,
          36n,
        );
        assert.equal(result.unavailableReason, null);
      } else {
        assert.deepEqual(
          result.projection,
          projectActorCostQuote(activeUserQuote()),
        );
        assert.equal(result.unavailableReason, null);
      }
    } finally {
      client.destroy();
    }
  },
);

test('typed fee identities require exactly 32 hex bytes', () => {
  const quote = activeUserQuote();
  const pipeline = quote.value.prospective_pipeline_fee;
  pipeline.admission_identity = '0x' + 'AB'.repeat(32);
  assert.equal(
    projectActorCostQuote(quote).prospectivePipelineFee.admissionIdentity,
    '0x' + 'ab'.repeat(32),
  );
  for (const invalid of [
    'ab'.repeat(32),
    '0x' + 'ab'.repeat(31),
    '0x' + 'ab'.repeat(33),
    '0x' + 'zz'.repeat(32),
  ]) {
    pipeline.admission_identity = invalid;
    assert.throws(() => projectActorCostQuote(quote), /32 bytes/);
  }
});

test('cost projection refuses unknown hold components even when totals appear consistent', () => {
  for (const amount of [0n, 7n]) {
    const quote = activeUserQuote();
    quote.value.actor_state_hold.breakdown.unbound_component = amount;
    assert.throws(
      () => projectActorCostQuote(quote),
      /Unsupported Actor state hold component/,
    );
  }
});

test('cost projection keeps every economic owner and provenance separate', () => {
  const quote = projectActorCostQuote(activeUserQuote());
  assert.equal(quote.actorType, 'User');
  assert.equal(quote.creationFee, 20n);
  assert.deepEqual(quote.prospectiveTriggerFee, {
    family: 'Manual',
    maximumWeight: { refTime: 113_494_000n, proofSize: 9_635n },
    fee: 114n,
    productionWeightIdentity: `0x${'01'.repeat(32)}`,
  });
  assert.deepEqual(quote.prospectivePipelineFee, {
    machineFee: 1_000n,
    totalFee: 1_000n,
    strategy: 'UpfrontBounded',
    admissionIdentity: `0x${'02'.repeat(32)}`,
    productionWeightIdentity: `0x${'03'.repeat(32)}`,
  });
  assert.equal(quote.maximumNextActionFee.maximumEffectFee, 280n);
  assert.equal(quote.stateHold.total, 36n);
  assert.equal('activationTotal' in quote, false);
  assert.equal('remainingMachineBudget' in quote, false);
});

test('dormant and System quotes preserve absence and explicit exemption', () => {
  const dormant = activeUserQuote();
  dormant.value.prospective_trigger_fee = undefined;
  dormant.value.prospective_pipeline_fee = undefined;
  dormant.value.maximum_next_action_fee.maximum_effect_weight = weight(0, 0);
  dormant.value.maximum_next_action_fee.maximum_effect_fee = 0n;
  const dormantView = projectActorCostQuote(dormant);
  assert.equal(dormantView.prospectiveTriggerFee, null);
  assert.equal(dormantView.prospectivePipelineFee, null);
  assert.equal(dormantView.maximumNextActionFee.maximumEffectFee, 0n);

  const system = activeUserQuote();
  system.value.actor_type = { type: 'System', value: undefined };
  system.value.creation_fee = 0n;
  system.value.prospective_trigger_fee.fee = 0n;
  system.value.prospective_pipeline_fee.pipeline_machine_fee = 0n;
  system.value.prospective_pipeline_fee.total_fee = 0n;
  system.value.maximum_next_action_fee.maximum_effect_fee = 0n;
  system.value.actor_state_hold.exempt = true;
  for (const component of Object.keys(
    system.value.actor_state_hold.breakdown,
  )) {
    system.value.actor_state_hold.breakdown[component] = 0n;
  }
  system.value.actor_state_hold.total = 0n;
  const systemView = projectActorCostQuote(system);
  assert.equal(systemView.actorType, 'System');
  assert.equal(systemView.stateHold.exempt, true);
  assert.equal(systemView.stateHold.total, 0n);

  const wrongClass = structuredClone(system);
  wrongClass.value.actor_type.type = 'User';
  assert.throws(
    () => projectActorCostQuote(wrongClass),
    /cannot exempt a User/,
  );
  for (const corrupt of [
    (q) => (q.actor_state_hold.exempt = false),
    (q) => (q.creation_fee = 1n),
    (q) => (q.prospective_trigger_fee.fee = 1n),
    (q) => {
      q.prospective_pipeline_fee.pipeline_machine_fee = 1n;
      q.prospective_pipeline_fee.total_fee = 1n;
    },
    (q) => (q.maximum_next_action_fee.maximum_effect_fee = 1n),
  ]) {
    const invalid = structuredClone(system);
    corrupt(invalid.value);
    assert.throws(() => projectActorCostQuote(invalid), /System fee and hold/);
  }
});

test('cost projection rejects unknown variants and inconsistent named totals', () => {
  assert.throws(
    () =>
      projectActorCostQuote({
        success: false,
        value: { type: 'FutureFailure', value: undefined },
      }),
    /Unsupported runtime Actor cost error FutureFailure/,
  );
  const unknownStrategy = activeUserQuote();
  unknownStrategy.value.prospective_pipeline_fee.strategy = {
    type: 'RefundAfterRun',
    value: undefined,
  };
  assert.throws(
    () => projectActorCostQuote(unknownStrategy),
    /Unsupported runtime Pipeline strategy RefundAfterRun/,
  );
  for (const cleanupFee of [0n, 600n]) {
    const retired = activeUserQuote();
    retired.value.prospective_pipeline_fee.cleanup_fee = cleanupFee;
    assert.throws(
      () => projectActorCostQuote(retired),
      /Pipeline quote contains a retired cleanup fee/,
    );
  }
  const badPipeline = activeUserQuote();
  badPipeline.value.prospective_pipeline_fee.total_fee = 1_001n;
  assert.throws(
    () => projectActorCostQuote(badPipeline),
    /Pipeline total must equal the Machine fee/,
  );
  const badHold = activeUserQuote();
  badHold.value.actor_state_hold.total = 51n;
  assert.throws(
    () => projectActorCostQuote(badHold),
    /state hold total must equal its named components/,
  );
});

test('finalized cost transport invokes the typed API once at the requested block', async () => {
  const calls = [];
  const typedApi = {
    apis: {
      ActorCostApi: {
        actor_cost_quote: async (...args) => {
          calls.push(args);
          return activeUserQuote();
        },
      },
    },
  };
  const result = await readActorCost(typedApi, '0x1234', 7);
  assert.deepEqual(calls, [[7n, { at: '0x1234' }]]);
  assert.equal(result.projection?.actorType, 'User');
  assert.equal(result.unavailableReason, null);

  typedApi.apis.ActorCostApi.actor_cost_quote = async () => {
    const quote = activeUserQuote();
    quote.value.actor_state_hold.breakdown.unbound_component = 0n;
    return quote;
  };
  const drift = await readActorCost(typedApi, '0x1234', 7);
  assert.equal(drift.projection, null);
  assert.match(
    drift.unavailableReason,
    /Unsupported Actor state hold component/,
  );

  typedApi.apis.ActorCostApi.actor_cost_quote = async () => {
    throw new Error('unavailable');
  };
  assert.deepEqual(await readActorCost(typedApi, '0x1234', 7), {
    projection: null,
    unavailableReason: 'unavailable',
  });
});

test('ActionFeeCharged projects exact coordinates, actual Weight, and zero fee', () => {
  assert.deepEqual(
    projectActorActionFeeReceipt({
      actor_id: 7n,
      cycle_nonce: 9n,
      step_index: 3,
      actual_effect_weight: weight(0, 0),
      fee: 0n,
    }),
    {
      actorId: 7n,
      cycleNonce: 9n,
      stepIndex: 3,
      actualEffectWeight: { refTime: 0n, proofSize: 0n },
      fee: 0n,
    },
  );
});

test('model-generated cost vectors bind metadata, Weight, geometry, and Trigger families', async () => {
  const metadataSha256 = createHash('sha256')
    .update(metadataBytes)
    .digest('hex');
  const weights = await readFile(
    new URL(
      '../../template/runtime/src/weights/pallet_deos_actors.rs',
      import.meta.url,
    ),
  );
  assert.equal(ACTORS_COST_VECTORS.metadataSha256, metadataSha256);
  assert.equal(
    ACTORS_COST_VECTORS.weightSha256,
    createHash('sha256').update(weights).digest('hex'),
  );
  assert.equal(ACTORS_COST_VECTORS.runtimeApiVersion, 1);
  assert.equal(ACTORS_COST_VECTORS.formatVersion, 2);
  assert.equal(ACTORS_COST_VECTORS.admissionProfile, 'native-model-capacity');
  assert.equal(ACTORS_COST_VECTORS.productionAdmissionQualified, false);
  assert.equal(ACTORS_COST_VECTORS.physicalPricesQualified, false);
  assert.equal(ACTORS_COST_VECTORS.vectors.length, 10);

  const manual = ACTORS_COST_VECTORS.vectors
    .filter(
      (vector) =>
        vector.quote.actorType === 'User' && vector.triggerFamily === 'Manual',
    )
    .sort((left, right) => left.contractStepCount - right.contractStepCount);
  assert.deepEqual(
    manual.map((vector) => vector.contractStepCount),
    [0, 1, 4, 8, 12],
  );
  assert.equal(manual[0].quote.maximumNextActionFee.maximumEffectFee, 0n);
  assert.equal(manual[1].quote.stateHold.components.contractBody, 0n);
  assert.ok(manual[2].quote.stateHold.components.contractBody > 0n);
  assert.deepEqual(
    manual
      .slice(1)
      .map((vector) => vector.quote.maximumNextActionFee.maximumEffectFee),
    Array(4).fill(manual[1].quote.maximumNextActionFee.maximumEffectFee),
    'unreachable tails must not inflate the current Action maximum',
  );
  assert.ok(
    manual[4].quote.prospectivePipelineFee.totalFee >
      manual[1].quote.prospectivePipelineFee.totalFee,
    'complete upfront Pipeline Machine authority grows with admitted geometry',
  );

  const families = new Set(
    ACTORS_COST_VECTORS.vectors
      .filter(
        (vector) =>
          vector.quote.actorType === 'User' && vector.contractStepCount === 1,
      )
      .map((vector) => vector.triggerFamily),
  );
  assert.deepEqual(
    families,
    new Set(['Manual', 'AddressEvent', 'AtTime', 'Cadenced']),
  );
});

test('generated cost vectors preserve explicit System exemption and dormant absence', () => {
  const system = ACTORS_COST_VECTORS.vectors.find(
    (vector) => vector.name === 'system-manual-1',
  ).quote;
  assert.equal(system.creationFee, 0n);
  assert.equal(system.prospectiveTriggerFee.fee, 0n);
  assert.equal(system.prospectivePipelineFee.totalFee, 0n);
  assert.equal(system.maximumNextActionFee.maximumEffectFee, 0n);
  assert.equal(system.stateHold.exempt, true);
  assert.equal(system.stateHold.total, 0n);

  const dormant = ACTORS_COST_VECTORS.vectors.find(
    (vector) => vector.name === 'user-dormant',
  ).quote;
  assert.equal(dormant.prospectiveTriggerFee, null);
  assert.equal(dormant.prospectivePipelineFee, null);
  assert.equal(dormant.maximumNextActionFee.maximumEffectFee, 0n);
  assert.ok(dormant.stateHold.total > 0n);
});

test('generated cost vector parser refuses missing or inflated provenance', () => {
  for (const [field, invalidValues] of [
    [
      'admissionProfile',
      [undefined, null, 'ordinary', 'production', 'combined-benchmark'],
    ],
    ['productionAdmissionQualified', [undefined, null, true, 'false', 0]],
    ['physicalPricesQualified', [undefined, null, true, 'false', 0]],
  ]) {
    for (const value of invalidValues) {
      const invalid = structuredClone(costVectorArtifact);
      if (value === undefined) delete invalid[field];
      else invalid[field] = value;
      assert.throws(
        () => parseActorCostVectors(invalid),
        /model-only provenance/,
      );
    }
  }
});

test('generated cost vector parser fails closed on drift and malformed ownership', () => {
  const unsupported = structuredClone(costVectorArtifact);
  unsupported.formatVersion = 1;
  assert.throws(() => parseActorCostVectors(unsupported), /unsupported/);

  for (const actorType of ['System', 'User']) {
    const invalid = structuredClone(costVectorArtifact);
    const { quote } = invalid.vectors.find(
      (v) => v.quote.actorType === actorType,
    );
    quote.stateHold.exempt = actorType === 'User';
    assert.throws(
      () => parseActorCostVectors(invalid),
      /System fee and hold|cannot exempt a User/,
    );
  }

  const unknownHold = structuredClone(costVectorArtifact);
  unknownHold.vectors[0].quote.stateHold.components.unboundComponent = '0';
  assert.throws(
    () => parseActorCostVectors(unknownHold),
    /unsupported hold component/,
  );

  const malformedTotal = structuredClone(costVectorArtifact);
  malformedTotal.vectors.find(
    (vector) => vector.name === 'user-manual-1',
  ).quote.prospectivePipelineFee.totalFee = '1';
  assert.throws(
    () => parseActorCostVectors(malformedTotal),
    /total is inconsistent/,
  );

  for (const cleanupFee of ['0', '600']) {
    const retired = structuredClone(costVectorArtifact);
    retired.vectors.find(
      (vector) => vector.name === 'user-manual-1',
    ).quote.prospectivePipelineFee.cleanupFee = cleanupFee;
    assert.throws(
      () => parseActorCostVectors(retired),
      /contains a retired cleanup fee/,
    );
  }

  const missingGeometry = structuredClone(costVectorArtifact);
  missingGeometry.vectors = missingGeometry.vectors.filter(
    (vector) => vector.name !== 'user-manual-12',
  );
  assert.throws(
    () => parseActorCostVectors(missingGeometry),
    /0\/1\/4\/8\/12 geometry/,
  );
});
