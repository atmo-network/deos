---
type: overview
title: DEOS Router
description: DEOS Router compares swap routes, enforces the caller’s limits and supplies pool observations to DEOS Oracle.
locale: en
canonical_page_id: router
translation_status: source
available_locales:
  - en
  - ru
sources:
  - resource: ../../../../template/pallets/router/docs/architecture.en.md
  - resource: ../../../../docs/deos/oracle.integration.en.md
  - resource: ../../../../docs/deos/asset-conversion.integration.en.md
  - resource: ../../../../docs/deos/core.architecture.en.md
  - resource: ../../../../template/pallets/router/docs/specification.en.md
status: stable
audience: newcomer
tags:
  - overview
  - router
  - routing
  - execution
related:
  - Typed Observations
  - Token Minting Curve
  - Routing and Minting Loop
  - TMCTOL Standard
  - Token-Driven Automation
  - Asset Identity
---

# DEOS Router

## Summary

DEOS Router chooses how a swap executes. The caller can fix either the amount to spend or the amount to receive. A signed user enters through DEOS Router for public XYK swaps and pool creation. The runtime call filter rejects direct calls to those operations in `pallet_asset_conversion`.

## How It Decides

| Request | Eligible routes | Selection and protection |
| --- | --- | --- |
| Exact input | A direct XYK pool, two XYK pools via the native asset, or a supported direct TMC mint | Maximize what reaches the recipient after deducting the Router fee from the input. Require at least the caller’s minimum output. |
| Exact output | A direct XYK pool or two XYK pools via the native asset | Choose the least input needed for the requested output. Include the Router fee when checking the caller’s maximum spend. |

The two-pool route is available only when neither endpoint is the native asset. For a fixed input the fee is common to all candidates. For a fixed output a higher recipient amount breaks an input tie. Remaining ties use the fixed order of direct XYK, direct mint and two-pool XYK, followed by canonical leg identity.

For example, suppose an exact-input swap would give the recipient 95 units through a pool. A curve might issue 121 units in total but send only 40 to the recipient. Among those two routes the pool wins. The protocol share of new issuance belongs to a separate allocation.

```pseudocode
routed_input = input - router_fee(caller, input)
candidates = quote_exact_input_routes(current_state, routed_input)
best = select_max_recipient_output_with_canonical_ties(candidates)
require best.recipient_output >= minimum_output
validate_xyk_references(best)
execute_atomically_and_verify_received_amount(best, minimum_output)
```

## Execution and Observations

Execution prepares a fresh route from current state. DEOS Router checks each selected XYK leg against its directional price reference when available and publishes a sample from the pool reserves immediately before that leg executes. Direct TMC minting has no XYK check or publication.

The Router checks actual balance changes against the caller’s limits. If execution fails, the transaction rolls back the fees, pool or mint effects, observations and events together. Passing these checks gives no guarantee of a fair market price or protection from transaction ordering.

## Pool Identity and Creation

`AssetKind` describes an asset’s role. `LedgerAssetKey` identifies where its balances live. Each endpoint needs its canonical representation and the two endpoints must use distinct ledgers. This rules out creating a pool with two names for the same balances.

Anyone can request pool creation through DEOS Router. One transaction checks the pair, creates the XYK pool, verifies and indexes its LP asset, and registers both directional feeds in DEOS Oracle. Failure rolls back the entire operation.

Quotes, liquidity changes and swaps use the full pool balances. In the reference configuration the LP swap fee and liquidity withdrawal fee both start at `0%`. The separate Router fee starts at `0.5%`. A fee-exempt account pays no Router fee.

## Canonical On-Chain Surface

Bounded quote views preview a route at a selected block hash. The execution outcome reports the actual family, legs, amounts, Router fee and Weight class. Historical dashboards require materialized data.

## Related

- [Typed Observations](typed-observations.en.md)
- [Token Minting Curve](token-minting-curve.en.md)
- [Routing and Minting Loop](../concepts/routing-and-minting-loop.en.md)
- [TMCTOL Standard](../concepts/tmctol-standard.en.md)
- [Token-Driven Automation](../concepts/token-driven-automation.en.md)
- [Asset Identity](asset-identity.en.md)
