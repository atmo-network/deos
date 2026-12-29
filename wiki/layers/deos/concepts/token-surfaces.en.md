---
type: concept
title: Token Surfaces
description: A compact map of the main DEOS/TMCTOL token surfaces, including Native, $VETO, $BLDR, stNTVE, LP tokens, and how each token participates in economics, governance, staking, and read-model boundaries.
locale: en
canonical_page_id: token-surfaces
translation_status: source
available_locales:
  - en
  - ru
sources:
  - resource: ../../../../docs/deos/tmctol.specification.en.md
  - resource: ../../../../template/pallets/governance/docs/specification.en.md
  - resource: ../../../../template/pallets/staking/docs/specification.en.md
  - resource: ../../../../template/primitives/src/ecosystem.rs
  - resource: ../../../../template/primitives/src/assets.rs
status: stable
audience: newcomer
tags:
  - concept
  - tokens
  - economics
  - governance
related:
  - TMCTOL Standard
  - Staking
  - Governance Domains
  - $BLDR Builder Economy
  - Token Minting Curve
  - Read-Model Split
---

# Token Surfaces

## Summary

DEOS uses several token surfaces at once. They are not interchangeable. Some tokens express protocol economics, some express protection or tactical governance, and some are receipts for positions inside staking or liquidity systems.

This page is a compact map. It does not replace the exact formulas, governance rules, or runtime constants owned by other pages.

## Main Tokens

### Native / `$NTVE`

`$NTVE` is the sovereign base token of the current reference line. It anchors native staking, can pair with `stNTVE` for collator-security LP custody, and participates in the protocol/network governance hierarchy.

### `$VETO`

`$VETO` gives its holders a protection vote on strategic protocol and network decisions. That vote can block a decision. Holding `$VETO` alone does not grant the right to submit a primary proposal. [Governance Domains](governance-domains.en.md) explains the conditions for accelerated execution.

### `$BLDR`

`$BLDR` is the flagship tactical governance token for builder coordination. In the current line it is associated with invoice-style tactical governance, labor funding, protocol-owned liquidity, and `$BLDR`-specific coordination lanes. [$BLDR Builder Economy](builder-economy.en.md) owns the full pattern. Its value story is not just emission; it depends on whether the downstream builder ecosystem gives that coordination surface real demand.

## Receipt and Position Tokens

### `stNTVE`

`stNTVE` is the native liquid staking receipt. It represents share-vault ownership, not direct collator nomination by itself. Collator security uses explicit locked `$NTVE/stNTVE` LP custody.

### LP Tokens

LP tokens represent positions in AMM pools. Some LP tokens can become protocol automation inputs: an actor can receive LP, unwind it, split outputs, or use it in treasury/staking flows according to its Actor Contract.

### `stXXX`

`stXXX` denotes staking receipts. Native and local receipts share the `0x5…` namespace, with index 0 assigned to the native receipt. Foreign receipts use a separate `0x6…` namespace.

## Monetary Policy Boundaries

The current wiki intentionally separates three questions:

- **Emission math**: owned by [Token Minting Curve](../overview/token-minting-curve.en.md) and [TMCTOL Formulas](../tmctol-formulas.en.md).
- **Governance power**: owned by [Governance Domains](governance-domains.en.md).
- **Builder coordination**: owned by [$BLDR Builder Economy](builder-economy.en.md).
- **Receipt value**: owned by [Staking](../overview/staking.en.md) and liquidity-position accounting.

Do not infer a full monetary policy for every token from governance role alone. For example, `$BLDR` can have tactical governance importance without the wiki pretending that downstream demand, launch allocation, or ecosystem product-market fit is already solved inside the framework.

## Read-Model Rule

Token balances and bounded receipt/projection data can be direct runtime truth. Long-range holder analytics, historical valuation, portfolio discovery across many assets, and demand narratives are materialized or downstream-product concerns.

Use [Read-Model Split](read-model-split.en.md) to decide which surface a token datum belongs to.

## Related

- [TMCTOL Standard](tmctol-standard.en.md)
- [Staking](../overview/staking.en.md)
- [Governance Domains](governance-domains.en.md)
- [Builder Economy](builder-economy.en.md)
- [Token Minting Curve](../overview/token-minting-curve.en.md)
- [Read-Model Split](read-model-split.en.md)
