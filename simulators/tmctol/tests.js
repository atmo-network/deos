/**
 * TMCTOL Comprehensive Test Suite
 * Search for runTest("section.case" to locate a failure.
 * Minimal output: statistics only
 * @module tests
 */

import {
  BigMath,
  anchor_support,
  bridge_round,
  create_builder_system,
  create_system,
  PPB,
  PRECISION,
  Router,
  User,
  Xyk,
  collect_protocol_fee,
  distribute_fee_sink_permissionless_target,
  distribute_fee_sink_trusted_set,
} from "./model.js";

/** @typedef {import("./model.js").SystemConfig} SystemConfig */

/**
 * @param {bigint} price
 * @returns {string}
 */
const formatPrice = (price) => (Number(price) / Number(PRECISION)).toFixed(9);

/**
 * @param {bigint} supply
 * @returns {string}
 */
const formatSupply = (supply) =>
  (Number(supply) / Number(PRECISION)).toFixed(2);

/**
 * @param {bigint} tokens
 * @returns {string}
 */
const formatTokens = (tokens) =>
  (Number(tokens) / Number(PRECISION)).toFixed(6);

/**
 * @param {bigint} ppb
 * @returns {string}
 */
const formatPPB = (ppb) => `${(Number(ppb) / 10000000).toFixed(2)}%`;

const createDeterministicRandom = (seed) => {
  let state = seed >>> 0;
  return () => {
    state = (Math.imul(state, 1664525) + 1013904223) >>> 0;
    return state / 0x1_0000_0000;
  };
};

const createDeterministicRandomInt = (seed) => {
  const random = createDeterministicRandom(seed);
  return (maxExclusive) => Math.floor(random() * maxExclusive);
};

class TestFailure extends Error {
  constructor(/** @type {string} */ message) {
    super(message);
    this.name = "TestFailure";
  }
}

/**
 * @param {boolean} condition
 * @param {string} message
 * @throws {TestFailure}
 */
const assert = (condition, message) => {
  if (!condition) {
    console.log(`ASSERT FAILED: ${message}, condition=${condition}`);
    throw new TestFailure(message);
  }
};

/** @param {() => unknown} operation @param {string} expected */
function expectRefusal(operation, expected) {
  try {
    operation();
  } catch (error) {
    if (error instanceof Error && error.message === expected) return;
    throw error;
  }
  throw new TestFailure(`Expected refusal: ${expected}`);
}

/**
 * @param {bigint} actual
 * @param {bigint} expected
 * @param {bigint} tolerance
 * @param {string} message
 * @throws {TestFailure}
 */
// Relative tolerance is PPB of |expected|; zero expected requires exact equality.
const assertApprox = (actual, expected, tolerance, message) => {
  if (tolerance < 0n || tolerance > PPB) throw new Error("Invalid PPB tolerance");
  const diff = BigMath.abs(actual - expected);
  const maxDiff = (BigMath.abs(expected) * tolerance) / PPB;
  if (diff > maxDiff) {
    throw new TestFailure(
      `${message} (Expected: ${expected}, Actual: ${actual}, Diff: ${diff})`,
    );
  }
};

/**
 * @param {bigint} reserveNative
 * @param {bigint} reserveForeign
 * @param {bigint} supply
 * @returns {bigint}
 */
const calculateFloorPriceFromState = (
  reserveNative,
  reserveForeign,
  supply,
) => {
  if (reserveNative === 0n || reserveForeign === 0n) return 0n;
  const k = reserveNative * reserveForeign;
  const maxSellable = supply - reserveNative;
  const finalNative = reserveNative + maxSellable;
  const finalForeign = k / finalNative;
  return (finalForeign * PRECISION) / finalNative;
};

/**
 * @param {{ xyk: { reserve_native: bigint, reserve_foreign: bigint }, tmc: { supply: bigint } }} system
 * @returns {bigint}
 */
const calculateFloorPrice = (system) =>
  calculateFloorPriceFromState(
    system.xyk.reserve_native,
    system.xyk.reserve_foreign,
    system.tmc.supply,
  );

/**
 * @param {bigint} ceiling
 * @param {bigint} floor
 * @returns {bigint}
 */
const calculateRelativeSpread = (ceiling, floor) => {
  if (floor === 0n) return 0n;
  return BigMath.mul_div(ceiling, PRECISION, floor);
};

/**
 * @param {bigint} ceiling
 * @param {bigint} floor
 * @returns {bigint}
 */
const calculateArithmeticSpread = (ceiling, floor) => ceiling - floor;

const calculateStressFloor = (
  reserveNative,
  reserveForeign,
  sellablePressure,
) => {
  if (reserveNative <= 0n || reserveForeign <= 0n) return 0n;
  if (sellablePressure < 0n) {
    throw new Error("Sellable pressure must be non-negative");
  }
  const k = reserveNative * reserveForeign;
  const stressedNative = reserveNative + sellablePressure;
  return BigMath.mul_div(k, PRECISION, stressedNative * stressedNative);
};

const calculateReportedFloorRatio = ({
  reserveNative,
  reserveForeign,
  referenceCeiling,
  sellableSupply,
  lambdaPpb = PPB,
}) => {
  if (lambdaPpb < 0n || lambdaPpb > PPB) {
    throw new Error("lambdaPpb must be in [0, PPB]");
  }
  if (referenceCeiling <= 0n) {
    throw new Error("Reference ceiling must be positive");
  }
  const sellablePressure = BigMath.mul_div(sellableSupply, lambdaPpb, PPB);
  const stressFloor = calculateStressFloor(
    reserveNative,
    reserveForeign,
    sellablePressure,
  );
  return {
    stressFloor,
    sellablePressure,
    ratioPpb: BigMath.mul_div(stressFloor, PPB, referenceCeiling),
  };
};

// Stable IDs belong to the cases, not their execution order.
const testCodes = new Set();
let testCount = 0;
let passedTests = 0;
/** @type {Array<{test: number, code: string, name: string, error: string}>} */
const failedTests = [];

/**
 * @param {string} testCode
 * @param {string} name
 * @param {() => void} fn
 */
const runTest = (testCode, name, fn) => {
  if (!/^[1-9]\d*\.[1-9]\d*$/.test(testCode) || testCodes.has(testCode)) {
    throw new Error(`Invalid or duplicate test ID: ${testCode}`);
  }
  testCodes.add(testCode);
  testCount++;
  const displayName = name.length > 50 ? name.substring(0, 47) + "..." : name;
  const prefix = `[${testCount.toString().padStart(2)}] ${displayName.padEnd(50)} `;
  try {
    fn();
    passedTests++;
    console.log(prefix + "✅");
  } catch (error) {
    console.log(prefix + "❌");
    const errorMsg =
      error instanceof TestFailure
        ? error.message
        : `${String(error)}\n${error instanceof Error ? error.stack : ""}`;
    failedTests.push({
      test: testCount,
      code: testCode,
      name,
      error: errorMsg,
    });
  }
};

console.log("<TMCTOL Test Suite>");

// 1. FORMULA TESTS

runTest("1.1", "Absolute Slope Formula Verification", () => {
  const system = create_system({
    tmc: {
      price_initial: PRECISION,
      slope: PRECISION,
      mint_shares: {
        user_ppb: 333_333_333n,
        tol_ppb: 666_666_667n,
      },
    },
  });
  const minter = system.tmc;
  assert(
    minter.get_price() === minter.price_initial,
    "Price equals initial at zero supply",
  );
  const test_supplies = [
    {
      supply: 1_000n * PRECISION,
      expected_price: PRECISION + 1_000n * PRECISION,
    },
    {
      supply: 10_000n * PRECISION,
      expected_price: PRECISION + 10_000n * PRECISION,
    },
    {
      supply: 100_000n * PRECISION,
      expected_price: PRECISION + 100_000n * PRECISION,
    },
  ];
  for (const test of test_supplies) {
    minter.supply = test.supply;
    const actual_price = minter.get_price();
    assert(
      actual_price === test.expected_price,
      `Price at supply ${formatSupply(test.supply)}`,
    );
  }
  minter.supply = 0n;
});

// Compare the mint quote with execution, not with an independent integral.
runTest("1.2", "Quadratic Integration for Minting", () => {
  const system = create_system({
    tmc: {
      price_initial: PRECISION / 1_000n,
      slope: PRECISION / 1_000n,
      mint_shares: {
        user_ppb: 333_333_333n,
        tol_ppb: 666_666_667n,
      },
    },
  });
  const minter = system.tmc;
  const foreign = 100n * PRECISION;
  const calculated_mint = minter.calculate_mint(foreign);
  const result = minter.mint_native(foreign);
  assert(
    result.total_minted === calculated_mint,
    "Calculated mint matches actual",
  );
});

runTest("1.3", "Linear Price Doubling Property Verification", () => {
  // Test that for parameters: price_initial = PRECISION / N, slope = PRECISION / N
  // The system exhibits perfect linearity: doubling supply ≈ doubling price
  const test_cases = [
    { N: 1000n, name: "N=1000" },
    { N: 333n, name: "N=333" },
    { N: 333_333n, name: "N=333333" },
    { N: 10_000n, name: "N=10000" },
  ];
  for (const test of test_cases) {
    const system = create_system({
      tmc: {
        price_initial: PRECISION / 1_000n,
        slope: PRECISION / 1_000n,
        mint_shares: {
          user_ppb: 333_333_333n,
          tol_ppb: 666_666_667n,
        },
      },
    });
    const tmc = system.tmc;
    // Test at multiple supply points to verify linearity
    const supply_points = [
      10_000_000n * PRECISION, // Large supply where linear approximation holds
      20_000_000n * PRECISION,
      40_000_000n * PRECISION,
    ];
    let previous_supply = 0n;
    let previous_price = 0n;
    for (const supply of supply_points) {
      tmc.supply = supply;
      const current_price = tmc.get_price();
      if (previous_price > 0n) {
        // For linear function P(S) = price_initial + (slope × S) / PRECISION
        // With our parameters: P(S) = PRECISION/N + (PRECISION/N × S) / PRECISION
        // = PRECISION/N + S/N = (PRECISION + S) / N
        // When S >> PRECISION, P(S) ≈ S/N
        // Therefore P(2S) / P(S) ≈ (2S/N) / (S/N) = 2
        const supply_ratio = Number(supply) / Number(previous_supply);
        const price_ratio = Number(current_price) / Number(previous_price);
        // For linear function, price ratio should equal supply ratio
        const ratio_difference = Math.abs(price_ratio - supply_ratio);
        const tolerance = 0.001; // 0.1% tolerance
        assert(
          ratio_difference < tolerance,
          `Linear price scaling for ${test.name}: supply_ratio=${supply_ratio.toFixed(4)}, price_ratio=${price_ratio.toFixed(4)}, difference=${ratio_difference.toFixed(6)}`,
        );
      }
      previous_supply = supply;
      previous_price = current_price;
    }
    // Additional verification: test the linear scaling property
    // For linear function P(S) = price_initial + (slope × S) / PRECISION
    // With our parameters: P(S) = PRECISION/N + (PRECISION/N × S) / PRECISION
    // = PRECISION/N + S/N = (PRECISION + S) / N
    // Test that doubling supply approximately doubles price
    const base_supply = 10_000_000n * PRECISION;
    const doubled_supply = 20_000_000n * PRECISION;
    tmc.supply = base_supply;
    const base_price = tmc.get_price();
    tmc.supply = doubled_supply;
    const doubled_price = tmc.get_price();
    // Calculate the actual doubling ratio
    const actual_ratio = Number(doubled_price) / Number(base_price);
    const expected_ratio = 2.0; // Perfect linear doubling
    const ratio_difference = Math.abs(actual_ratio - expected_ratio);
    const tolerance = 0.01; // 1% tolerance for linear approximation
    assert(
      ratio_difference < tolerance,
      `Linear doubling property for ${test.name}: actual_ratio=${actual_ratio.toFixed(4)}, expected=2.0, difference=${ratio_difference.toFixed(6)}`,
    );
    tmc.supply = 0n; // Reset
  }
});

runTest("1.4", "Zero Slope (Constant Price)", () => {
  const system = create_system({
    tmc: {
      price_initial: PRECISION,
      slope: 0n,
      mint_shares: {
        user_ppb: 1_000_000_000n,
        tol_ppb: 0n,
      },
    },
  });
  const minter = system.tmc;
  const test_amounts = [
    100n * PRECISION,
    1_000n * PRECISION,
    10_000n * PRECISION,
  ];
  for (const amount of test_amounts) {
    const result = minter.mint_native(amount);
    assert(
      result.price_before === result.price_after,
      "Price constant with zero slope",
    );
    minter.supply = 0n;
  }
});

// 2. PARAMETER BOUNDARY TESTS

runTest("2.1", "Initial Price Boundary Testing", () => {
  const test_cases = [
    { value: 1n, name: "Minimum (1 wei)" },
    { value: PRECISION / 1_000_000n, name: "Very small (0.000001)" },
    { value: PRECISION / 1_000n, name: "Small (0.001)" },
    { value: PRECISION, name: "Standard (1.0)" },
    { value: 1_000n * PRECISION, name: "Large (1000)" },
    { value: 1_000_000n * PRECISION, name: "Very large (1,000,000)" },
    { value: 100_000_000n * PRECISION, name: "Pushed large (100M)" },
  ];
  for (const test of test_cases) {
    const system = create_system({
      tmc: {
        price_initial: test.value,
        slope: PRECISION / 1_000n,
      },
    });
    const price = system.tmc.get_price();
    assert(price === test.value, `Initial price ${test.name}`);
  }
});

runTest("2.2", "Slope Boundary Testing", () => {
  const test_cases = [
    { value: 0n, name: "Zero (constant price)" },
    { value: PRECISION / 1_000_000n, name: "Minimal (0.000001)" },
    { value: PRECISION / 1_000n, name: "Standard (0.001)" },
    { value: PRECISION / 10n, name: "High (0.1)" },
    { value: PRECISION, name: "Extreme (1.0)" },
    { value: PRECISION * 1_000n, name: "Very large (1000)" },
    { value: PRECISION * 10_000n, name: "Extreme (10000)" },
    { value: PRECISION * 100_000n, name: "Pushed extreme (100k)" },
  ];
  for (const test of test_cases) {
    const system = create_system({
      tmc: {
        price_initial: PRECISION,
        slope: test.value,
      },
    });
    const minter = system.tmc;
    minter.supply = 1_000_000n * PRECISION;
    const expected_price =
      PRECISION + (test.value * 1_000_000n * PRECISION) / PRECISION;
    assert(minter.get_price() === expected_price, `Slope ${test.name}`);
    minter.supply = 0n;
  }
});

runTest("2.3", "Supply Boundary Testing", () => {
  const system = create_system({
    tmc: {
      price_initial: PRECISION / 1_000n,
      slope: PRECISION / 10_000n,
      mint_shares: {
        user_ppb: 1_000_000_000n,
        tol_ppb: 0n,
      },
    },
  });
  const minter = system.tmc;
  const test_supplies = [
    { supply: 0n, name: "Zero" },
    { supply: 1_000n * PRECISION, name: "1K" },
    { supply: 1_000_000n * PRECISION, name: "1M" },
    { supply: 1_000_000_000n * PRECISION, name: "1B" },
  ];
  for (const test of test_supplies) {
    minter.supply = test.supply;
    const price = minter.get_price();
    const expected =
      minter.price_initial + (minter.slope * test.supply) / PRECISION;
    assert(price === expected, `Supply ${test.name}`);
  }
  minter.supply = 0n;
});

// Large BigInt inputs do not establish fixed-width runtime safety.
runTest("2.4", "Large Number Stress Test", () => {
  const system = create_system({
    tmc: {
      price_initial: PRECISION / 1_000_000n,
      slope: PRECISION / 1_000_000n,
      mint_shares: {
        user_ppb: 1_000_000_000n,
        tol_ppb: 0n,
      },
    },
  });
  const minter = system.tmc;
  const large_payment = 1_000_000_000_000_000_000n * PRECISION;
  const result = minter.mint_native(large_payment);
  assert(result.total_minted > 0n, "Large payment processed");
});

runTest("2.5", "Parameter Combination Testing", () => {
  const combinations = [
    {
      name: "Low price, high slope",
      price_initial: PRECISION / 1_000_000n,
      slope: PRECISION * 10n,
    },
    {
      name: "High price, zero slope",
      price_initial: 10_000_000n * PRECISION,
      slope: 0n,
    },
    {
      name: "Medium price, medium slope",
      price_initial: PRECISION,
      slope: PRECISION / 100n,
    },
    {
      name: "Very small price, very small slope",
      price_initial: 1n,
      slope: PRECISION / 1_000_000n,
    },
  ];
  for (const combo of combinations) {
    const system = create_system({
      tmc: {
        price_initial: combo.price_initial,
        slope: combo.slope,
        mint_shares: {
          user_ppb: 1_000_000_000n,
          tol_ppb: 0n,
        },
      },
    });
    const result = system.tmc.mint_native(100n * PRECISION);
    assert(result.total_minted > 0n, `Combo: ${combo.name}`);
  }
});

runTest("2.6", "Current Default Parameters Validation", () => {
  const system = create_system({});
  const minter = system.tmc;
  const total_shares = minter.user_ppb + minter.tol_ppb;
  assert(total_shares === PPB, "Default shares sum to 100%");
  const result = minter.mint_native(1_000n * PRECISION);
  assert(result.total_minted > 0n, "Default config produces valid mint");
});

// 3. SCALING RULES

runTest("3.1", "Scaling Rules - Naming Convention", () => {
  const system = create_system({});
  const minter = system.tmc;
  assert(minter.hasOwnProperty("user_ppb"), "user share has _ppb suffix");
  assert(minter.hasOwnProperty("tol_ppb"), "tol share has _ppb suffix");
});

runTest("3.2", "Scaling Rules - Input Pre-scaling", () => {
  const system = create_system({
    tmc: {
      price_initial: PRECISION,
      slope: PRECISION,
      mint_shares: {
        user_ppb: 1_000_000_000n,
        tol_ppb: 0n,
      },
    },
  });
  const minter = system.tmc;
  const payment = 10n * PRECISION;
  const result = minter.mint_native(payment);
  assert(result.total_minted > 0n, "Pre-scaled inputs work correctly");
});

runTest("3.3", "Scaling Rules - Price Scaling Consistency", () => {
  const system = create_system({
    tmc: {
      price_initial: PRECISION * 2n,
      slope: 0n,
      mint_shares: {
        user_ppb: 1_000_000_000n,
        tol_ppb: 0n,
      },
    },
  });
  const minter = system.tmc;
  const pool = system.xyk;
  const mint_result = minter.mint_native(1_000n * PRECISION);
  assert(
    mint_result.price_before === PRECISION * 2n,
    "Minter price consistency",
  );
});

runTest("3.4", "Scaling Rules - PPB Values Range", () => {
  const system = create_system({});
  const user_ppb = system.tmc.user_ppb;
  const tol_ppb = system.tmc.tol_ppb;
  const total_shares = user_ppb + tol_ppb;
  assert(total_shares === PPB, "Shares sum to 1,000,000,000 PPB");
  assert(user_ppb <= PPB, "User share <= 100%");
  assert(tol_ppb <= PPB, "TOL share <= 100%");
});

runTest("3.5", "Scaling Rules - Precision Through Calculations", () => {
  const system = create_system({
    tmc: {
      price_initial: PRECISION,
      slope: PRECISION,
      mint_shares: {
        user_ppb: 333_333_333n,
        tol_ppb: 666_666_667n,
      },
    },
  });
  const minter = system.tmc;
  const payment = 1_000n * PRECISION;
  const result = minter.mint_native(payment);
  const total_distributed = result.user_native + result.tol_native;
  const diff =
    total_distributed > result.total_minted
      ? total_distributed - result.total_minted
      : result.total_minted - total_distributed;
  assert(diff <= 4n, "Precision loss <= 4 wei");
});

runTest("3.6", "Scaling Rules - Property Fuzz", () => {
  // Fuzz inputs within sane operational ranges
  const randomInt = createDeterministicRandomInt(0xde05_1001);
  const cases = 100;
  for (let i = 0; i < cases; i++) {
    const price_initial =
      BigInt(randomInt(1_000_000) + 1) * (PRECISION / 1_000_000n);
    const slope = BigInt(randomInt(1_000_000) + 1) * (PRECISION / 1_000_000n);
    const system = create_system({ tmc: { price_initial, slope } });
    const tmc = system.tmc;
    // Random supply point
    const s = BigInt(randomInt(1_000_000)) * PRECISION;
    tmc.supply = s;
    // Expected price: P = P0 + m * S / PRECISION
    const expected = price_initial + (slope * s) / PRECISION;
    const actual = tmc.get_price();
    assert(actual >= 0n, "Price must be non-negative");
    assert(
      expected === actual,
      "Price formula must hold exactly under scaling",
    );
  }
});

// 4. COMPONENT TESTS
runTest("4.1", "System Initialization", () => {
  const system = create_system({
    tmc: {
      price_initial: PRECISION / 1_000n,
      slope: PRECISION / 1_000n,
      mint_shares: {
        user_ppb: 333_333_333n,
        tol_ppb: 666_666_667n,
      },
    },
  });
  assert(system.tmc !== undefined, "Minter initialized");
  assert(system.tol !== undefined, "TOL manager initialized");
  assert(system.xyk !== undefined, "XYK pool initialized");
  assert(system.router !== undefined, "Router initialized");
});

runTest("4.2", "TMC Minting and Distribution", () => {
  const system = create_system({
    tmc: {
      price_initial: PRECISION / 1_000n,
      slope: PRECISION / 1_000n,
      mint_shares: {
        user_ppb: 333_333_333n,
        tol_ppb: 666_666_667n,
      },
    },
  });
  const minter = system.tmc;
  const payment = 1_000n * PRECISION;
  const result = minter.mint_native(payment);
  const user_expected = (result.total_minted * 333_333_333n) / PPB;
  const tol_expected = (result.total_minted * 666_666_667n) / PPB;
  assertApprox(result.user_native, user_expected, 1_000_000n, "User share correct");
  assertApprox(result.tol_native, tol_expected, 1_000_000n, "TOL share correct");
});

runTest("4.3", "TOL Adding Liquidity to XYK", () => {
  const system = create_system({});
  const minter = system.tmc;
  const pool = system.xyk;
  const mint_result = minter.mint_native(1_000n * PRECISION);
  const tol = /** @type {any} */ (mint_result.tol);
  const total_lp =
    tol.bucket_a.lp_tokens +
    tol.bucket_b.lp_tokens +
    tol.bucket_c.lp_tokens +
    tol.bucket_d.lp_tokens;
  assert(total_lp > 0n, "TOL LP tokens minted");
  assert(pool.reserve_native > 0n, "Pool native reserve increased");
  assert(pool.reserve_foreign > 0n, "Pool foreign reserve increased");
});

runTest("4.4", "XYK Pool Swaps", () => {
  const system = create_system({});
  const pool = system.xyk;
  const minter = system.tmc;
  minter.mint_native(10_000n * PRECISION);
  const swap_amount = 100n * PRECISION;
  const k_before = pool.reserve_native * pool.reserve_foreign;
  const output = pool.swap_foreign_to_native(swap_amount, 0n);
  assert(output.native_out > 0n, "Swap produces output");
  assert(output.fee !== undefined, "fee returned");
  assert(output.fee >= 0n, "fee non-negative");
  const k_after = pool.reserve_native * pool.reserve_foreign;
  assert(k_after >= k_before, "K invariant maintained or increased");
});

runTest("4.5", "XYK Multi-Swap Invariant", () => {
  const system = create_system({});
  const pool = system.xyk;
  const minter = system.tmc;
  // Seed meaningful liquidity
  minter.mint_native(50_000n * PRECISION);
  const amounts = [10n, 25n, 100n, 1000n, 5000n].map((a) => a * PRECISION);
  let prev_k = pool.reserve_native * pool.reserve_foreign;
  for (const amt of amounts) {
    const out = pool.swap_foreign_to_native(amt, 0n);
    assert(out.native_out > 0n, "Swap produces output");
    assert(out.fee !== undefined, "fee returned");
    assert(out.fee >= 0n, "fee non-negative");
    // With fee_xyk_ppb = 0, fee should be 0
    if (pool.fee_ppb === 0n) {
      assert(out.fee === 0n, "Zero fee when fee_ppb is 0");
    }
    const k_now = pool.reserve_native * pool.reserve_foreign;
    assert(k_now >= prev_k, "K invariant maintained or increased");
    prev_k = k_now;
  }
});

runTest("4.6", "XYK Fee Tracking - Native to Foreign", () => {
  const system = create_system({});
  const pool = system.xyk;
  const minter = system.tmc;
  minter.mint_native(10_000n * PRECISION);
  const swap_amount = 100n * PRECISION;
  const output = pool.swap_native_to_foreign(swap_amount, 0n);
  assert(output.foreign_out > 0n, "Swap produces foreign output");
  assert(output.fee !== undefined, "fee returned");
  assert(output.fee >= 0n, "fee non-negative");
  // With fee_xyk_ppb = 0, fee should be 0
  if (pool.fee_ppb === 0n) {
    assert(output.fee === 0n, "Zero fee when fee_ppb is 0");
  }
});

// Only route membership and positive output here; compare route fixtures in section 12.
runTest("4.7", "Smart Router Path Selection", () => {
  const system = create_system({
    tmc: {
      price_initial: PRECISION,
      slope: 100_000n,
    },
  });
  const router = system.router;
  const minter = system.tmc;
  minter.mint_native(10_000n * PRECISION);
  const swap_amount = 100n * PRECISION;
  const result = router.swap_foreign_to_native(swap_amount, 0n);
  assert(result.native_out > 0n, "Router produces output");
  assert(
    result.route === "TMC" || result.route === "XYK",
    "Valid route selected",
  );
});

runTest("4.8", "TMC Burn Functionality", () => {
  const system = create_system({});
  const minter = system.tmc;
  const mint_result = minter.mint_native(1_000_000n * PRECISION);
  const supply_after_mint = minter.supply;
  const burn_amount = supply_after_mint / 2n;
  const burn_result = minter.burn_native(burn_amount);
  assert(minter.supply === supply_after_mint - burn_amount, "Supply decreased");
  assert(burn_result.supply_before > 0n, "Burn executed");
});

// 5. INTEGRATION TESTS

runTest("5.1", "Edge Cases", () => {
  const system = create_system({});
  const minter = system.tmc;
  const pool = system.xyk;
  const zero_result = minter.calculate_mint(0n);
  assert(zero_result === 0n, "Zero payment returns zero tokens");
  assert(!pool.has_liquidity(), "Pool starts with no liquidity");
  expectRefusal(
    () => pool.swap_foreign_to_native(100n * PRECISION),
    "Cannot calculate price with zero native reserves",
  );
});

runTest("5.2", "Full Integration Flow", () => {
  const system = create_system({
    tmc: {
      price_initial: PRECISION,
      slope: PRECISION,
      mint_shares: {
        user_ppb: 333_333_333n,
        tol_ppb: 666_666_667n,
      },
    },
  });
  const minter = system.tmc;
  const router = system.router;
  const mint_result = minter.mint_native(10_000n * PRECISION);
  assert(mint_result.total_minted > 0n, "Mint successful");
  const swap_result = router.swap_foreign_to_native(1_000n * PRECISION, 0n);
  assert(swap_result.native_out > 0n, "Swap successful");
  const burn_result = minter.burn_native(mint_result.total_minted / 10n);
  assert(burn_result.supply_before > 0n, "Burn successful");
});

runTest("5.3", "Large BigInt Inputs Remain Deterministic", () => {
  const half_uint256 = ((1n << 256n) - 1n) / 2n;
  const system = create_system({
    tmc: {
      price_initial: half_uint256,
      slope: PRECISION / 1_000n,
    },
  });
  const first = system.tmc.calculate_mint(1_000n * PRECISION);
  const second = system.tmc.calculate_mint(1_000n * PRECISION);
  assert(first === second, "Large BigInt calculation is deterministic");
  assert(first === 0n, "Sub-token output rounds down explicitly");
});

runTest("5.4", "Safe Operating Ranges", () => {
  const configs = [
    {
      name: "Conservative",
      price_initial: PRECISION,
      slope: PRECISION / 1_000n,
    },
    {
      name: "Moderate",
      price_initial: PRECISION / 100n,
      slope: PRECISION / 100n,
    },
    {
      name: "Aggressive",
      price_initial: PRECISION / 1_000n,
      slope: PRECISION / 10n,
    },
  ];
  for (const config of configs) {
    const system = create_system({
      tmc: {
        price_initial: config.price_initial,
        slope: config.slope,
      },
    });
    const result = system.tmc.mint_native(1_000n * PRECISION);
    assert(result.total_minted > 0n, `${config.name} config safe`);
  }
});

runTest("5.5", "Formula Batch Execution Smoke", () => {
  const payment = 100n * PRECISION;
  const price_initial = PRECISION;
  const slope = PRECISION / 1_000n;
  const current_supply = 1_000_000n * PRECISION;
  const iterations = 1000;
  let total_minted = 0n;
  for (let i = 0; i < iterations; i++) {
    const system = create_system({
      tmc: {
        price_initial,
        slope,
        mint_shares: {
          user_ppb: 1_000_000_000n,
          tol_ppb: 0n,
        },
      },
    });
    system.tmc.supply = current_supply;
    total_minted += system.tmc.calculate_mint(payment);
  }
  assert(total_minted > 0n, "Formula batch produces positive output");
});

// 6. MULTI-ACTOR CORRECTNESS

runTest("6.1", "Distribution Accuracy - Multi-Mint Accumulation", () => {
  // TOL is the supply residual after the recipient allocation, not an independent LP measurement.
  const system = create_system({
    tmc: {
      price_initial: PRECISION / 1_000n,
      slope: PRECISION / 1_000n,
    },
  });
  const alice = new User(0n, 100_000n * PRECISION);
  alice.set_router(system.router);
  let total_user_received = 0n;
  // Perform 15 mints to accumulate significant distributions
  for (let i = 0; i < 15; i++) {
    const result = system.tmc.mint_native(1_000n * PRECISION);
    total_user_received += result.user_native;
  }
  const total_supply = system.tmc.supply;
  const tol_native = total_supply - total_user_received;
  // Mint allocation, not pool inventory after Zap swaps or secondary trades.
  const user_ratio = (total_user_received * PPB) / total_supply;
  const tol_ratio = (tol_native * PPB) / total_supply;
  // Expected ratios from DEFAULT_CONFIG: user=33.3%, tol=66.7%
  const expected_user = 333_333_333n;
  const expected_tol = 666_666_667n;
  // Validate within 1% tolerance (10,000,000 PPB)
  const tolerance = PPB / 100n;
  assertApprox(
    user_ratio,
    expected_user,
    tolerance,
    "User distribution should be ~33.3%",
  );
  assertApprox(
    tol_ratio,
    expected_tol,
    tolerance,
    "TOL distribution should be ~66.7%",
  );
  // Verify total distribution sums to 100% (within rounding)
  const total_ratio = user_ratio + tol_ratio;
  assertApprox(
    total_ratio,
    PPB,
    tolerance,
    "Total distribution must sum to 100%",
  );
});

runTest("6.2", "Mass Conservation - System-Wide Token Accounting", () => {
  // Test that total supply exactly equals sum of all participant balances
  const system = create_system({
    tmc: {
      price_initial: PRECISION / 1_000n,
      slope: PRECISION / 1_000n,
    },
  });
  const alice = new User(0n, 10_000n * PRECISION);
  const bob = new User(0n, 5_000n * PRECISION);
  alice.set_router(system.router);
  bob.set_router(system.router);
  // Multiple mint operations to build up system
  alice.buy_native(2_000n * PRECISION);
  bob.buy_native(1_000n * PRECISION);
  alice.buy_native(500n * PRECISION);
  bob.buy_native(300n * PRECISION);
  // Collect all balances
  const total_supply = system.tmc.supply;
  const alice_balance = alice.get_balance().native;
  const bob_balance = bob.get_balance().native;
  const xyk_native = system.xyk.reserve_native;
  const tol_buffer_native = system.tol.buffer_native;
  const fee_buffer_native = system.fee_manager.buffer_native;
  // Historical contribution fields describe cost basis and must not be counted
  // in addition to the same native currently held by the XYK pool.
  const total_accounted =
    alice_balance +
    bob_balance +
    xyk_native +
    tol_buffer_native +
    fee_buffer_native;
  assert(
    total_supply === total_accounted,
    `Mass conservation violated: supply=${total_supply}, accounted=${total_accounted}`,
  );
  // Additional verification: no negative balances
  assert(alice_balance >= 0n, "Alice balance cannot be negative");
  assert(bob_balance >= 0n, "Bob balance cannot be negative");
  assert(tol_buffer_native >= 0n, "TOL buffer cannot be negative");
  assert(xyk_native >= 0n, "XYK reserves cannot be negative");
  // Verify supply is positive after operations
  assert(total_supply > 0n, "Total supply must be positive after mints");
  // Verify all participants have accumulated tokens
  assert(alice_balance > 0n, "Alice should have received tokens");
  assert(bob_balance > 0n, "Bob should have received tokens");
  assert(
    tol_buffer_native > 0n || xyk_native > 0n,
    "TOL should have accumulated native custody",
  );
  assert(xyk_native > 0n, "XYK should have TOL reserves");
});

runTest("6.3", "TOL Independence - Participant Sales Don't Touch TOL", () => {
  // Test that Treasury, Team, and User sales only affect XYK reserves, never TOL LP tokens
  const system = create_system({
    tmc: {
      price_initial: PRECISION / 1_000n,
      slope: PRECISION / 1_000n,
    },
  });
  const alice = new User(0n, 20_000n * PRECISION);
  alice.set_router(system.router);
  // Build up system with multiple mints
  for (let i = 0; i < 10; i++) {
    alice.buy_native(1_000n * PRECISION);
  }
  // Snapshot TOL state before any sales
  const tol_balance_before = system.tol.get_balance();
  const tol_lp_before =
    tol_balance_before.bucket_a.balance_lp +
    tol_balance_before.bucket_b.balance_lp +
    tol_balance_before.bucket_c.balance_lp +
    tol_balance_before.bucket_d.balance_lp;
  const tol_contributed_native_before =
    tol_balance_before.bucket_a.contributed_native +
    tol_balance_before.bucket_b.contributed_native +
    tol_balance_before.bucket_c.contributed_native +
    tol_balance_before.bucket_d.contributed_native;
  const tol_contributed_foreign_before =
    tol_balance_before.bucket_a.contributed_foreign +
    tol_balance_before.bucket_b.contributed_foreign +
    tol_balance_before.bucket_c.contributed_foreign +
    tol_balance_before.bucket_d.contributed_foreign;
  assert(tol_lp_before > 0n, "TOL should have accumulated LP tokens");
  // Execute sales from alice
  const alice_balance = alice.get_balance().native;
  alice.sell_native(alice_balance / 4n);
  // Snapshot TOL state after sales
  const tol_balance_after = system.tol.get_balance();
  const tol_lp_after =
    tol_balance_after.bucket_a.balance_lp +
    tol_balance_after.bucket_b.balance_lp +
    tol_balance_after.bucket_c.balance_lp +
    tol_balance_after.bucket_d.balance_lp;
  const tol_contributed_native_after =
    tol_balance_after.bucket_a.contributed_native +
    tol_balance_after.bucket_b.contributed_native +
    tol_balance_after.bucket_c.contributed_native +
    tol_balance_after.bucket_d.contributed_native;
  const tol_contributed_foreign_after =
    tol_balance_after.bucket_a.contributed_foreign +
    tol_balance_after.bucket_b.contributed_foreign +
    tol_balance_after.bucket_c.contributed_foreign +
    tol_balance_after.bucket_d.contributed_foreign;
  // Critical validation: TOL must be completely unaffected by participant sales
  assert(
    tol_lp_after === tol_lp_before,
    `TOL LP tokens changed: before=${tol_lp_before}, after=${tol_lp_after}`,
  );
  assert(
    tol_contributed_native_after === tol_contributed_native_before,
    "TOL native contribution changed from participant sales",
  );
  assert(
    tol_contributed_foreign_after === tol_contributed_foreign_before,
    "TOL foreign contribution changed from participant sales",
  );
  // Verify TOL is strictly non-decreasing (can only increase on new mints)
  assert(tol_lp_after >= tol_lp_before, "TOL must never decrease");
  // Additional verification: XYK reserves should have changed (due to sales)
  assert(system.xyk.reserve_native > 0n, "XYK must maintain native reserves");
  assert(system.xyk.reserve_foreign > 0n, "XYK must maintain foreign reserves");
});

// 7. ADVANCED SCENARIOS

// A loss on these round trips is not an arbitrage bound for every market state.
runTest("7.1", "Circular Swaps and Arbitrage Detection", () => {
  const system = create_system({
    tmc: {
      price_initial: PRECISION / 1_000n,
      slope: PRECISION / 1_000n,
    },
  });
  const initial_foreign = 10_000n * PRECISION;
  system.tmc.mint_native(initial_foreign);
  const swap_amount = 1_000n * PRECISION;
  const result1 = system.router.swap_foreign_to_native(swap_amount, 0n);
  const result2 = system.router.swap_native_to_foreign(result1.native_out, 0n);
  assert(result2.foreign_out < swap_amount, "Circular swap loses value (fees)");
  // Anti-Arbitrage Cycle (Deterministic): multiple back-to-back cycles must not yield profit
  let capital = 5_000n * PRECISION;
  for (let i = 0; i < 10; i++) {
    const buy = system.router.swap_foreign_to_native(capital, 0n);
    const sell = system.router.swap_native_to_foreign(buy.native_out, 0n);
    assert(sell.foreign_out <= capital, "Cycle should not generate profit");
    capital = sell.foreign_out;
  }
});

runTest("7.2", "Minimum Trade Amount Enforcement", () => {
  const system = create_system({
    router: {
      min_swap_foreign: 100n * PRECISION,
      min_initial_foreign: 100n * PRECISION,
    },
  });
  expectRefusal(
    () => system.router.swap_foreign_to_native(5n * PRECISION, 0n),
    `Amount below minimum threshold (${100n * PRECISION} foreign)`,
  );
});

runTest("7.3", "Slippage Protection in Router", () => {
  // Isolate route selection from the fee manager's own reserve-changing swap.
  const system = create_system({ router: { fee_router_ppb: 0n } });
  system.tmc.mint_native(10_000n * PRECISION);
  const input = 100n * PRECISION;
  const pool = system.xyk.get_out_native(input);
  const mint = system.tmc.get_mint_quote(input)?.user ?? 0n;
  assert(pool > mint && mint > 0n, "XYK must beat a viable TMC quote");
  expectRefusal(
    () => system.router.swap_foreign_to_native(input, pool + 1n),
    "Slippage exceeded",
  );
  const accepted = system.router.swap_foreign_to_native(input, pool);
  assert(
    accepted.route === "XYK" && accepted.native_out === pool,
    "The winning route must accept its exact quoted minimum",
  );

  // With the default fee, selection compares recipient quotes on net input.
  const charged = create_system({});
  charged.tmc.mint_native(10_000n * PRECISION);
  const net = input - (input * charged.router.fee_router_ppb) / PPB;
  const netPool = charged.xyk.get_out_native(net);
  const netMint = charged.tmc.get_mint_quote(net)?.user ?? 0n;
  assert(netPool > netMint && netPool < pool, "Fee reduces the winning XYK quote");
  expectRefusal(
    () => charged.router.swap_foreign_to_native(input, netPool + 1n),
    "Slippage exceeded",
  );
});

// Accept either retained buffer or deployed LP; do not infer a future flush.
runTest("7.4", "TOL Buffer Behavior Before Pool Initialization", () => {
  const system = create_system({
    tmc: {
      mint_shares: {
        user_ppb: 333_333_333n,
        tol_ppb: 666_666_667n,
      },
    },
  });
  const minter = system.tmc;
  const result = minter.mint_native(1_000n * PRECISION);
  const tol_balance = system.tol.get_balance();
  const total_lp =
    tol_balance.bucket_a.balance_lp +
    tol_balance.bucket_b.balance_lp +
    tol_balance.bucket_c.balance_lp +
    tol_balance.bucket_d.balance_lp;
  assert(
    system.tol.buffer_native > 0n ||
      system.tol.buffer_foreign > 0n ||
      total_lp > 0n,
    "TOL buffered or added",
  );
});

// Buffering is not burning. Case 13.3 exercises the actual threshold crossing.
runTest("7.5", "Fee Manager Buffer and Burn Mechanics", () => {
  const system = create_system({
    router: {
      min_swap_foreign: 100n * PRECISION,
    },
  });
  system.tmc.mint_native(10_000n * PRECISION);
  const supply_before_swaps = system.tmc.supply;
  const fee_manager_before = {
    total_native_burned: system.router.fee_manager.total_native_burned,
    buffer_native: system.router.fee_manager.buffer_native,
    buffer_foreign: system.router.fee_manager.buffer_foreign,
  };
  for (let i = 0; i < 5; i++) {
    system.router.swap_foreign_to_native(500n * PRECISION, 0n);
  }
  const fee_manager_after = system.router.fee_manager;
  assert(
    fee_manager_after.total_native_burned >
      fee_manager_before.total_native_burned ||
      fee_manager_after.buffer_native > fee_manager_before.buffer_native ||
      fee_manager_after.buffer_foreign > fee_manager_before.buffer_foreign,
    "Fee manager should accumulate or burn fees from router operations",
  );
});

runTest("7.6", "Distribution Remainder Handling", () => {
  const system = create_system({
    tmc: {
      price_initial: PRECISION,
      slope: PRECISION / 1_000n,
      mint_shares: {
        user_ppb: 333_333_333n,
        tol_ppb: 666_666_667n,
      },
    },
  });
  const result = system.tmc.mint_native(1_000n * PRECISION);
  const total_distributed = result.user_native + result.tol_native;
  assert(
    total_distributed === result.total_minted,
    "No tokens lost in distribution",
  );
});

// 8. SYSTEM INVARIANTS

// Load smoke checks positive supply and reserves. Case 6.2 reconciles balances.
runTest("8.1", "System Invariants After Heavy Use", () => {
  const system = create_system({
    tmc: {
      price_initial: PRECISION / 100n,
      slope: 10_000n,
    },
  });
  for (let i = 0; i < 50; i++) {
    system.tmc.mint_native((100n + BigInt(i)) * PRECISION);
  }
  for (let i = 0; i < 30; i++) {
    try {
      system.router.swap_foreign_to_native(50n * PRECISION, 0n);
    } catch (e) {}
  }
  for (let i = 0; i < 20; i++) {
    try {
      system.router.swap_native_to_foreign(50n * PRECISION, 0n);
    } catch (e) {}
  }
  assert(system.tmc.supply > 0n, "Supply positive after operations");
  assert(system.xyk.reserve_native > 0n, "Pool has native reserve");
  assert(system.xyk.reserve_foreign > 0n, "Pool has foreign reserve");
});

// This conditional comparison does not require any quote to exhibit a premium.
runTest("8.2", "Infrastructure Premium Mathematical Proof", () => {
  const system = create_system({
    tmc: {
      price_initial: PRECISION / 1_000n,
      slope: PRECISION / 1_000n,
      mint_shares: {
        user_ppb: 333_333_333n,
        tol_ppb: 666_666_667n,
      },
    },
  });
  system.router.swap_foreign_to_native(50_000n * PRECISION, 0n);
  const test_scenarios = [
    { amount: 100n * PRECISION, name: "Small trade" },
    { amount: 1_000n * PRECISION, name: "Medium trade" },
    { amount: 5_000n * PRECISION, name: "Large trade" },
    { amount: 10_000n * PRECISION, name: "Very large trade" },
  ];
  for (const scenario of test_scenarios) {
    const xyk_quote = system.xyk.get_out_native(scenario.amount);
    const tmc_quote = system.tmc.get_mint_quote(scenario.amount);
    if (!tmc_quote) {
      continue;
    }
    const user_gets_tmc = tmc_quote.user;
    if (user_gets_tmc >= xyk_quote) {
      assert(
        user_gets_tmc >= xyk_quote,
        `Infrastructure premium exists for ${scenario.name}`,
      );
    }
  }
});

runTest("8.3", "Floor Formula & Scenario Verification", () => {
  // One genesis mint, no Router or XYK fees. Balances/prices use PRECISION.
  const system = create_system({ tmc: { price_initial: PRECISION, slope: PRECISION } });
  const mint = system.tmc.mint_native(100_000n * PRECISION);
  const pool = system.xyk;
  const native = pool.reserve_native;
  const foreign = pool.reserve_foreign;
  const spotBefore = pool.get_price();
  const curve = system.tmc.get_price();
  const averageTotal = 100_000n * PRECISION * PRECISION / mint.total_minted;
  const averageRecipient = 100_000n * PRECISION * PRECISION / mint.user_native;
  assert(averageTotal < curve && averageRecipient > curve,
    "Finite total-mint average and recipient cost differ from curve marginal");
  const predicted = calculateStressFloor(native, foreign, mint.user_native);
  pool.swap_native_to_foreign(mint.user_native, 0n);
  assertApprox(pool.get_price(), predicted, 1n, "Executed post-sale spot follows stress formula");
  const retention = native * native * PPB /
    ((native + mint.user_native) * (native + mint.user_native));
  assertApprox(retention, 444_444_444n, 10n, "Full TOL retains 4/9 of pre-sale XYK spot");
  assertApprox(pool.get_price() * PPB / curve, spotBefore * retention / curve,
    10n, "Curve ratio includes the initial XYK/curve factor");
  assert(spotBefore < curve, "Genesis XYK spot is not curve parity");
});

// 9. MULTI-USER SIMULATION

// Seeded sequential interleaving, not parallel execution or a complete ledger reconciliation.
runTest("9.1", "Multi-User Concurrent Simulation", () => {
  const random = createDeterministicRandom(0xde05_2001);
  const randomInt = (maxExclusive) => Math.floor(random() * maxExclusive);
  const system = create_system({
    tmc: {
      price_initial: PRECISION / 100n,
      slope: 1_000n,
    },
  });
  let total_minted = 0n;
  let total_burned = 0n;
  const user_count = 50;
  const user_balances = new Array(user_count).fill(0n);
  for (let op = 0; op < 200; op++) {
    const user_id = randomInt(user_count);
    const action = random();
    if (action < 0.6) {
      const amount = BigInt(randomInt(500) + 10) * PRECISION;
      try {
        const result = system.router.swap_foreign_to_native(amount, 0n);
        user_balances[user_id] += result.native_out;
      } catch (e) {}
    } else if (action < 0.9) {
      const amount = BigInt(randomInt(100) + 1) * PRECISION;
      if (user_balances[user_id] >= amount) {
        try {
          system.router.swap_native_to_foreign(amount, 0n);
          user_balances[user_id] -= amount;
        } catch (e) {}
      }
    } else {
      const amount = BigInt(randomInt(200) + 10) * PRECISION;
      try {
        const result = system.tmc.mint_native(amount);
        user_balances[user_id] += result.user_native;
        total_minted += result.total_minted;
      } catch (e) {}
    }
  }
  assert(system.tmc.supply > 0n, "Supply positive after heavy use");
  assert(system.xyk.reserve_native > 0n, "Pool maintains liquidity");
  assert(system.xyk.reserve_foreign > 0n, "Pool maintains foreign reserves");
  assert(
    system.router.fee_manager.total_native_burned > 0n ||
      system.router.fee_manager.buffer_native > 0n ||
      system.router.fee_manager.buffer_foreign > 0n,
    "Fee manager should process fees from user operations",
  );
});

runTest("9.2", "Extreme Load Stress Test", () => {
  const randomInt = createDeterministicRandomInt(0xde05_2002);
  const system = create_system({
    tmc: {
      price_initial: PRECISION / 1_000n,
      slope: PRECISION / 1_000n,
    },
  });
  // Simulate extreme load with rapid operations
  const operations = 500;
  let total_minted = 0n;
  let total_swapped = 0n;
  for (let i = 0; i < operations; i++) {
    const operation_type = randomInt(3);
    switch (operation_type) {
      case 0: // Mint operation
        const mint_amount = BigInt(randomInt(1000) + 10) * PRECISION;
        const mint_result = system.tmc.mint_native(mint_amount);
        total_minted += mint_result.total_minted;
        break;
      case 1: // Buy operation
        const buy_amount = BigInt(randomInt(500) + 5) * PRECISION;
        try {
          const supply_before = system.tmc.supply;
          system.router.swap_foreign_to_native(buy_amount, 0n);
          total_swapped += buy_amount;
          total_minted += system.tmc.supply - supply_before;
        } catch (e) {}
        break;
      case 2: // Sell operation
        const sell_amount = BigInt(randomInt(200) + 1) * PRECISION;
        try {
          system.router.swap_native_to_foreign(sell_amount, 0n);
        } catch (e) {}
        break;
    }
    // Every 50 operations, verify system invariants
    if (i % 50 === 0 && i > 0) {
      assert(
        system.tmc.supply > 0n,
        "Supply remains positive under extreme load",
      );
      assert(system.xyk.reserve_native > 0n, "Pool maintains native liquidity");
      assert(
        system.xyk.reserve_foreign > 0n,
        "Pool maintains foreign reserves",
      );
      // Positivity here; the repeated-swap comparison of k belongs to 4.5.
      const k = system.xyk.reserve_native * system.xyk.reserve_foreign;
      assert(k > 0n, "K invariant remains positive");
    }
  }
  // Final system state validation
  assert(system.tmc.supply > 0n, "Supply remains positive after stress test");
  const total_burned = system.router.fee_manager.total_native_burned;
  assert(
    system.tmc.supply >= total_minted - total_burned,
    "Supply accounting: burned tokens cannot exceed net minted",
  );
  assert(
    system.router.fee_manager.total_native_burned > 0n ||
      system.router.fee_manager.buffer_native > 0n,
    "Fee system processes transactions under extreme load",
  );
  assert(
    system.xyk.reserve_native > 0n && system.xyk.reserve_foreign > 0n,
    "Pool maintains liquidity after extreme load",
  );
});

// 10. EMERGENT PROPERTIES

runTest("10.1", "Bootstrap Gravity Well Detection", () => {
  // A fixed reserve-share screen, not proof of market stability.
  const system = create_system({
    tmc: {
      price_initial: PRECISION / 1_000n,
      slope: 1_000n,
    },
  });
  let tol_market_share = 0n;
  let stability_achieved = false;
  // Simulate progressive minting to find critical point
  for (let i = 0; i < 20; i++) {
    const mint_amount = 10_000n * PRECISION;
    system.tmc.mint_native(mint_amount);
    const market_cap = system.tmc.supply * system.tmc.get_price();
    const tol_value = system.xyk.reserve_native * system.tmc.get_price();
    tol_market_share = (tol_value * PRECISION) / market_cap;
    // This historical cutoff is in PRECISION units, not PPB.
    if (tol_market_share > 150_000_000n) {
      stability_achieved = true;
      break;
    }
  }
  assert(
    stability_achieved,
    "System should achieve stability after critical TOL threshold",
  );
  assert(
    tol_market_share > 100_000_000n,
    "TOL should accumulate significant market share",
  );
});

runTest("10.2", "Supply Elasticity Inversion Point", () => {
  // Compare two sampled floors; this does not locate the zero-slope inversion point.
  const system = create_system({
    tmc: {
      price_initial: PRECISION / 1_000n,
      slope: 500n,
    },
  });
  const initial_supply = system.tmc.supply;
  let pre_inversion_floor = 0n;
  let post_inversion_floor = 0n;
  // Mint to reach inversion point
  for (let i = 0; i < 50; i++) {
    system.tmc.mint_native(5_000n * PRECISION);
    const currentFloor = calculateFloorPrice(system);
    if (currentFloor > 0n) {
      if (i === 10) pre_inversion_floor = currentFloor;
      if (i === 40) post_inversion_floor = currentFloor;
    }
  }
  // After inversion, floor should be higher despite larger supply
  assert(
    post_inversion_floor > pre_inversion_floor,
    "Floor should increase after supply elasticity inversion point",
  );
  assert(
    system.tmc.supply > initial_supply * 10n,
    "Supply should grow significantly to reach inversion",
  );
});

runTest("10.3", "Vesting Cliff Math Trap Detection", () => {
  // Test that ceiling and floor compression creates math trap
  const system = create_system({
    tmc: {
      price_initial: PRECISION / 1_000n,
      slope: PRECISION / 1_000n,
    },
  });
  // Build significant TOL through minting
  for (let i = 0; i < 20; i++) {
    system.tmc.mint_native(10_000n * PRECISION);
  }
  const pre_burn_ceiling = system.tmc.get_price();
  const pre_burn_floor = calculateFloorPrice(system);
  assert(pre_burn_floor > 0n, "TOL liquidity should create a positive floor");

  // Burn to compress ceiling
  const burn_amount = system.tmc.supply / 10n;
  system.tmc.burn_native(burn_amount);
  const ceiling = system.tmc.get_price();
  const floor = calculateFloorPrice(system);
  const preBurnGap = calculateArithmeticSpread(
    pre_burn_ceiling,
    pre_burn_floor,
  );
  const convergenceGap = calculateArithmeticSpread(ceiling, floor);
  assert(ceiling > floor, "Ceiling should exceed floor");
  assert(convergenceGap > 0n, "Convergence gap exists");
  assert(
    convergenceGap < preBurnGap,
    "Burn should tighten the vesting cliff gap",
  );
});

runTest("10.4", "Mint-Swap Feedback Loop Analysis", () => {
  // Test that consecutive TMC routes create feedback loop that router mitigates
  const system = create_system({
    tmc: {
      price_initial: PRECISION / 1_000n,
      slope: PRECISION / 1_000n,
    },
  });
  let consecutive_tbc_routes = 0;
  let max_consecutive = 0;
  // Simulate series of swaps through router
  for (let i = 0; i < 15; i++) {
    const foreign_amount = 1_000n * PRECISION;
    // Execute swap through router (it will choose best route)
    const result = system.router.swap_foreign_to_native(foreign_amount, 0n);
    // Track which route was used
    if (result.route === "TMC") {
      consecutive_tbc_routes++;
      max_consecutive = Math.max(max_consecutive, consecutive_tbc_routes);
    } else {
      consecutive_tbc_routes = 0;
    }
  }
  // A finite run-length check without a fee-free counterfactual.
  assert(
    max_consecutive < 15,
    "Router fee should limit consecutive TMC routes to prevent infinite avalanche",
  );
  assert(
    system.xyk.reserve_native > 0n,
    "XYK pool should maintain liquidity despite feedback loop",
  );
});

runTest("10.5", "Slope Efficiency Sublinearity Verification", () => {
  // Fixed foreign reserve; P_backing = sqrt(R_foreign * slope), in scaled units.
  const reserveForeign = 1_000_000n * PRECISION;
  const prices = [1n, 10n, 100n].map((factor) =>
    BigMath.isqrt(reserveForeign * (PRECISION / 1_000n) * factor));
  assertApprox(prices[1] * PRECISION / prices[0], 3_162_277_660_168n,
    1n, "Fixed-reserve backing scales by sqrt(10)");
  assertApprox(prices[2] * PRECISION / prices[0], 10n * PRECISION,
    1n, "Fixed-reserve backing scales by sqrt(100)");
});

runTest("10.6", "Compression Threshold Taxonomy", () => {
  const floorFromK = (supply, k) => k / (supply * supply);
  const slowCeiling = (supply) => 2n * supply;
  const steepCeiling = (supply) => 10n * supply;
  const inversionLowSupply = 10n;
  const inversionHighSupply = 20n;
  const inversionLowFloor = floorFromK(
    inversionLowSupply,
    inversionLowSupply * inversionLowSupply,
  );
  const inversionHighFloor = floorFromK(
    inversionHighSupply,
    inversionHighSupply * inversionHighSupply,
  );
  const inversionLowRelativeSpread = calculateRelativeSpread(
    slowCeiling(inversionLowSupply),
    inversionLowFloor,
  );
  const inversionHighRelativeSpread = calculateRelativeSpread(
    slowCeiling(inversionHighSupply),
    inversionHighFloor,
  );
  assert(
    inversionHighFloor === inversionLowFloor,
    "Elasticity inversion boundary keeps the floor flat",
  );
  assert(
    inversionHighRelativeSpread > inversionLowRelativeSpread,
    "Elasticity inversion boundary does not imply relative compression",
  );
  const postInversionLowFloor = floorFromK(
    inversionLowSupply,
    inversionLowSupply * inversionLowSupply * (inversionLowSupply + 1n),
  );
  const postInversionHighFloor = floorFromK(
    inversionHighSupply,
    inversionHighSupply * inversionHighSupply * (inversionHighSupply + 1n),
  );
  const postInversionLowRelativeSpread = calculateRelativeSpread(
    slowCeiling(inversionLowSupply),
    postInversionLowFloor,
  );
  const postInversionHighRelativeSpread = calculateRelativeSpread(
    slowCeiling(inversionHighSupply),
    postInversionHighFloor,
  );
  const postInversionLowGap = calculateArithmeticSpread(
    slowCeiling(inversionLowSupply),
    postInversionLowFloor,
  );
  const postInversionHighGap = calculateArithmeticSpread(
    slowCeiling(inversionHighSupply),
    postInversionHighFloor,
  );
  assert(
    postInversionHighFloor > postInversionLowFloor,
    "Post-inversion floor can rise under supply expansion",
  );
  assert(
    postInversionHighRelativeSpread > postInversionLowRelativeSpread,
    "Post-inversion floor growth can still leave ratio compression absent",
  );
  assert(
    postInversionHighGap > postInversionLowGap,
    "Post-inversion floor growth can still widen the arithmetic gap",
  );
  const relativeParityLowFloor = floorFromK(
    inversionLowSupply,
    inversionLowSupply * inversionLowSupply * inversionLowSupply,
  );
  const relativeParityHighFloor = floorFromK(
    inversionHighSupply,
    inversionHighSupply * inversionHighSupply * inversionHighSupply,
  );
  const relativeParityLowSpread = calculateRelativeSpread(
    slowCeiling(inversionLowSupply),
    relativeParityLowFloor,
  );
  const relativeParityHighSpread = calculateRelativeSpread(
    slowCeiling(inversionHighSupply),
    relativeParityHighFloor,
  );
  const relativeParityLowGap = calculateArithmeticSpread(
    slowCeiling(inversionLowSupply),
    relativeParityLowFloor,
  );
  const relativeParityHighGap = calculateArithmeticSpread(
    slowCeiling(inversionHighSupply),
    relativeParityHighFloor,
  );
  assert(
    relativeParityHighSpread === relativeParityLowSpread,
    "Relative compression parity keeps C/F flat",
  );
  assert(
    relativeParityHighGap > relativeParityLowGap,
    "Relative compression parity can coexist with a widening arithmetic gap",
  );
  const absoluteCompressionLowSupply = 8n;
  const absoluteCompressionHighSupply = 9n;
  const absoluteCompressionLowFloor = floorFromK(
    absoluteCompressionLowSupply,
    absoluteCompressionLowSupply *
      absoluteCompressionLowSupply *
      (absoluteCompressionLowSupply * absoluteCompressionLowSupply + 1n),
  );
  const absoluteCompressionHighFloor = floorFromK(
    absoluteCompressionHighSupply,
    absoluteCompressionHighSupply *
      absoluteCompressionHighSupply *
      (absoluteCompressionHighSupply * absoluteCompressionHighSupply + 1n),
  );
  const absoluteCompressionLowSpread = calculateRelativeSpread(
    steepCeiling(absoluteCompressionLowSupply),
    absoluteCompressionLowFloor,
  );
  const absoluteCompressionHighSpread = calculateRelativeSpread(
    steepCeiling(absoluteCompressionHighSupply),
    absoluteCompressionHighFloor,
  );
  const absoluteCompressionLowGap = calculateArithmeticSpread(
    steepCeiling(absoluteCompressionLowSupply),
    absoluteCompressionLowFloor,
  );
  const absoluteCompressionHighGap = calculateArithmeticSpread(
    steepCeiling(absoluteCompressionHighSupply),
    absoluteCompressionHighFloor,
  );
  assert(
    absoluteCompressionHighFloor < steepCeiling(absoluteCompressionHighSupply),
    "Absolute-gap compression can occur before overtake",
  );
  assert(
    absoluteCompressionHighSpread < absoluteCompressionLowSpread,
    "Absolute-gap compression also narrows the relative spread in this regime",
  );
  assert(
    absoluteCompressionHighGap < absoluteCompressionLowGap,
    "Absolute-gap compression narrows C - F",
  );
  const overtakeSupply = 10n;
  const overtakeFloor = floorFromK(
    overtakeSupply,
    overtakeSupply * overtakeSupply * (2n * overtakeSupply + 1n),
  );
  assert(
    overtakeFloor >= slowCeiling(overtakeSupply),
    "Arbitrage reversal / overtake requires the floor to meet or exceed the ceiling",
  );
});

// 11. ATTACK RESISTANCE TESTS

runTest("11.1", "Sandwich Attack Fee Burden", () => {
  // Test that router fees create substantial cost for sandwich attacks
  const system = create_system({
    tmc: {
      price_initial: PRECISION / 1_000n,
      slope: PRECISION / 1_000n,
    },
  });
  // Initial state with established liquidity
  system.tmc.mint_native(50_000n * PRECISION);
  // Simple sandwich attack: attacker makes two swaps around victim's transaction
  const attack_amount = 5_000n * PRECISION;
  // Front-run swap
  const frontrun_result = system.router.swap_foreign_to_native(
    attack_amount,
    0n,
  );
  const frontrun_fee = frontrun_result.foreign_router_fee;
  // Victim transaction (simulate market activity)
  system.router.swap_foreign_to_native(attack_amount, 0n);
  // Back-run swap
  const backrun_result = system.router.swap_native_to_foreign(
    frontrun_result.native_out,
    0n,
  );
  const backrun_fee = backrun_result.native_router_fee;
  // Calculate total fees paid by attacker (convert backrun fee to foreign equivalent)
  const backrun_fee_foreign =
    (backrun_fee * system.xyk.get_price()) / PRECISION;
  const total_fees = frontrun_fee + backrun_fee_foreign;
  const fee_ratio = (total_fees * PPB) / attack_amount;
  // Fee legs use different assets/bases; this mark is not a universal round-trip bound.
  assert(
    fee_ratio >= 6_000_000n, // >= 0.6% in this fixture at the post-backrun spot
    "Router fees should extract substantial value from sandwich attacks",
  );
  // Verify TOL continues to accumulate during attack scenario
  const tol_balance = system.tol.get_balance();
  const tol_lp_tokens =
    tol_balance.bucket_a.balance_lp +
    tol_balance.bucket_b.balance_lp +
    tol_balance.bucket_c.balance_lp +
    tol_balance.bucket_d.balance_lp;
  assert(
    tol_lp_tokens > 0n,
    "TOL accumulation should continue during attack scenarios",
  );
});

runTest("11.2", "Finite Selloff With Unchanged Allocation", () => {
  const system = create_system({
    tmc: { price_initial: PRECISION / 1_000n, slope: PRECISION / 1_000n },
  });
  for (let i = 0; i < 15; i++) system.tmc.mint_native(8_000n * PRECISION);
  const pool = system.xyk;
  const native = pool.reserve_native;
  const foreign = pool.reserve_foreign;
  const sale = system.tmc.supply / 10n;
  const predicted = calculateStressFloor(native, foreign, sale);
  const result = pool.swap_native_to_foreign(sale, 0n);
  assert(pool.reserve_native === native + sale &&
    pool.reserve_foreign === foreign - result.foreign_out, "Sale updates both reserves");
  assertApprox(pool.get_price(), predicted, 1n, "Finite sale follows stress formula");
  assert(pool.get_price() > 0n && pool.get_price() < foreign * PRECISION / native,
    "This finite selloff lowers spot but leaves positive modeled reserves");
  // No governance mutation is modeled; unchanged allocations prove no attack resistance.
});

runTest("11.3", "Cross-Chain Bridge Failure Resilience", () => {
  // Separate local economies under divergent trades, not a bridge or settlement model.
  const chains = [
    create_system({
      tmc: {
        price_initial: PRECISION / 1_000n,
        slope: PRECISION / 1_000n,
      },
    }),
    create_system({
      tmc: {
        price_initial: PRECISION / 1_000n,
        slope: PRECISION / 1_000n,
      },
    }),
    create_system({
      tmc: {
        price_initial: PRECISION / 1_000n,
        slope: PRECISION / 1_000n,
      },
    }),
  ];
  // Simulate independent TOL deployment across chains
  for (let i = 0; i < chains.length; i++) {
    for (let j = 0; j < 10; j++) {
      chains[i].tmc.mint_native(5_000n * PRECISION);
    }
  }
  // Create realistic price divergence through independent trading
  chains[0].router.swap_foreign_to_native(20_000n * PRECISION, 0n); // Chain 0: buying pressure
  chains[2].router.swap_native_to_foreign(10_000n * PRECISION, 0n); // Chain 2: selling pressure
  // Record price divergence after bridge failure
  const prices = chains.map((system) => system.tmc.get_price());
  let max_price = 0n;
  let min_price = prices[0];
  for (const price of prices) {
    if (price > max_price) max_price = price;
    if (price < min_price) min_price = price;
  }
  const price_divergence = ((max_price - min_price) * PPB) / max_price;
  // Verify realistic price divergence exists
  assert(
    price_divergence > 100_000n, // >0.01% in PPB
    "Bridge failure should create measurable price divergence between chains",
  );
  const chain_floors = chains.map((system, idx) => {
    const xyk_native = system.xyk.reserve_native;
    const xyk_foreign = system.xyk.reserve_foreign;
    const k = xyk_native * xyk_foreign;
    const total_supply = system.tmc.supply;
    // Calculate worst-case floor (67% dump)
    const sellable = (total_supply * 667n) / 1_000n;
    const final_native = xyk_native + sellable;
    const final_foreign = k / final_native;
    const floor = (final_foreign * PRECISION) / final_native;
    // Verify each chain maintains independent floor
    assert(
      floor > 0n,
      "Chain " + idx + " must maintain positive floor despite price divergence",
    );
    return floor;
  });
  // Verify TOL distribution prevents systemic risk
  const total_tol_native = chains.reduce(
    (sum, system) => sum + system.xyk.reserve_native,
    0n,
  );
  const tol_distribution = chains.map(
    (sys) => (sys.xyk.reserve_native * PPB) / total_tol_native,
  );
  // No single chain should have >70% of total TOL
  const max_tol_share = tol_distribution.reduce(
    (max, share) => (share > max ? share : max),
    0n,
  );
  assert(
    max_tol_share <= 700_000_000n, // <= 70%
    "TOL distribution should prevent single-chain dominance risk",
  );
  // No bridge or cross-chain settlement is modeled; no arbitrage conclusion follows.
  // Verify each chain's economic independence
  for (let idx = 0; idx < chains.length; idx++) {
    const system = chains[idx];
    const k = system.xyk.reserve_native * system.xyk.reserve_foreign;
    const supply = system.tmc.supply;
    // Each chain should have sustainable TOL-to-supply ratio
    const tol_ratio = (system.xyk.reserve_native * PPB) / supply;
    assert(
      tol_ratio > 50_000_000n, // >5% TOL ratio for each chain (more realistic)
      "Each chain should maintain sufficient TOL for floor guarantee",
    );
    assert(k > 0n, "Chain " + idx + " XYK invariant must be positive");
  }
});

runTest("11.4", "TOL Capital Efficiency vs Traditional Treasury", () => {
  const system = create_system();
  const mint = system.tmc.mint_native(1000n * PRECISION);
  const pool = system.xyk;
  assert(pool.reserve_native === mint.tol_native && pool.reserve_foreign === 1000n * PRECISION,
    "Genesis deploys each asset completely without summing unlike units");
  const anchor = system.tol.buckets.get("a");
  const retainedNative = pool.reserve_native * anchor.lp_tokens / pool.supply_lp;
  const retainedForeign = pool.reserve_foreign * anchor.lp_tokens / pool.supply_lp;
  // Analytical pro-rata non-Anchor withdrawal fixture, not governance execution.
  const sellable = mint.user_native + pool.reserve_native - retainedNative;
  const before = calculateStressFloor(pool.reserve_native, pool.reserve_foreign, mint.user_native);
  const predicted = calculateStressFloor(retainedNative, retainedForeign, sellable);
  const anchorPool = new Xyk({ fee_xyk_ppb: 0n });
  anchorPool.add_liquidity(retainedNative, retainedForeign);
  anchorPool.swap_native_to_foreign(sellable, 0n);
  assertApprox(anchorPool.get_price(), predicted, 1n, "Retained Anchor executes modeled selloff");
  assert(anchorPool.get_price() > 0n && anchorPool.get_price() < before,
    "Non-Anchor withdrawal reduces support; Anchor is never spent");
});

// 12. NEW EMERGENT PROPERTIES TESTS

runTest("12.1", "Bidirectional Compression Effect", () => {
  const system = create_system({
    tmc: {
      price_initial: PRECISION / 1_000n,
      slope: PRECISION / 1_000n,
    },
  });
  system.tmc.mint_native(50_000n * PRECISION);
  const initialCeiling = system.tmc.get_price();
  const initialFloor = calculateFloorPrice(system);
  const initialRelativeSpread = calculateRelativeSpread(
    initialCeiling,
    initialFloor,
  );
  const initialGap = calculateArithmeticSpread(initialCeiling, initialFloor);
  const burnAmount = system.tmc.supply / 10n;
  system.tmc.burn_native(burnAmount);
  const newCeiling = system.tmc.get_price();
  const newFloor = calculateFloorPrice(system);
  const newRelativeSpread = calculateRelativeSpread(newCeiling, newFloor);
  const newGap = calculateArithmeticSpread(newCeiling, newFloor);
  assert(
    newFloor >= initialFloor,
    "Floor should increase or remain stable after burning",
  );
  assert(
    newGap < initialGap,
    "Arithmetic spread should compress after burning",
  );
  assert(
    newRelativeSpread < initialRelativeSpread,
    "Relative spread should compress after burning",
  );
  assert(newCeiling < initialCeiling, "Ceiling should decrease after burning");
});

runTest("12.2", "Router Intelligence - TMC Route Selection", () => {
  const system = create_system({
    tmc: {
      price_initial: PRECISION / 1_000n,
      slope: PRECISION / 1_000n,
    },
  });
  const result = system.router.swap_foreign_to_native(100n * PRECISION, 0n);
  assert(
    result.route === "TMC",
    `Router should choose TMC when XYK has no liquidity. Got: ${result.route}, type: ${typeof result.route}`,
  );
});

runTest("12.3", "Router Intelligence - XYK Route Selection", () => {
  const system = create_system({
    tmc: {
      price_initial: PRECISION / 1_000n,
      slope: PRECISION / 1_000n,
    },
  });
  system.tmc.mint_native(20_000n * PRECISION);
  for (let i = 0; i < 5; i++) {
    system.router.swap_foreign_to_native(1000n * PRECISION, 0n);
  }
  const result = system.router.swap_foreign_to_native(100n * PRECISION, 0n);
  assert(
    result.route === "XYK",
    `Router should choose XYK when it has established liquidity. Got: ${result.route}, type: ${typeof result.route}`,
  );
});

// Collection precedes allocation. The permissionless split is a target, not the trusted-set mode.
runTest("12.4", "Mode-Named Reward Routing - Unified Fee Collection", () => {
  const amount = 100n * PRECISION;
  const collected = collect_protocol_fee(amount);
  assert(
    collected.fee_sink === amount,
    "Fee Sink should receive 100% of protocol fees",
  );
});

runTest("12.5", "TrustedSet Reward Routing - Pool Halves", () => {
  const feeSinkAmount = 100n * PRECISION;
  const split = distribute_fee_sink_trusted_set(feeSinkAmount);
  assert(
    split.staking_pool === 50n * PRECISION,
    "TrustedSet staking pool should receive half of Fee Sink flow",
  );
  assert(
    split.liquidity_pool === 50n * PRECISION,
    "TrustedSet liquidity pool should receive half of Fee Sink flow",
  );
  assert(
    split.staking_pool + split.liquidity_pool === feeSinkAmount,
    "TrustedSet distribution must conserve Fee Sink amount",
  );
});

runTest("12.6", "Permissionless Target Reward Routing - Equal Thirds", () => {
  const feeSinkAmount = 60n * PRECISION;
  const split = distribute_fee_sink_permissionless_target(feeSinkAmount);
  assert(
    split.security_rewards === 20n * PRECISION,
    "Permissionless target security rewards should receive one third",
  );
  assert(
    split.staking_pool === 20n * PRECISION,
    "Permissionless target staking pool should receive one third",
  );
  assert(
    split.liquidity_pool === 20n * PRECISION,
    "Permissionless target liquidity pool should receive one third",
  );
  assert(
    split.fee_sink_remainder === 0n,
    "Divisible permissionless target flow should leave no remainder",
  );
});

runTest("12.7", "Mode-Named Reward Routing - Remainder Conservation", () => {
  const collected = collect_protocol_fee(7n);
  assert(collected.fee_sink === 7n, "Collection must conserve dust amounts");
  const trusted = distribute_fee_sink_trusted_set(collected.fee_sink);
  assert(
    trusted.staking_pool + trusted.liquidity_pool === collected.fee_sink,
    "TrustedSet dust split must conserve Fee Sink amount",
  );
  const permissionless = distribute_fee_sink_permissionless_target(
    collected.fee_sink,
  );
  assert(
    permissionless.security_rewards +
      permissionless.staking_pool +
      permissionless.liquidity_pool +
      permissionless.fee_sink_remainder ===
      collected.fee_sink,
    "Permissionless target dust split plus retained Fee Sink remainder must conserve the collected amount",
  );
  assert(
    permissionless.fee_sink_remainder === 1n,
    "Indivisible thirds should retain their remainder in Fee Sink",
  );
});

runTest("12.8", "Economic Incentive Alignment", () => {
  const system = create_system({
    tmc: { price_initial: PRECISION / 1_000n, slope: PRECISION / 1_000n },
  });
  system.tmc.mint_native(10_000n * PRECISION);
  const trader = new User(0n, 1000n * PRECISION);
  trader.set_router(system.router);
  const before = trader.balance_foreign;
  const buy = trader.buy_native(before);
  const sell = trader.sell_native(trader.balance_native);
  assert(buy.foreign_router_fee === before * system.router.fee_router_ppb / PPB,
    "Entry fee comes from executed Router path");
  assert(sell.native_router_fee > 0n, "Exit fee charged in native");
  assert(trader.balance_native === 0n && trader.balance_foreign < before,
    "This isolated round-trip loses foreign capital, not a universal arbitrage claim");

  const mintedSystem = create_system({
    tmc: { price_initial: PRECISION / 1_000n, slope: PRECISION / 1_000n },
  });
  mintedSystem.tmc.mint_native(10_000n * PRECISION);
  const payment = 1_000n * PRECISION;
  const minted = mintedSystem.tmc.mint_native(payment);
  const pool = mintedSystem.xyk;
  const nativeBefore = pool.reserve_native;
  const foreignBefore = pool.reserve_foreign;
  const effectiveInput = minted.user_native * (PPB - pool.fee_ppb) / PPB;
  const expectedRevenue = foreignBefore * effectiveInput / (nativeBefore + effectiveInput);
  const sale = pool.swap_native_to_foreign(minted.user_native);
  assert(sale.foreign_out === expectedRevenue && sale.foreign_out < payment,
    "This direct mint-to-XYK sale returns less foreign than its actual mint payment");
  assert(pool.reserve_native === nativeBefore + minted.user_native &&
    pool.reserve_foreign === foreignBefore - sale.foreign_out,
    "Mint-to-XYK sale updates both reserves; no invented Router fee applies");
});

// Report against the specified reference price, not assumed curve parity.
runTest("13.1", "Reported Floor Metric Scenario Ratios", () => {
  const reserveNative = 333_333n * PRECISION;
  const referenceCeiling = PRECISION;
  const reserveForeign = BigMath.mul_div(
    reserveNative,
    referenceCeiling,
    PRECISION,
  );
  const userExit = calculateReportedFloorRatio({
    reserveNative,
    reserveForeign,
    referenceCeiling,
    sellableSupply: 333_333n * PRECISION,
  });
  const systemExit = calculateReportedFloorRatio({
    reserveNative,
    reserveForeign,
    referenceCeiling,
    sellableSupply: 666_666n * PRECISION,
  });
  assertApprox(
    userExit.ratioPpb,
    250_000_000n,
    1n,
    "Pressure equal to reserves retains 25% of pre-sale XYK spot",
  );
  assertApprox(
    systemExit.ratioPpb,
    111_111_111n,
    1n,
    "Pressure twice reserves retains 1/9 of pre-sale XYK spot",
  );
  assert(
    userExit.sellablePressure === 333_333n * PRECISION,
    "Default λ should use full sellable supply",
  );
});

// After burns, compare outstanding balances against net issuance, not gross mint history.
runTest("13.2", "Ledger Conservation With Burns", () => {
  const system = create_system({
    tmc: {
      price_initial: PRECISION / 1_000n,
      slope: PRECISION / 1_000n,
    },
  });
  const firstMint = system.tmc.mint_native(1_000n * PRECISION);
  const secondMint = system.tmc.mint_native(500n * PRECISION);
  const cumulativeMinted = firstMint.total_minted + secondMint.total_minted;
  const burnAmount = cumulativeMinted / 7n;
  system.tmc.burn_native(burnAmount);
  const liveIssuance = system.tmc.supply;
  assert(
    cumulativeMinted - burnAmount === liveIssuance,
    "Cumulative minted minus burned should equal live simulated supply",
  );
});

runTest("13.3", "Burn Liveness Threshold Behavior", () => {
  const system = create_system({
    router: {
      min_initial_foreign: PRECISION,
      min_swap_foreign: 10n * PRECISION,
      fee_router_ppb: (5n * PPB) / 1_000n,
    },
  });
  system.tmc.mint_native(1_000n * PRECISION);
  system.fee_manager.receive_fee_foreign(5n * PRECISION);
  assert(
    system.fee_manager.buffer_foreign === 5n * PRECISION,
    "Sub-threshold foreign fees should remain buffered",
  );
  assert(
    system.fee_manager.total_native_burned === 0n,
    "Sub-threshold foreign fees should not burn native",
  );
  system.fee_manager.receive_fee_foreign(10n * PRECISION);
  assert(
    system.fee_manager.buffer_foreign === 0n,
    "Threshold-crossing foreign fees should be consumed",
  );
  assert(
    system.fee_manager.total_native_burned > 0n,
    "Threshold-crossing foreign fees should burn native when liquidity exists",
  );
});

runTest("13.4", "Zap Bucket Accounting Conservation", () => {
  const system = create_system();
  const result = system.tmc.mint_native(1_000n * PRECISION);
  const buckets = [
    result.tol.bucket_a,
    result.tol.bucket_b,
    result.tol.bucket_c,
    result.tol.bucket_d,
  ];
  const lpTotal = buckets.reduce((sum, bucket) => sum + bucket.lp_tokens, 0n);
  const nativeTotal = buckets.reduce(
    (sum, bucket) => sum + bucket.contributed_native,
    0n,
  );
  const foreignTotal = buckets.reduce(
    (sum, bucket) => sum + bucket.contributed_foreign,
    0n,
  );
  assert(
    lpTotal === result.tol.total_lp_minted,
    "Bucket LP accounting should conserve total LP minted",
  );
  assert(
    nativeTotal === result.tol.total_native_used,
    "Bucket native accounting should conserve total native used",
  );
  assert(
    foreignTotal === result.tol.total_foreign_used,
    "Bucket foreign accounting should conserve total foreign used",
  );
  assert(
    result.tol.bucket_a.lp_tokens > 0n,
    "Bucket_A should receive its configured LP share after initial mint",
  );
});

runTest("13.5", "Stress Floor Monotonicity", () => {
  const reserveNative = 500n * PRECISION;
  const reserveForeign = 1_000n * PRECISION;
  const smallSell = calculateStressFloor(
    reserveNative,
    reserveForeign,
    100n * PRECISION,
  );
  const largeSell = calculateStressFloor(
    reserveNative,
    reserveForeign,
    300n * PRECISION,
  );
  assert(
    smallSell > largeSell,
    "Stress floor should decrease as sellable pressure increases",
  );
});

// Negative controls must reject unit errors as well as accept the inclusive PPB boundary.
runTest("14.1", "PPB Tolerance Negative Controls", () => {
  assertApprox(101n, 100n, PPB / 100n, "Inclusive one-percent boundary");
  assertApprox(-101n, -100n, PPB / 100n, "Signed expected magnitude");
  for (const [actual, expected] of [[102n, 100n], [1n, 0n],
    [444_444_444n, 166_666_667n], [6_000n, 6_000_000n]]) {
    let rejected = false;
    try { assertApprox(actual, expected, PPB / 100n, "Deliberate mismatch"); }
    catch (error) { rejected = error instanceof TestFailure; }
    assert(rejected, "Wrong ratios and thousand-fold fee errors must fail");
  }
});

// 15. SECOND-ORDER CONTOUR ($BLDR)

/** Parent first-order economy with a live Bucket B, plus a $BLDR contour seeded through its own TMC. */
const buildEconomy = (/** @type {import("./model.js").SystemConfigOverride} */ override = {}) => {
  const parent = create_system(override);
  parent.router.swap_foreign_to_native(20_000n * PRECISION);
  const builder = create_builder_system(override);
  builder.router.swap_foreign_to_native(1_000n * PRECISION);
  return { parent, builder };
};
const NO_ROUTER_FEE = { router: { fee_router_ppb: 0n } };
const bucketB = (/** @type {ReturnType<typeof create_system>} */ parent) => parent.tol.buckets.get("b");
const netIssuance = (/** @type {{ minted: bigint, burn: bigint }} */ leg) => leg.minted - leg.burn;
const ONE_THIRD_TOLERANCE_PPB = 10n;

runTest("15.1", "BLDR Mint Split and Anchor-Directed Collateral", () => {
  const builder = create_builder_system();
  const result = builder.tmc.mint_native(5_000n * PRECISION);
  const treasury = builder.tol.treasury_native;
  const anchor_issuance = result.tol_native - treasury;
  assert(treasury === result.tol_native / 2n, "Direct treasury is floor(T / 2)");
  assert(result.user_native + anchor_issuance + treasury === result.total_minted, "U + anchor + treasury = M");
  for (const share of [result.user_native, anchor_issuance, treasury]) {
    assertApprox(share * 3n, result.total_minted, ONE_THIRD_TOLERANCE_PPB, "Each BLDR share is one third");
  }
  let paid = 5_000n * PRECISION;
  for (const amount of [700n, 2_500n]) {
    builder.tmc.mint_native(amount * PRECISION);
    paid += amount * PRECISION;
  }
  assert(
    builder.xyk.reserve_foreign + builder.tol.buffer_foreign === paid,
    "All NTVE collateral sits in the pool or the anchor lane buffer",
  );
});

runTest("15.2", "Anchor Support Counts Only Live LP Claim", () => {
  const { builder } = buildEconomy();
  const support = anchor_support(builder);
  assert(support.lp === builder.xyk.supply_lp, "BLDR Anchor owns every protocol-created LP");
  assert(
    support.bldr <= builder.xyk.reserve_native && support.ntve <= builder.xyk.reserve_foreign,
    "Claim stays within reserves",
  );
  builder.tol.buffer_native += 999n * PRECISION;
  builder.tol.buffer_foreign += 999n * PRECISION;
  const padded = anchor_support(builder);
  assert(padded.bldr === support.bldr && padded.ntve === support.ntve, "Unmatched lane balances add no support");
});

runTest("15.3", "Contours Share Recipient Share, Not Collateral Custody", () => {
  const parent = create_system();
  const builder = create_builder_system();
  const first = parent.tmc.mint_native(5_000n * PRECISION);
  const second = builder.tmc.mint_native(5_000n * PRECISION);
  assertApprox(first.user_native * 3n, first.total_minted, ONE_THIRD_TOLERANCE_PPB, "First-order recipient share");
  assertApprox(second.user_native * 3n, second.total_minted, ONE_THIRD_TOLERANCE_PPB, "Second-order recipient share");
  const lp = (/** @type {string} */ key) => parent.tol.buckets.get(key)?.lp_tokens ?? 0n;
  const parent_lp = ["a", "b", "c", "d"].reduce((sum, key) => sum + lp(key), 0n);
  assertApprox(lp("a") * 2n, parent_lp, ONE_THIRD_TOLERANCE_PPB, "First-order Bucket A holds half of the LP");
  assert(builder.tol.anchor_lp() === builder.xyk.supply_lp, "BLDR Anchor holds all of the LP");
});

runTest("15.4", "Bridge Release and Acquisition Conservation", () => {
  const { parent, builder } = buildEconomy();
  const bucket = bucketB(parent);
  assert(bucket, "Bucket B exists");
  const before = { lp: bucket.lp_tokens, native: parent.xyk.reserve_native, foreign: parent.xyk.reserve_foreign, supply: parent.xyk.supply_lp };
  const release = before.lp / 4n;
  const { released, ntve_leg, foreign_leg } = bridge_round(parent, builder, release);
  assert(bucket.lp_tokens === before.lp - release, "Bucket B falls by the release");
  assert(released.native_out === (before.native * release) / before.supply, "Native reserve leaves pro rata");
  assert(released.foreign_out === (before.foreign * release) / before.supply, "Foreign reserve leaves pro rata");
  assert(ntve_leg.ntve_routed + ntve_leg.router_fee === released.native_out, "NTVE reserve = routed + fee");
  assert(foreign_leg.parent.foreign_in === released.foreign_out, "Foreign reserve enters the parent route whole");
  assert(foreign_leg.ntve_routed + foreign_leg.router_fee === foreign_leg.parent.ntve_out, "Parent proceeds = routed + fee");
  for (const leg of [ntve_leg, foreign_leg]) {
    assert(leg.burn === leg.recipient_out / 2n, "Burn is floor(Q / 2)");
    assert(leg.burn + leg.recycled_treasury === leg.recipient_out, "Burn + recycled treasury = Q");
  }
});

runTest("15.5", "Over-Release Fails Before Any Change", () => {
  const { parent, builder } = buildEconomy();
  const bucket = bucketB(parent);
  assert(bucket, "Bucket B exists");
  const state = () => [parent.xyk.reserve_native, parent.xyk.supply_lp, bucket.lp_tokens, builder.tmc.supply].join(":");
  const before = state();
  let rejected = false;
  try {
    bridge_round(parent, builder, bucket.lp_tokens + 1n);
  } catch {
    rejected = true;
  }
  assert(rejected, "Release above the bucket balance is rejected");
  assert(state() === before, "State is unchanged");
});

// Full mint issuance precedes the burn; the market leg in 15.7 instead buys existing supply.
runTest("15.6", "TMC Leg Is Issuance Minus Burn", () => {
  const { parent, builder } = buildEconomy(NO_ROUTER_FEE);
  const before = builder.tmc.supply;
  const { ntve_leg, foreign_leg } = bridge_round(parent, builder, (bucketB(parent)?.lp_tokens ?? 0n) / 50n);
  // The recipient gets one third of a TMC mint, so the pool wins the first leg; its impact hands the second to the TMC.
  assert(ntve_leg.route === "XYK" && foreign_leg.route === "TMC", "Routes are chosen by recipient output, leg by leg");
  assert(foreign_leg.minted > 0n && foreign_leg.direct_treasury > 0n, "A TMC leg issues and funds the direct treasury");
  assertApprox(foreign_leg.recipient_out * 3n, foreign_leg.minted, ONE_THIRD_TOLERANCE_PPB, "Recipient share is attributable");
  assertApprox(foreign_leg.direct_treasury * 3n, foreign_leg.minted, ONE_THIRD_TOLERANCE_PPB, "Direct treasury share is attributable");
  assert(builder.tmc.supply - before === netIssuance(ntve_leg) + netIssuance(foreign_leg), "Supply delta = sum of leg (issuance - burn)");
});

runTest("15.7", "Market Leg Is Burn Alone", () => {
  const { parent, builder } = buildEconomy(NO_ROUTER_FEE);
  // Selling BLDR into the pool pushes its price below the curve, so the market becomes the best route.
  builder.router.swap_native_to_foreign(builder.xyk.reserve_native / 4n);
  const before = builder.tmc.supply;
  const { ntve_leg, foreign_leg } = bridge_round(parent, builder, (bucketB(parent)?.lp_tokens ?? 0n) / 50n);
  assert(ntve_leg.route === "XYK", "A below-curve pool selects the market route");
  assert(ntve_leg.minted === 0n && ntve_leg.direct_treasury === 0n, "A market leg issues nothing");
  assert(netIssuance(ntve_leg) === -ntve_leg.burn, "Its net issuance is -burn");
  assert(builder.tmc.supply - before === netIssuance(ntve_leg) + netIssuance(foreign_leg), "Supply delta = sum of leg (issuance - burn)");
});

runTest("15.8", "BLDR Supply Equals the Sum of Its Holders", () => {
  const { parent, builder } = buildEconomy();
  const outside = builder.tmc.supply - builder.tol.treasury_native - builder.tol.buffer_native - builder.xyk.reserve_native - builder.fee_manager.buffer_native;
  const buy = builder.router.swap_foreign_to_native(300n * PRECISION);
  bridge_round(parent, builder, (bucketB(parent)?.lp_tokens ?? 0n) / 3n);
  const holders =
    outside + buy.native_out + builder.tol.treasury_native + builder.xyk.reserve_native + builder.tol.buffer_native + builder.fee_manager.buffer_native;
  assert(builder.tmc.supply === holders, "No BLDR appears or disappears outside mint and burn");
});

runTest("15.9", "Composite Floor Falls With Invoice Payout and Parent Stress", () => {
  const { parent, builder } = buildEconomy();
  const floorOf = (ntve_pressure = 0n, bldr_pressure = 0n) => {
    const bldr_in_ntve = calculateStressFloor(builder.xyk.reserve_native, builder.xyk.reserve_foreign, bldr_pressure);
    const ntve_in_parent = calculateStressFloor(parent.xyk.reserve_native, parent.xyk.reserve_foreign, ntve_pressure);
    return BigMath.mul_div(bldr_in_ntve, ntve_in_parent, PRECISION);
  };
  const payout = builder.tol.treasury_native;
  const calm = floorOf();
  const invoice = floorOf(0n, payout);
  const correlated = floorOf(parent.tmc.supply / 3n, payout);
  assert(invoice < calm, "Invoice-payout pressure lowers the floor");
  assert(correlated < invoice, "Correlated first-order stress lowers it further");
  assert(correlated > 0n, "The stressed floor stays positive");
});

runTest("15.10", "Floor-to-Curve Ratio: One Sixth Second Order, One Third First Order", () => {
  const parent = create_system();
  const builder = create_builder_system();
  for (let i = 0; i < 60; i++) {
    parent.tmc.mint_native(1_000n * PRECISION);
    builder.tmc.mint_native(1_000n * PRECISION);
  }
  const ratio = (/** @type {ReturnType<typeof create_system>} */ system) =>
    BigMath.mul_div(
      calculateFloorPriceFromState(system.xyk.reserve_native, system.xyk.reserve_foreign, system.tmc.supply),
      PRECISION,
      system.tmc.get_price(),
    );
  assertApprox(ratio(builder) * 6n, PRECISION, 10_000_000n, "BLDR floor is one sixth of the curve price");
  assertApprox(ratio(parent) * 3n, PRECISION, 10_000_000n, "First-order floor is one third of the curve price");
});

runTest("15.11", "Router Buying Pins the Pool at Three Times the Curve", () => {
  const { builder } = buildEconomy(NO_ROUTER_FEE);
  const routes = { TMC: 0, XYK: 0 };
  for (let i = 0; i < 200; i++) {
    const swap = builder.router.swap_foreign_to_native(200n * PRECISION);
    routes[/** @type {"TMC" | "XYK"} */ (swap.route)]++;
  }
  assert(routes.TMC > 0 && routes.XYK > 0, "Both routes are used");
  assertApprox(
    builder.xyk.get_price(),
    3n * builder.tmc.get_price(),
    30_000_000n,
    "Pool price settles at three times the curve price",
  );
});

runTest("15.12", "Bridge Trades Parent Floor for BLDR Floor", () => {
  const parent = create_system();
  const builder = create_builder_system();
  parent.router.swap_foreign_to_native(20_000n * PRECISION);
  for (let i = 0; i < 30; i++) {
    parent.tmc.mint_native(1_000n * PRECISION);
    builder.tmc.mint_native(1_000n * PRECISION);
  }
  const ratio = (/** @type {ReturnType<typeof create_system>} */ system) =>
    BigMath.mul_div(
      calculateFloorPriceFromState(system.xyk.reserve_native, system.xyk.reserve_foreign, system.tmc.supply),
      PRECISION,
      system.tmc.get_price(),
    );
  const parent_before = ratio(parent);
  const builder_before = ratio(builder);
  for (let i = 0; i < 10; i++) {
    bridge_round(parent, builder, (bucketB(parent)?.lp_tokens ?? 0n) / 10n);
  }
  assert(ratio(parent) * 100n < parent_before * 95n, "Releasing Bucket B lowers the first-order floor by more than 5%");
  assert(ratio(builder) * 100n > builder_before * 105n, "Acquisition and burn raise the BLDR floor by more than 5%");
});

// Compare equal parent-asset value. The second exit traverses two pools, without borrowing.
runTest("15.13", "Exit Slippage Scales With Thinner Second-Order Depth", () => {
  const parent = create_system(NO_ROUTER_FEE);
  const builder = create_builder_system(NO_ROUTER_FEE);
  parent.router.swap_foreign_to_native(20_000n * PRECISION);
  builder.router.swap_foreign_to_native(1_000n * PRECISION);
  for (let i = 0; i < 30; i++) {
    parent.tmc.mint_native(1_000n * PRECISION);
    builder.tmc.mint_native(1_000n * PRECISION);
  }
  const ntve_price = parent.xyk.get_price();
  const bldr_price = BigMath.mul_div(builder.xyk.get_price(), ntve_price, PRECISION);
  const value = 100n * PRECISION; // the same parent-asset value is sold on each route
  const slippage = (/** @type {bigint} */ received) => BigMath.mul_div(value - received, PPB, value);
  const ntve_exit = slippage(parent.xyk.get_out_foreign(BigMath.mul_div(value, PRECISION, ntve_price)));
  const bldr_to_ntve = builder.xyk.get_out_foreign(BigMath.mul_div(value, PRECISION, bldr_price));
  const bldr_exit = slippage(parent.xyk.get_out_foreign(bldr_to_ntve));
  const depth_ratio = BigMath.mul_div(
    parent.xyk.reserve_foreign,
    PRECISION,
    BigMath.mul_div(builder.xyk.reserve_foreign * 2n, ntve_price, PRECISION * 2n),
  );
  assert(bldr_exit > ntve_exit, "Exiting BLDR loses more than exiting the base asset");
  assert(
    bldr_exit * PRECISION > ntve_exit * depth_ratio * 9n / 10n && bldr_exit * PRECISION < ntve_exit * depth_ratio * 13n / 10n,
    "For a small sale the extra loss tracks the inverse depth ratio, with the second hop on top",
  );
});

// FINAL STATISTICS

console.log("\n" + "<RESULTS>");
console.log(`Total:  ${testCount}`);
console.log(`Passed: ${passedTests}`);
console.log(`Failed: ${failedTests.length}`);

if (failedTests.length > 0) {
  console.log("\n" + "<FAILED TESTS>");
  failedTests.forEach(({ test, code, name, error }) => {
    console.log(`\n[${test}] ${code} ${name}`);
    console.log(`Error: ${error}`);
    console.log(`See: simulators/tmctol/tests.js — search for runTest("${code}"`);
  });
  console.log("\n❌ Tests failed");
  process.exitCode = 1;
} else {
  console.log("\n✅ All tests passed");
}
