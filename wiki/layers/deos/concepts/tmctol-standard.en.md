---
type: concept
title: TMCTOL Standard
description: TMCTOL is the current flagship tokenomic standard running on DEOS. It combines a mint-only curve, treasury-owned liquidity, and fee burning to create a more explicit and rule-bound downside structure than a conventional token launch.
locale: en
canonical_page_id: tmctol-standard
translation_status: source
available_locales:
  - en
  - ru
sources:
  - resource: ../../../../docs/deos/tmctol.specification.en.md
  - resource: ../../../../docs/deos/builder-economy.contract.en.md
  - resource: ../../../../README.md
status: stable
audience: newcomer
tags:
  - concept
  - tokenomics
  - tmctol
related:
  - DEOS Framework Overview
  - Token Minting Curve
  - DEOS Router
  - Token-Driven Automation
  - Routing and Minting Loop
  - Governance Domains
  - Staking
  - Core Terms
---

# TMCTOL Standard

## Summary

TMCTOL means `Token Minting Curve + Treasury-Owned Liquidity`. It is not the repository name. It is the current economic standard implemented on top of DEOS.

At a high level, TMCTOL combines three ideas: mint-only issuance, protocol-controlled liquidity accumulation, and fee burning. Together, those mechanisms are meant to replace a large part of discretionary treasury management with more explicit economic rules.

## The Three Core Mechanisms

### Mint-Only Issuance

The TMC side gives the system a deterministic price ceiling for newly issued supply. Tokens can be minted along the curve, but the curve is not a redemption door back out.

That one-way design matters because TMCTOL does not want the curve to behave like an extractable reserve vault.

### Treasury-Owned Liquidity

In the first-order Native/foreign reference, a fixed share of mint output is directed to protocol-owned liquidity lanes. Completed liquidity operations create XYK positions; routing the allocation alone does not establish that the liquidity is already in a pool.

In plain language, that means the protocol can build its own liquidity base instead of depending only on outside LPs. That is what gives the model its floor-support story.

### Fee Burning

The router captures a fee on swaps and routes it toward the Burn Actor. Supply falls only when that funded, configured, schedulable actor completes the burn; fee capture alone is not an immediate burn guarantee.

## Mint Distribution Rule

In the reference configuration the recipient gets about one third of the new tokens. The protocol receives the entire remainder, including any rounding difference. The [distribution formula](../tmctol-formulas.en.md) gives exact amounts in base units.

This matters because the floor-support properties depend on liquidity accumulation keeping pace with supply growth.

## Bucket Model

In the first-order Native/foreign reference, the protocol allocation feeds four buckets:

- `Bucket A / Anchor` for immutable floor-support custody
- `Bucket B / Builder` for ecosystem construction and buyback-oriented flows
- `Bucket C / Capital` for capital reserve and treasury operations
- `Bucket D / Dormant` for sleeping demand, distribution, or marketing reserve

The bucket model lets governance steer deployment without treating all protocol liquidity as interchangeable. The second-order `$BLDR` reference instead divides its protocol allocation between the BLDR Anchor liquidity lane and BLDR Treasury.

## What the Guarantee Depends On

The first-order reference does not claim unconditional safety. Its protections depend on governance preserving the system rules that make the model work, especially:

- Keeping TOL liquidity in the pools
- Preserving the allocation ratios
- Keeping fee burning live
- Protecting the anchor role of Bucket A

Under those conditions, the specification reports a named stress-floor envelope from qualifying counted reserves, sellable-pressure assumptions, and bucket policy rather than an unlimited downside guarantee or a universal market-price floor.

## Why TMCTOL Runs on DEOS

TMCTOL needs more than formulas. It also needs deterministic runtime execution, routing, actors, governance, staking, and honest client-side read models.

DEOS provides that wider operating layer. TMCTOL is the current standard; DEOS is the system it runs on.

## Related

- [DEOS Framework Overview](../overview/deos-framework.en.md)
- [Token Minting Curve](../overview/token-minting-curve.en.md)
- [DEOS Router](../overview/router.en.md)
- [Token-Driven Automation](token-driven-automation.en.md)
- [Routing and Minting Loop](routing-and-minting-loop.en.md)
- [Governance Domains](governance-domains.en.md)
- [Staking](../overview/staking.en.md)
- [Core Terms](../core-terms.en.md)
