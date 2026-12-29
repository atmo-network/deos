---
type: concept
title: Routing and Minting Loop
description: For an exact-input swap, DEOS Router can compare an XYK exchange with new issuance through TMC. Each route affects supply and liquidity differently.
locale: en
canonical_page_id: routing-and-minting-loop
translation_status: source
available_locales:
  - en
  - ru
sources:
  - resource: ../../../../template/pallets/router/docs/architecture.en.md
  - resource: ../../../../template/pallets/tmc/docs/architecture.en.md
  - resource: ../../../../docs/deos/tmctol.specification.en.md
  - resource: ../../../../template/pallets/router/docs/specification.en.md
status: stable
audience: newcomer
tags:
  - concept
  - router
  - tmc
  - execution
related:
  - DEOS Router
  - Token Minting Curve
  - TMCTOL Standard
  - Token-Driven Automation
  - Staking
  - Core Terms
---

# Routing and Minting Loop

## Summary

A trade can move existing tokens out of a pool or create new tokens along a minting curve. DEOS Router selects the route. The Token Minting Curve (TMC) determines how many tokens a supported collateral payment can create.

## When Minting Competes with a Pool

For an exact-input swap, DEOS Router deducts any applicable fee and compares what the recipient would receive through each viable route. A direct pool or a pair of pools linked by the native asset can compete with direct minting when the curve supports the input as collateral.

For an exact-output swap, only the XYK paths compete. DEOS Router looks for the least input needed and checks the caller’s spending limit including the fee. The [route selection rules](../overview/router.en.md) also specify tie-breaking and settlement checks.

## Where the Value Goes

- **XYK swap.** The pools exchange existing assets. DEOS Router publishes an observation from the reserves before each leg executes.
- **Direct mint.** TMC calculates total issuance from the integral of its price curve. Only the recipient’s share counts toward the swap result. The remaining allocation goes to the configured protocol account. The curve offers no redemption of the issued tokens.

## What Happens After the Swap

The reference TMCTOL economy can direct protocol assets into liquidity provisioning. Router fees can reach the Burn Actor. Each effect depends on a funded Actor running its configured actions successfully. The fee transfer itself leaves total supply unchanged. A successful burn reduces it.

At a given block hash, bounded quotes and curve state show the available routes and current minting terms. Historical price charts and route comparisons require materialized data.

## Related

- [DEOS Router](../overview/router.en.md)
- [Token Minting Curve](../overview/token-minting-curve.en.md)
- [TMCTOL Standard](tmctol-standard.en.md)
- [Token-Driven Automation](token-driven-automation.en.md)
- [Staking](../overview/staking.en.md)
- [Core Terms](../core-terms.en.md)
