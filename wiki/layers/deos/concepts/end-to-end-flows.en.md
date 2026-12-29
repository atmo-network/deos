---
type: concept
title: End-to-End Flows
description: Concrete walkthroughs that connect user actions, runtime routing, Actor wakeups, buckets, read-model surfaces, and validation choices inside DEOS.
locale: en
canonical_page_id: end-to-end-flows
translation_status: source
available_locales:
  - en
  - ru
sources:
  - resource: ../../../../template/pallets/router/docs/architecture.en.md
  - resource: ../../../../template/pallets/actors/docs/architecture.en.md
  - resource: ../../../../template/pallets/actors/docs/specification.en.md
  - resource: ../../../../docs/deos/tmctol.specification.en.md
  - resource: ../../../../template/pallets/staking/docs/architecture.en.md
status: stable
audience: newcomer
tags:
  - concept
  - flows
  - routing
  - actor
  - onboarding
related:
  - Domain Map
  - Routing and Minting Loop
  - Actors System
  - AA-Actor
  - TMCTOL Standard
  - Staking
  - Read-Model Split
---

# End-to-End Flows

## Summary

This page fills the gap between concept pages and implementation files. It shows how a user action or protocol event moves through DEOS as a concrete flow.

The examples are simplified, but each step names the responsible domain and the page that owns deeper explanation.

## Swap Through DEOS Router

1. A user asks the reference client for a swap preview.
2. The client reads bounded route and asset data, then labels the result as live on-chain truth rather than archive analytics.
3. DEOS Router compares available market-liquidity and protocol-liquidity paths.
4. If the TMC path is better, the route mints through the curve. If the XYK path is better, it swaps through market liquidity.
5. Router fees enter the configured Burn Actor flow; the burn occurs only when that actor remains funded, schedulable, and completes execution.
6. The client shows execution progress through centralized feedback instead of each widget inventing its own transaction log.

Owner pages: [Routing and Minting Loop](routing-and-minting-loop.en.md), [DEOS Router](../overview/router.en.md), [Read-Model Split](read-model-split.en.md), [Reference Client](../overview/reference-client.en.md).

## Actor Wakeup Chain

```mermaid
flowchart TD
  T["Timer at N"] --> R{"Idle and readiness check succeeds?"}
  I["Successful ingress at N"] --> C["Custody credited"]
  C -->|matching ingress| R
  R -->|no| Q["No new cycle"]
  R -->|yes| L["Readiness latched for one cycle"]
  L --> S["Service turn at N+1 or later"]
  S --> O["Opening admitted"]
  O --> P["Step admitted separately"]
  P -->|effect succeeds| E["Effect committed"]
  E --> H["Transfer can signal another Actor"]
```

**1 Signal → 2 readiness → 3 Service → 4 effect.** A configured timer or matching ingress can signal an `Idle` Actor in block `N`. A successful useful-readiness transition latches one pending cycle; a User Actor pays its Trigger fee at this transition, and repeated signals cannot queue another. Service eligibility begins no earlier than `N + 1`. Opening and Steps are separately admitted. Capacity refusal is not an insolvency decision and does not erase the paid readiness. The flow delivers useful work only when its intended effect commits, not just because readiness was latched or a cycle ended.

**Handoff and 5 custody only.** A committed transfer can be matching ingress for another Actor and may latch readiness if that receiver is `Idle`. For a `Running` or `Suspended` receiver, successful ingress changes custody without requesting another cycle.

Owner pages: [Actors System](../overview/actor-system.en.md), [AA-Actor](../overview/actor.en.md), [Token-Driven Automation](token-driven-automation.en.md).

## Temporary Middle-Step Failure

1. A Mutable plan executes `SwapIn`, then attempts `AddLiquidity`, then intends to `Transfer` the result.
2. The swap succeeds and commits. The liquidity adapter reports an explicitly Temporary failure.
3. `RetryLater` rolls back only the failed task and stores a sparse Continuation at the `AddLiquidity` cursor.
4. After the cooldown, the retry returns through the same Service ring and Deadline scheduler without a new external trigger. The already-paid Pipeline Machine fee covers cycle control, including bounded retries. Each Action attempt is separately admitted; a committed invocation, including a typed failure, pays its actual Action fee. A rolled-back attempt pays no Action fee, and the committed swap is not repeated.
5. Success removes Continuation and emits one cumulative summary for the original logical-cycle nonce. Cancellation instead keeps the swap committed and performs no compensation.

Current cursor and attempt are bounded chain truth. A long attempt timeline belongs to a materialized event index.

## Swap Intent Boundaries

- `SwapIn` fixes the authored input; the attempt-time executable quote determines output, and slippage limits deterioration from that quote.
- `SwapOut` fixes the authored output; the attempt-time executable quote determines input.
- `InputLimit::LiveQuote` intentionally accepts future market-price movement within preservable balance, while `InputLimit::Absolute(nonzero)` adds a fixed input ceiling.

## TOL Bucket and Treasury Lane

1. Mint-side reserve flow increases protocol-owned liquidity.
2. TOL bucket policy segments that liquidity so not every reserve performs the same job.
3. An activated bucket or LP-unwind actor can receive a readiness signal when matching ingress occurs or its schedule arrives.
4. The configured transfer and paired Treasury unwind occur in separately admitted cycles; their effects depend on successful execution.
5. Governance can reason about segmented treasury surfaces without owning the launch physics of the curve.

This is intentionally a domain-level walkthrough. Bucket ratios and formulas belong to [TMCTOL Standard](tmctol-standard.en.md) and [TMCTOL Formulas](../tmctol-formulas.en.md).

## Native Staking and Collator Security

1. A user stakes `$NTVE` and receives liquid `stNTVE` receipt shares.
2. Collator security is not inferred from wallet `stNTVE` balances.
3. The security path uses explicit locked `$NTVE/stNTVE` LP custody.
4. Native nomination reward paths stay separate from generic same-asset staking rewards.
5. Governance-conditioned participation can influence reward coefficients, but governance and staking remain separate subsystems.

Owner page: [Staking](../overview/staking.en.md).

## Validation Rule

When changing a flow, validate the highest affected layer:

- Formula or invariant changed -> simulator first;
- Pallet behavior changed -> targeted Rust tests/benchmarks;
- Runtime interaction changed -> integration checks;
- Client presentation changed -> web-client validation and read-model honesty;
- Wiki explanation changed -> trusted wiki validation.

See [Three-Layer Validation](../three-layer-validation.en.md).

## Related

- [Domain Map](domain-map.en.md)
- [Routing and Minting Loop](routing-and-minting-loop.en.md)
- [Actors System](../overview/actor-system.en.md)
- [AA-Actor](../overview/actor.en.md)
- [TMCTOL Standard](tmctol-standard.en.md)
- [Staking](../overview/staking.en.md)
- [Read-Model Split](read-model-split.en.md)
