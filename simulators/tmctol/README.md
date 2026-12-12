# TMCTOL Simulator

Historical and still-authoritative economic hypothesis simulator for TMCTOL, implemented in JavaScript/BigInt.

This module is the **spec-side mathematical proving ground** used to:

- Test tokenomic hypotheses before they become runtime contracts
- Validate economic formulas before or alongside runtime implementation
- Explore parameter behavior (`price_initial`, `slope`, fees, mint shares)
- Exercise deterministic regression scenarios (`80` tests)

---

## What is inside

- `model.js` — core model (TMC, TOL, XYK, Router, FeeManager) and the second-order `$BLDR` contour
- [tests.js](./tests.js) — executable cases, stable IDs and failure criteria
- `types.d.ts` — simulator type shapes

---

## Quick start

From repo root:

```bash
node ./simulators/tmctol/tests.js
```

Expected output ends with:

- `Total: 80`
- `Passed: 80`
- `Failed: 0`

---

## Finding a failure

The failure summary prints the execution number, stable case ID, full name and assertion message. Search [tests.js](./tests.js) for `runTest("8.3",` to find case 8.3, for example. The execution number can change. Assign a new unique ID when adding a case; do not renumber other cases or maintain a parallel test catalogue. Keep the hypothesis and any non-obvious assumptions beside the assertions.

- **1–5:** Curve arithmetic, parameter boundaries, scaling, components and composed flows. These are finite input checks, not production capacity bounds.
- **6–9:** Allocation, live balances, swaps, stress marks and seeded interleavings. Use 6.2 for conservation; a positive reserve after a sequence does not imply ledger equality.
- **10–13:** Scenario thresholds, route selection, fees and reporting. Separate inversion, relative spread, arithmetic gap and overtake (10.6). Compare prices on the same asset and pressure basis.
- **14.1:** `assertApprox` uses an inclusive tolerance in PPB of the absolute expected value. 10,000,000 PPB is 1%; zero requires exact equality. Deliberately wrong ratios and fee units must fail.
- **15:** Second-order custody, bridge legs, supply and exit depth. Separate executed assertions from the observations below.

## Second-order `$BLDR` contour

`create_builder_system` reuses the unchanged TMC, XYK and Router with `$BLDR` as native and `$NTVE` as foreign, so route choice by recipient output comes from the first-order Router. Only custody differs: `BuilderTol` splits the protocol share into floor half for BLDR Treasury and the rest, with all collateral, for BLDR Anchor. `anchor_support` counts the live LP claim only, and `bridge_round` runs one analytical round of the [Parent Capital Bridge](../../docs/deos/builder-economy.contract.en.md#6-parent-capital-bridge) that keeps reserve release, route, mint or market acquisition, burn, treasury funding and anchor effects separate. `Xyk.remove_liquidity` supplies the pro-rata release.

**Floor basis (15.10).** With native reserve R and supply S, `calculateFloorPriceFromState` sells S − R into the pool, not S on top of R. The final native reserve is S; the stress mark is approximately k/S² before integer rounding. With negligible initial price and marginal price p, cumulative collateral C approaches pS/2. For the modeled mint-only pools, pairing C with S/3 gives p/6 for the second order; pairing C with 2S/3 gives p/3 for the first. The liquid BLDR Treasury share is included in potential selling pressure. This is not a market guarantee.

**Fixture checks.** Case 15.10 uses 60 mints of 1,000 per contour. In 15.11 the recipient receives about a third of a TMC mint but the full quoted pool output: 200 fee-free Router purchases of 200 `$NTVE` exercise both routes and leave the pool price within 3% of three times the marginal curve price. In 15.12 ten releases of a tenth of remaining Bucket B LP reduce the parent floor ratio and raise the builder ratio by more than 5% each. Case 15.13 compares equal sales of 100 parent-asset units of value; the two-hop loss reflects depth, not debt.

**Additional model observations, not regression thresholds.** The following historical fixed-case results used `price_initial = 0.001`, `slope = 0.000001` unless varied. They are not independent runtime measurements.

- For slopes 1e-6, 1e-5 and 1e-4, the builder ratio was about 0.167 after 20, 40 and 60 mints of 1,000 `$NTVE`, versus 0.15–0.17 early when the initial price mattered. The parent ratio was about 0.334 at 20 and 60 mints.
- Across 200 purchases per size (50, 200, 1,000 or 5,000 `$NTVE`), 143–151 used TMC and 49–57 used XYK; final pool-to-curve ratios were 2.98–3.02.
- Releasing about 65% of Bucket B moved parent support from 0.334 to 0.266 and builder support from 0.165 to 0.204. Early purchases used the market without issuance; later purchases crossed to TMC. A 0.5% Router fee changed the reported ratios by under 0.2 percentage points.
- With roughly 14,800 versus 100,000 parent-asset units of depth, selling 100, 500 or 2,000 units of value cost 1.53%, 7.22% or 23.73% through both pools versus 0.20%, 0.99% or 3.85% directly. The loss multiple fell from 7.7 to 7.3 to 6.2 as price impact became nonlinear. These depth ratios are configuration-specific.

**Open hypotheses.** Excluding treasury balances from pressure could raise the builder ratio; a different burn/recycling split could change the trade-off. Neither is assumed here. To separate depth from correlation, compare equal pressure across both pools; 15.9 instead adds invoice and parent pressure in sequence. A sustainable bridge pace needs an instance-specific bound on parent loss. The historical buyer sequences did not simulate competing sellers, governance spending or Actor scheduling.

---

## Core API

`model.js` exports:

- `PRECISION = 10^12`
- `PPB = 10^9`
- `create_system(config_override?)`
- Classes: `Tmc`, `Tol`, `Xyk`, `Router`, `FeeManager`, `User`, `BigMath`
- Reward routing helpers: `collect_protocol_fee`, `distribute_fee_sink_trusted_set`, `distribute_fee_sink_permissionless_target`

Minimal example:

```js
import { create_system, PRECISION } from "./model.js";

const system = create_system({
  tmc: {
    price_initial: PRECISION / 1_000n,
    slope: PRECISION / 1_000_000n,
    mint_shares: { user_ppb: 333_333_333n, tol_ppb: 666_666_667n },
  },
});

const buy = system.router.swap_foreign_to_native(100n * PRECISION);
console.log(buy.route, buy.native_out?.toString());
```

Configuration overrides follow the nested model shape, for example `tmc: { slope: ... }`.

---

## Unit and scaling conventions

- Token balances and prices use fixed-point `PRECISION` (`10^12`)
- Fractions/ratios use `PPB` (`10^9`) and `_ppb` naming
- Arithmetic is done in unbounded JavaScript `BigInt` only
- `contributed_native` and `contributed_foreign` are historical cost-basis telemetry and must not be added to the same assets already counted in live XYK reserves
- Floor ratios use `PRECISION`, while pressure fractions use `PPB`

This mirrors the project rule: spec model prioritizes mathematical clarity and precision before runtime constraints.

---

## Role and proof boundary

The simulator exists to test TMCTOL economic hypotheses and keep the math executable. Treat it as the mathematical reference capsule for the standard, not as a shadow implementation of the DEOS runtime.

It is authoritative for:

- TMC formula behavior and integral mint calculations
- TOL accumulation, floor scenarios, and compression-threshold taxonomy
- Deterministic tokenomic scenarios and conservation checks
- Parameter exploration before a mechanism is promoted into runtime logic

It is **not** authoritative for:

- Substrate block weight accounting or proof size
- Origin, permission, dispatch, and pallet storage semantics
- Actors scheduling, actor lifecycle, or runtime adapter behavior
- Governance execution, XCM, collator/session logic, or frontend flows
- Market/MEV guarantees beyond the explicit economic assumptions modeled in the tests
- Runtime `U256` overflow behavior; unbounded `BigInt` scenarios prove formula determinism, not runtime arithmetic limits
- Actor retry, cooldown, scheduling, or liveness state machines

This is the TMCTOL model inside the [economic-model container](../README.md), not a mandatory DEOS simulation engine. Other economic mechanisms may own sibling models with independent assumptions and tests.

For runtime behavior and pallet wiring, see implementation docs in `docs/deos/` and tests under `template/`.

---

## Related docs

- Main protocol spec: [`../../docs/deos/tmctol.specification.en.md`](../../docs/deos/tmctol.specification.en.md)
- Core runtime architecture: [`../../docs/deos/core.architecture.en.md`](../../docs/deos/core.architecture.en.md)
- TMC implementation architecture: [`../../template/pallets/tmc/docs/architecture.en.md`](../../template/pallets/tmc/docs/architecture.en.md)
- [Finding a failure](#finding-a-failure)
