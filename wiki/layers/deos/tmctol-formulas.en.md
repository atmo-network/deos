---
type: math
title: TMCTOL Formulas
description: Mathematical models defining the Token Minting Curve (TMC) and Treasury-Owned Liquidity (TOL).
locale: en
canonical_page_id: tmctol-formulas
translation_status: source
available_locales:
  - en
  - ru
sources:
  - resource: ../../../docs/deos/tmctol.specification.en.md
  - resource: ../../../docs/deos/builder-economy.contract.en.md
  - resource: ../../../simulators/tmctol/README.md
  - resource: ../../../template/primitives/src/ecosystem.rs
  - resource: ../../../template/pallets/tmc/src/lib.rs
status: stable
audience: developer
tags:
  - math
  - tmctol
  - tokenomics
related:
  - TMCTOL Standard
  - Routing and Minting Loop
---

# TMCTOL Formulas

## Summary

These formulas answer three questions: what sets the marginal price, how much collateral a mint requires, and how far the pool price falls in a modeled selloff.

## Linear Pricing Curve (Marginal Price)

The curve marginal price `P` is the cost per unit of total issuance, before distribution to the recipient and TOL. It increases with curve-accounted minted supply `S`, which need not equal live issuance after burns.

$$\mathrm{spot\_price}(S) = P_0 + \frac{m \cdot S}{\mathrm{PRECISION}}$$<!-- formula-png: formula-display-0a50b64d9897ed9d660c88a348099ef85809be1a68a0e75b0774ebc3a836727c.png 306x48 -->

where:

- `P₀` = initial price, scaled by `PRECISION`
- `m` = stored slope, scaled by `PRECISION`
- `S` = curve-accounted supply as a token balance scaled by `PRECISION` in this fixed-point expression
- `PRECISION` = fixed-point scaling denominator; runtime overflow safety comes from checked arithmetic and wider `U256` intermediates

## Quadratic Integration for Minting

Use unscaled token quantities and coefficients to make the continuous integral's units explicit. Define `p₀ = P₀/PRECISION` in foreign/native and `μ = m/PRECISION` in foreign/native²:

$$F_{\mathrm{required}} = p_0 \cdot \Delta S + \mu \left( S_0 \cdot \Delta S + \frac{\Delta S^2}{2} \right)$$

Here `S₀` is curve-accounted supply before mint, `ΔS` is total new issuance, and `F_required` is the payment measured in foreign tokens, not in scaled balance units. Both terms have foreign-token units. Executable balances also have their own fixed-point scale; integer execution applies its specified rounding rather than treating this continuous formula as bit-exact.

For recipient share `u`, recipient output is approximately `u·ΔS`. The marginal recipient cost is `p(S)/u`, whereas the finite-trade recipient average is `F_required/(u·ΔS)`. Neither equals the curve marginal `p(S)` in general, and neither is automatically an XYK spot price.

## Distribution Ratio

In the reference runtime, `M` is total issuance from one mint in base units. TMC rounds the recipient’s share down from approximately one third and assigns the full remainder to the protocol.

`U = floor(M × 333333333 / 1000000000)`, `T = M − U`.

For example, of 121 units issued, the recipient gets 40 and the protocol gets 81. The shares always sum to the amount minted. Collateral follows a separate allocation rule.

## DEOS Reference: Second-Order `$BLDR` Allocation

In the second-order `$BLDR` economy, TOL splits the protocol’s share of each mint as evenly as possible between BLDR Anchor and BLDR Treasury. With total issuance `M`, recipient output `U`, protocol output `T = M - U`, anchor allocation `A`, and direct treasury allocation `D`:

$$\begin{aligned} A &= T - \left\lfloor \tfrac{T}{2} \right\rfloor \\ D &= \left\lfloor \tfrac{T}{2} \right\rfloor \\ U + A + D &= M \end{aligned}$$

All `$NTVE` collateral is assigned to the anchor-liquidity lane. The first-order reference also assigns half of its two-thirds protocol issuance to Bucket A, so both orders direct approximately `M/3` issuance to immutable anchor liquidity. Their collateral rules differ: first-order Bucket A receives `C/2`, while BLDR Anchor receives all collateral `C`.

The Builder Economy contract models a target Bucket B bridge that divides acquired `$BLDR` equally between burn and treasury. The current Treasury B plan spends only Native and burns all acquired `$BLDR`; the following route-dependent equations describe the target, not that installed plan. If market acquisition returns `Q` existing `$BLDR`:

$$\begin{aligned} \mathrm{burn} &= \left\lfloor \tfrac{Q}{2} \right\rfloor \\ \mathrm{recycled\_treasury} &= Q - \mathrm{burn} \\ \mathrm{net\_issuance\_change} &= -\mathrm{burn} \end{aligned}$$

If the Router selects the `$BLDR` TMC and full new issuance is `M` with recipient output `U`:

$$\begin{aligned} \mathrm{burn} &= \left\lfloor \tfrac{U}{2} \right\rfloor \\ \mathrm{recycled\_treasury} &= U - \mathrm{burn} \\ \mathrm{net\_issuance\_change} &= M - \mathrm{burn} \\ \mathrm{treasury\_change} &= \mathrm{direct\_treasury\_allocation} + \mathrm{recycled\_treasury} \end{aligned}$$

An XYK purchase followed by a burn reduces supply and funds BLDR Treasury. A TMC purchase followed by a burn still increases supply; the mint also funds BLDR Anchor and BLDR Treasury.

## XYK Constant Product (Floor Protection)

In a fee-free XYK pool with positive reserves, the spot price falls as more native tokens are sold but stays above zero for any finite sale. This statement does not guarantee a market price or pool liveness.

The invariant is $k = R_{\mathrm{native}} \times R_{\mathrm{foreign}}$ and stays constant. After selling $\Delta S$<!-- formula-png: formula-inline-82fba3cf2a58921e88cfb0da1ff89cb346c613777f9513ef4ca2997f188708d7.png 38x33 baseline=21 --> native tokens:

$$\begin{aligned} R'_{\mathrm{native}} &= R_{\mathrm{native}} + \Delta S \\ R'_{\mathrm{foreign}} &= k / R'_{\mathrm{native}} \\ P &= R'_{\mathrm{foreign}} / R'_{\mathrm{native}} \end{aligned}$$

Because $R_{foreign}'$ approaches zero asymptotically, the price can deteriorate indefinitely but never actually reaches zero for any finite $\Delta S$.

## Canonical Reported Floor

A stress sale starts with two quantities: how many native tokens are sold and how many the counted liquidity holds before the sale. To set the sale size, multiply the stated supply basis by `λ`, the share assumed to be sold. Then compare the post-sale spot price with a named reference price:

$$\begin{aligned} x_{\mathrm{reported}} &= \lambda_{\mathrm{reported}} \cdot S_{\mathrm{support\_scope}} \\ P_{\mathrm{stress}}(x) &= k / (R_{\mathrm{native}} + x)^2 \\ P_{\mathrm{xyk\_ref}} &= R_{\mathrm{foreign}} / R_{\mathrm{native}} \\ \mathrm{reported\_floor\_ratio} &= P_{\mathrm{stress}}(x_{\mathrm{reported}}) / P_{\mathrm{reference}} \end{aligned}$$

The default reference is the pre-sale XYK spot, $P_{\mathrm{xyk\_ref}}$, in foreign tokens per native token.

The report counts only the current proportional reserve claim of positive-LP anchor or explicitly active-support positions. Dormant LP does not count until explicitly activated. Historical contribution fields are cost-basis telemetry and cannot be added to the same live pool reserves. Missing live Bucket A anchor support sets `governance_state` to `degraded`. Named pressure presets derive from configured allocation shares rather than assumed default percentages.

The report must name the reference price, units and pre/post-trade state as well as reserve scope, bucket state, supply basis, pressure and governance state. Curve marginal, recipient-adjusted marginal and finite-trade average are different normalizations.

## Conditional Selloff Scenarios

In each fee-free XYK scenario, the same liquidity positions count throughout the sale, but the swap increases the native reserve and decreases the foreign reserve. As shares of total issuance, `a = R_native/S_total` is the starting counted native reserve and `s = S_sold/S_total` is the amount sold:

$$\begin{aligned} P_{\mathrm{stress}} / P_{\mathrm{xyk\_ref}} &= 1 / (1 + s/a)^2 \\ P_{\mathrm{stress}} / P_{\mathrm{curve}} &= (P_{\mathrm{xyk\_ref}} / P_{\mathrm{curve}}) / (1 + s/a)^2 \end{aligned}$$

| Scenario | Counted native / issuance | Sold / issuance | Post-sale spot / pre-sale XYK spot |
| --- | --- | --- | --- |
| All TOL retained, public exit | 2/3 | 1/3 | 4/9 |
| Anchor only, public exit | 1/3 | 1/3 | 1/4 |
| Anchor only, public plus withdrawn native exit | 1/3 | 2/3 | 1/9 |

![In the fee-free XYK model, the post-sale spot falls to 4/9, 1/4 and 1/9 of the starting spot at sale-to-reserve ratios of ½, 1 and 2.](tmctol-selloff-chart.png)

*Both axes are ratios: the horizontal axis is the amount sold divided by the starting native reserve; the vertical axis is the post-sale spot divided by the pre-sale XYK spot. The dots mark the table’s three model scenarios, not a market forecast.*

In the second row, suppose the pool holds 100 native and 100 foreign tokens after the withdrawal. Selling 100 native tokens gives `s/a = 1`. The reserves go from 100/100 to 200/50 to keep their product constant.

The marginal XYK price falls from 1 to 0.25 foreign tokens per native token. That gives the table’s `1/4`. The seller gets 50 foreign tokens in total, averaging 0.50 per native token sold.

In the anchor-only scenarios, redeeming the non-anchor half of the LP shares removes half of each reserve. The spot price is unchanged at withdrawal, but the withdrawn foreign tokens no longer support it. The last row also sells the withdrawn native. The all-TOL row assumes all listed reserves qualify as counted support; dormant LP is not automatically eligible. These are model states, not a universal 11–25% floor or bounds across all governance choices. Fees, integer rounding and other reserve changes require separate accounting.

For a fee-free empty-pool genesis seed, total mint `Q` costs `F = p₀·Q + μ·Q²/2`. With recipient share `u` and TOL share `t = 1-u`, reserves are `R_native = t·Q` and `R_foreign = F`. Thus `P_xyk_ref = (p₀ + μ·Q/2)/t`, unlike end-of-mint curve marginal `p₀ + μ·Q`, recipient marginal `(p₀ + μ·Q)/u`, or recipient average `F/(u·Q)`. For slope-dominated genesis and `t = 2/3`, XYK/curve tends to `3/4`: the all-TOL public-exit ratio against the curve tends to `1/3`, not `4/9`.

## Equilibrium and Backing Metrics

The theoretical backing price $P_{backing}$ where the curve-implied market cap equals foreign reserves is:

$$P_{\mathrm{backing}} \approx \sqrt{R_{\mathrm{foreign}} \cdot m / \mathrm{PRECISION}}$$

This is an analytical reference point, not a runtime quote. Launch-time Economic Physics such as slope `m` is immutable on the current line; reserve scope and bucket policy must be stated explicitly when using a backing metric.

## Supply Dynamics (Compression)

A simplified supply identity is:

$$\frac{dS}{dt} = \mathrm{completed\_mint\_rate} - \mathrm{completed\_burn\_rate}$$

Router fee volume can fund the Burn Actor, but actual burning depends on that actor remaining funded, configured, schedulable, and able to execute. With fixed reserves, burning does not itself change the current XYK spot price. If a burn reduces the amount assumed to be sold and counted reserves stay fixed, the modeled post-sale price rises. This does not lower the price on a curve that tracks cumulative minting rather than live supply. The ceiling, relative parity, narrowing of the absolute price gap, and arbitrage overtake describe different things.

## Related

- [TMCTOL Standard](concepts/tmctol-standard.en.md)
- [Routing and Minting Loop](concepts/routing-and-minting-loop.en.md)
- [Token Minting Curve](overview/token-minting-curve.en.md)
- [DEOS Router](overview/router.en.md)
- [Three-Layer Validation](three-layer-validation.en.md)
